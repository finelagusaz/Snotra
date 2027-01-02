use crate::icon::{IconCache, IconCacheState, IconFailure, extract_png};
use crate::state::AppState;

// 共有プールの設定から独立させ、少ないコアの環境でも共有の応答待ちに備えて 4 本を残す。
fn icon_threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(4, 8))
}

// 応答しない共有のシェル呼び出しで、検索・索引のスレッドを埋めない (#1699)。
static ICON_POOL: std::sync::LazyLock<Result<rayon::ThreadPool, rayon::ThreadPoolBuildError>> =
    std::sync::LazyLock::new(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(icon_threads())
            .thread_name(|i| format!("icon-extract-{i}"))
            .build()
    });

thread_local! {
    static ICON_COM: std::cell::OnceCell<Result<(), IconFailure>> = const { std::cell::OnceCell::new() };
}

fn init_icon_com() -> Result<(), IconFailure> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    // SAFETY: 常駐の専用スレッドは一度だけ初期化する。代替経路では同じスレッドで解放する。
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    hr.ok().map_err(|_| IconFailure::ComInitFailed(hr.0))
}

// 初めて入力欄がフォーカスを得たときに開始する。UI はプールの生成もシェルも待たない。
pub(crate) fn prepare_icons(app: &tauri::AppHandle) {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let app = app.clone();
        let _ = std::thread::Builder::new()
            .name("icon-prepare".to_owned())
            .spawn(move || {
                if let Ok(pool) = &*ICON_POOL {
                    let woken = std::sync::atomic::AtomicBool::new(false);
                    pool.broadcast(|_| {
                        if ICON_COM.with(|c| c.get_or_init(init_icon_com).is_ok()) {
                            crate::icon::prime_icon_shell();
                            // 先に描かれた結果は、起こさないとフォルダの絵が無いまま残る。
                            if !woken.swap(true, std::sync::atomic::Ordering::Relaxed) {
                                crate::egui_shell::wake_results_bypassing_gate(&app);
                            }
                            crate::icon::prime_icon_worker();
                        }
                    });
                }
            });
    });
}

/// アイコン表示が有効ならキャッシュを読み込み済みにして、いまの設定の件数上限を当て、その上限を
/// 返す。無効ならキャッシュを捨てて `None` を返す。
///
/// 読み込み済みのキャッシュにも当てるのは、上限が下がったとき、挿入の無い取得（すべてキャッシュに
/// ある）でも縮めるためである（#1687）。上限が変わらなければ超過は無く、何も起きない。
///
/// **設定の読みとキャッシュの錠は別々に取るので、並行する worker が古い上限を後から当てうる
/// （受容する残余）。** 余分に退避しても、失うのは抽出し直せるアイコンだけである。
pub(crate) fn ensure_icon_cache_loaded_if_enabled(
    state: &AppState,
    icons: &IconCacheState,
) -> Option<usize> {
    // config は**単一の read guard 内**で読み切り、icon cache のロックを取る前に解放する
    // （guard を跨いで I/O も他の錠も取らない・#1123 で engine ロックから移した）。2 値を 1 回の
    // 読みで取るのは、間に `update_config` が挟まると `show_icons` と `cap` が新旧で混ざるため。
    // cap は `Config::icon_cache_cap()` が表示ワーキングセットから派生する（独立 config キー・
    // 検証・floor を持たず「cap ≥ ワーキングセット」が構造的に成立。詳細は snotra-core の
    // 同メソッド doc を参照）。
    let (show_icons, cap) =
        state.read_config(|cfg| (cfg.appearance.show_icons, cfg.icon_cache_cap()));
    let mut cache = icons.lock().unwrap();
    if !show_icons {
        *cache = None;
        return None;
    }
    match cache.as_mut() {
        Some(cache) => {
            cache.enforce_cap(cap);
        }
        None => *cache = Some(IconCache::load(cap)),
    }
    Some(cap)
}

/// 1 パス分のアイコン取得結果。**「取れなかった」を 1 つに潰さない**（#692）——
/// 呼び出し側が再試行の可否を決めるには理由が要る。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum IconOutcome {
    /// PNG バイト列（キャッシュヒットまたは抽出成功）。
    Png(Vec<u8>),
    /// 標準の絵のままでよいフォルダ。パスごとの絵を持たないので、キャッシュに入れない。
    GenericFolder,
    /// 抽出が失敗した。`IconFailure::is_transient` が再試行の可否を示す。
    Failed(IconFailure),
    /// キャッシュ自体が使えなかった（`show_icons=false`、または無効化と競合）。
    /// パス固有の失敗ではないので、**恒久的な欠落として扱ってはならない**。
    Unavailable,
}

/// ヒットは抽出前、ミスは完了ごとに 1 件ずつ渡す。通知・デコード中は錠を持たない。
/// `folders` は `paths` のうちフォルダの行のもの。標準の絵でよいかを調べるのはこれだけである。
pub(crate) fn load_icon_pngs(
    state: &AppState,
    icons: &IconCacheState,
    paths: Vec<String>,
    folders: &std::collections::HashSet<String>,
    emit: impl Fn(String, IconOutcome) + Sync,
) {
    load_icon_pngs_with(
        state,
        icons,
        paths,
        folders,
        |path| {
            // 標準の絵の用意より先に判定すると、標準のフォルダまで個別に取ってキャッシュに入れる。
            crate::icon::prime_icon_shell();
            crate::icon::uses_generic_folder(path)
        },
        |path| {
            crate::icon::prime_icon_shell();
            extract_png(path)
        },
        emit,
    )
}

fn load_icon_pngs_with(
    state: &AppState,
    icons: &IconCacheState,
    paths: Vec<String>,
    folders: &std::collections::HashSet<String>,
    is_generic: impl Fn(&str) -> bool + Sync,
    extract: impl Fn(&str) -> Result<Vec<u8>, IconFailure> + Sync,
    emit: impl Fn(String, IconOutcome) + Sync,
) {
    let unavailable = |paths: Vec<String>| {
        for p in paths {
            emit(p, IconOutcome::Unavailable);
        }
    };
    let Some(cap) = ensure_icon_cache_loaded_if_enabled(state, icons) else {
        return unavailable(paths);
    };
    // 挿入による退避の前に、要求されたヒットをすべて手元に残す (#1692)。
    let mut misses = Vec::new();
    let mut hits = Vec::new();
    {
        let cache = icons.lock().unwrap();
        let Some(c) = cache.as_ref() else {
            drop(cache);
            return unavailable(paths);
        };
        for p in paths {
            if let Some(png) = c.get(&p) {
                hits.push((p, png.to_vec()));
            } else {
                misses.push(p);
            }
        }
    }
    for (path, png) in hits {
        emit(path, IconOutcome::Png(png));
    }
    if misses.is_empty() {
        return;
    }
    let extract_one = |p: String, com: Result<(), IconFailure>| {
        if crate::trace::spike::is_stale(&p) {
            return;
        }
        // `is_generic` は、もう無いファイルにも真を返す。フォルダの行以外に当てない。
        if com.is_ok() && folders.contains(&p) && is_generic(&p) {
            return emit(p, IconOutcome::GenericFolder);
        }
        let outcome = com.and_then(|_| extract(&p));
        if let Err(reason) = &outcome {
            // 失敗した共有へ、記録のためだけに再度アクセスしない。
            crate::commands::trace_command(
                "icon:extract_failed",
                serde_json::json!({
                    "path": p,
                    "reason": format!("{reason:?}"),
                    "transient": reason.is_transient(),
                }),
            );
        }
        let outcome = {
            let mut cache = icons.lock().unwrap();
            match (cache.as_mut(), outcome) {
                (None, _) => IconOutcome::Unavailable,
                (Some(c), Ok(png)) => {
                    c.insert(p.clone(), png.clone(), cap);
                    IconOutcome::Png(png)
                }
                // 別の worker が挿入していれば、その分を返す。
                (Some(c), Err(reason)) => match c.get(&p) {
                    Some(png) => IconOutcome::Png(png.to_vec()),
                    None => IconOutcome::Failed(reason),
                },
            }
        };
        emit(p, outcome);
    };
    if let Ok(pool) = &*ICON_POOL {
        // 1 件ずつ独立に積み、遅い共有と同じ塊に後続のパスを閉じ込めない。
        pool.scope_fifo(|scope| {
            for p in misses {
                let run = &extract_one;
                scope.spawn_fifo(move |_| {
                    let com = ICON_COM.with(|c| *c.get_or_init(init_icon_com));
                    run(p, com);
                });
            }
        });
    } else {
        let com = init_icon_com();
        for p in misses {
            extract_one(p, com);
        }
        if com.is_ok() {
            // SAFETY: このスレッドで成功した初期化と対にする。
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snotra_core::config::Config;
    use snotra_core::engine::Engine;
    use snotra_core::history::HistoryStore;

    // 専用プールを意図的に止める 2 試験が互いの空きを奪わないようにする。
    static STALL_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    // 順序を問わない既存テスト用。重複も含めて要求に対応づける。
    fn collect_icons(
        state: &AppState,
        icons: &IconCacheState,
        paths: Vec<String>,
        extract: impl Fn(&str) -> Result<Vec<u8>, IconFailure> + Sync,
    ) -> Vec<(String, IconOutcome)> {
        let (tx, rx) = std::sync::mpsc::channel();
        load_icon_pngs_with(
            state,
            icons,
            paths.clone(),
            &Default::default(),
            |_| false,
            extract,
            move |p, result| {
                tx.send((p, result)).unwrap();
            },
        );
        let mut got: Vec<_> = rx.into_iter().collect();
        assert_eq!(got.len(), paths.len());
        paths
            .into_iter()
            .map(|p| {
                let i = got.iter().position(|(key, _)| *key == p).unwrap();
                got.swap_remove(i)
            })
            .collect()
    }

    #[test]
    fn shell_query_failure_stops_retries_but_missing_handle_can_recover() {
        assert!(!IconFailure::ShellQueryFailed(0).is_transient());
        assert!(!IconFailure::ShellQueryFailed(53).is_transient());
        assert!(IconFailure::NoIconHandle.is_transient());
    }

    #[test]
    fn only_generic_folders_skip_extraction_and_cache() {
        let state = state_with_limit(1, true);
        let (icons, mut keys) = loaded_cache(1);
        let got = std::sync::Mutex::new(Vec::new());
        load_icon_pngs_with(
            &state,
            &icons,
            paths(&["k0", "folder", "file"]),
            &paths(&["k0", "folder"]).into_iter().collect(),
            |_| true,
            |p| {
                assert_eq!(p, "file", "標準のフォルダは抽出しない");
                Ok(EXTRACTED.to_vec())
            },
            |p, result| got.lock().unwrap().push((p, result)),
        );
        let mut got = got.into_inner().unwrap();
        assert_eq!(got.remove(0), cached("k0"), "キャッシュにある絵が先に立つ");
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            [
                extracted("file"),
                ("folder".to_owned(), IconOutcome::GenericFolder)
            ]
        );
        keys.push("file".to_owned());
        assert_eq!(keys_of(&icons), keys);
    }

    #[test]
    fn hit_and_fast_miss_arrive_while_one_path_is_blocked() {
        use std::sync::mpsc;
        use std::time::Duration;
        let _guard = STALL_TEST.lock().unwrap();
        let timeout = Duration::from_secs(5);
        let (tx, rx) = mpsc::channel();
        let (started, blocked) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let wait = std::sync::Mutex::new(wait);
        let loader = std::thread::spawn(move || {
            let state = state_with_limit(1, true);
            let (icons, _) = loaded_cache(1);
            load_icon_pngs_with(
                &state,
                &icons,
                paths(&["slow", "fast", "k0"]),
                &Default::default(),
                |_| false,
                |p| {
                    if p == "slow" {
                        started.send(()).unwrap();
                        wait.lock().unwrap().recv_timeout(timeout * 3).unwrap();
                    }
                    Ok(EXTRACTED.to_vec())
                },
                |p, result| tx.send((p, result)).unwrap(),
            );
        });
        blocked.recv_timeout(timeout).unwrap();
        let hit = rx.recv_timeout(timeout);
        let fast = rx.recv_timeout(timeout);
        release.send(()).unwrap();
        loader.join().unwrap();
        assert_eq!(hit.unwrap(), cached("k0"));
        assert_eq!(fast.unwrap(), extracted("fast"));
        assert_eq!(rx.into_iter().collect::<Vec<_>>(), [extracted("slow")]);
    }

    /// 結果リストの長さを決める 3 つの設定をどれも `limit` にした状態。上限はその定数倍になる。
    fn state_with_limit(limit: usize, show_icons: bool) -> AppState {
        // 実 `history.bin` を読まない（#963・#1306）。存在しないパスを渡すと `load_in` は空で返す。
        let history = HistoryStore::load_in(
            &std::env::temp_dir().join(format!("snotra-icon-test-{}-unused", std::process::id())),
        );
        let mut config = Config::default();
        config.appearance.show_icons = show_icons;
        config.appearance.visible_rows = Some(limit);
        config.search.result_limit = Some(limit);
        config.search.recent_limit = Some(limit);
        AppState::new(Engine::new(Vec::new(), history, config), false)
    }

    fn cap_of(state: &AppState) -> usize {
        state.read_config(Config::icon_cache_cap)
    }

    /// `n` 件を保持した、保存の要求が無いキャッシュと、そのキー（挿入順）。
    ///
    /// **必ず読み込み済み（`Some`）で始める**——`None` から始めると、実プロファイルの `icons.bin` を読む。
    fn loaded_cache(n: usize) -> (IconCacheState, Vec<String>) {
        let keys: Vec<String> = (0..n).map(|i| format!("k{i}")).collect();
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        let cache = IconCache::clean_with_keys(&refs);
        (IconCacheState::new(Some(cache)), keys)
    }

    #[test]
    fn raised_cap_reaches_a_loaded_cache() {
        let old_cap = cap_of(&state_with_limit(1, true));
        let state = state_with_limit(2, true);
        let (icons, mut expected) = loaded_cache(old_cap);

        let cap = ensure_icon_cache_loaded_if_enabled(&state, &icons).expect("表示は有効");

        let mut guard = icons.lock().unwrap();
        let cache = guard.as_mut().unwrap();
        assert!(!cache.is_dirty(), "上げただけでは保存を要求しない");
        for i in old_cap..cap_of(&state) {
            cache.insert(format!("k{i}"), vec![0], cap);
            expected.push(format!("k{i}"));
        }
        assert_eq!(cache.keys(), expected, "新しい上限まで保持する");
        cache.insert("over".to_string(), vec![0], cap);
        assert_eq!(cache.keys().len(), cap_of(&state), "新しい上限は超えない");
    }

    /// 挿入が 1 件も無い取得でも縮む（すべてキャッシュにある取得が続くと、挿入は来ない）。
    #[test]
    fn lowered_cap_evicts_oldest_without_any_insert() {
        let old_cap = cap_of(&state_with_limit(2, true));
        let state = state_with_limit(1, true);
        let (icons, keys) = loaded_cache(old_cap);

        ensure_icon_cache_loaded_if_enabled(&state, &icons);

        let guard = icons.lock().unwrap();
        let cache = guard.as_ref().unwrap();
        assert_eq!(
            cache.keys(),
            keys[old_cap - cap_of(&state)..],
            "新しい上限まで、古い順に退避する"
        );
        assert!(cache.is_dirty(), "次の保存で `icons.bin` にも反映する");
    }

    #[test]
    fn unchanged_cap_neither_evicts_nor_requests_a_save() {
        let state = state_with_limit(1, true);
        let (icons, keys) = loaded_cache(cap_of(&state));

        ensure_icon_cache_loaded_if_enabled(&state, &icons);

        let guard = icons.lock().unwrap();
        let cache = guard.as_ref().unwrap();
        assert_eq!(cache.keys(), keys);
        assert!(!cache.is_dirty(), "変わらなければ保存を要求しない");
    }

    #[test]
    fn disabled_icons_drop_a_loaded_cache() {
        let state = state_with_limit(1, false);
        let (icons, _) = loaded_cache(1);

        assert_eq!(ensure_icon_cache_loaded_if_enabled(&state, &icons), None);
        assert!(icons.lock().unwrap().is_none());
    }

    /// 偽の抽出が返す PNG。`loaded_cache` の値（`[0]`）と区別できる。
    const EXTRACTED: [u8; 1] = [1];

    fn paths(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }

    fn cached(key: &str) -> (String, IconOutcome) {
        (key.to_string(), IconOutcome::Png(vec![0]))
    }

    fn extracted(key: &str) -> (String, IconOutcome) {
        (key.to_string(), IconOutcome::Png(EXTRACTED.to_vec()))
    }

    fn keys_of(icons: &IconCacheState) -> Vec<String> {
        let guard = icons.lock().unwrap();
        let keys = guard.as_ref().expect("キャッシュは読み込み済み").keys();
        keys.into_iter().map(str::to_string).collect()
    }

    /// 抽出の間に、別の worker の代わりにキャッシュを触る。**`lock` で待たない**——抽出の間も錠を
    /// 持つように退行したとき、固まらずに赤になる。
    fn during_extraction(icons: &IconCacheState, f: impl FnOnce(&mut Option<IconCache>)) {
        f(&mut icons.try_lock().expect("抽出の間は錠を持たない"));
    }

    /// 満杯のキャッシュで、最も古い要素と新しい要素を 1 回で要求する（#1692）。
    #[test]
    fn requested_hit_survives_eviction_by_the_same_request() {
        let state = state_with_limit(1, true);
        let (icons, mut keys) = loaded_cache(cap_of(&state));

        let got = collect_icons(&state, &icons, paths(&["new", "k0"]), |p| {
            assert_eq!(p, "new", "キャッシュにあるものは抽出しない");
            Ok(EXTRACTED.to_vec())
        });

        assert_eq!(got, [extracted("new"), cached("k0")]);
        keys.remove(0);
        keys.push("new".to_string());
        assert_eq!(
            keys_of(&icons),
            keys,
            "上限を超えず、最も古いものから落とす"
        );
    }

    #[test]
    fn stalled_icon_workers_leave_search_available() {
        use std::sync::mpsc;
        use std::time::Duration;

        let _guard = STALL_TEST.lock().unwrap();
        let timeout = Duration::from_secs(5);
        // 索引の構築も共有プールを使う。抽出を止める前に済ませ、検索だけを測る。
        let entries = (0..4096)
            .map(|i| snotra_core::indexer::AppEntry {
                name: if i == 0 {
                    "needle".to_owned()
                } else {
                    format!("item{i}")
                },
                target_path: format!(r"C:\fake\{i}.lnk"),
                is_folder: false,
            })
            .collect();
        let history = HistoryStore::load_in(
            &std::env::temp_dir().join(format!("snotra-icon-test-{}-unused", std::process::id())),
        );
        let mut config = Config::default();
        config.appearance.show_icons = true;
        let state =
            std::sync::Arc::new(AppState::new(Engine::new(entries, history, config), false));
        let threads = ICON_POOL.as_ref().unwrap().current_num_threads();
        let icon_state = state.clone();
        let icons = std::sync::Arc::new(loaded_cache(1).0);
        let loader_icons = icons.clone();
        let (started, workers) = mpsc::channel();
        let loader = std::thread::spawn(move || {
            let state = icon_state;
            let icons = loader_icons;
            let keys = (0..threads).map(|i| i.to_string()).collect();
            collect_icons(&state, &icons, keys, |_| {
                let (release, wait) = mpsc::channel();
                started
                    .send((std::thread::current().name().map(str::to_owned), release))
                    .unwrap();
                wait.recv_timeout(timeout * 3).unwrap();
                Ok(vec![1])
            });
        });
        let mut blocked = Vec::new();
        let mut isolated = true;
        for _ in 0..threads {
            let (name, release) = workers.recv_timeout(timeout).unwrap();
            isolated &= name.unwrap_or_default().starts_with("icon-extract-");
            blocked.push(release);
        }
        let (done, result) = mpsc::channel();
        let search = std::thread::spawn(move || {
            let count = state.engine.lock().unwrap().search("needle").len();
            let hit = collect_icons(&state, &icons, paths(&["k0"]), |_| {
                panic!("キャッシュヒットを再抽出した")
            });
            let _ = done.send((count, hit));
        });
        let count = result.recv_timeout(timeout);
        for release in blocked {
            release.send(()).unwrap();
        }
        loader.join().unwrap();
        search.join().unwrap();
        assert_eq!(count.unwrap(), (1, vec![cached("k0")]));
        assert!(isolated);
    }

    /// 完了順にかかわらず、要求したパスとそのアイコンの対を保つ。
    #[test]
    fn each_miss_gets_its_own_extraction() {
        let state = state_with_limit(1, true);
        let (icons, _) = loaded_cache(1);

        let got = collect_icons(&state, &icons, paths(&["a", "k0", "b"]), |p| {
            Ok(p.as_bytes().to_vec())
        });

        let own = |key: &str| {
            let png = IconOutcome::Png(key.as_bytes().to_vec());
            (key.to_string(), png)
        };
        assert_eq!(got, [own("a"), cached("k0"), own("b")]);
    }

    /// 抽出したものは、次の取得で抽出せずに返せ、`icons.bin` への保存も要求する。
    #[test]
    fn extracted_icon_is_cached_and_requests_a_save() {
        let state = state_with_limit(1, true);
        let (icons, _) = loaded_cache(0);

        collect_icons(&state, &icons, paths(&["new"]), |_| Ok(EXTRACTED.to_vec()));

        assert!(icons.lock().unwrap().as_ref().unwrap().is_dirty());
        let again = collect_icons(&state, &icons, paths(&["new"]), |p| {
            panic!("キャッシュにあるものを抽出した: {p}")
        });
        assert_eq!(again, [extracted("new")]);
    }

    /// 上限の式に入っていない行（instant コマンドなど）は、1 回の要求で上限を超えうる。
    #[test]
    fn extracted_icons_beyond_the_cap_are_all_returned() {
        let state = state_with_limit(1, true);
        let cap = cap_of(&state);
        let (icons, _) = loaded_cache(0);
        let names: Vec<String> = (0..cap + 2).map(|i| format!("n{i}")).collect();

        let got = collect_icons(&state, &icons, names.clone(), |_| Ok(EXTRACTED.to_vec()));

        let expected: Vec<_> = names.iter().map(|n| extracted(n)).collect();
        assert_eq!(got, expected);
        let retained = keys_of(&icons);
        assert_eq!(retained.len(), cap);
        assert!(retained.iter().all(|key| names.contains(key)));
    }

    #[test]
    fn requested_hit_survives_eviction_by_another_worker() {
        let state = state_with_limit(1, true);
        let cap = cap_of(&state);
        let (icons, _) = loaded_cache(cap);

        let got = collect_icons(&state, &icons, paths(&["k0", "new"]), |_| {
            during_extraction(&icons, |cache| {
                let cache = cache.as_mut().unwrap();
                for i in 0..cap {
                    cache.insert(format!("other{i}"), vec![2], cap);
                }
            });
            Ok(EXTRACTED.to_vec())
        });

        assert_eq!(got, [cached("k0"), extracted("new")]);
        assert_eq!(keys_of(&icons).len(), cap);
    }

    #[test]
    fn all_hits_neither_extract_nor_request_a_save() {
        let state = state_with_limit(1, true);
        let (icons, keys) = loaded_cache(cap_of(&state));

        let got = collect_icons(&state, &icons, paths(&["k1", "k0"]), |p| {
            panic!("キャッシュにあるものを抽出した: {p}")
        });

        assert_eq!(got, [cached("k1"), cached("k0")]);
        assert_eq!(keys_of(&icons), keys);
        assert!(!icons.lock().unwrap().as_ref().unwrap().is_dirty());
    }

    /// 通知済みのヒットは残し、破棄後に終わった抽出は返さない。
    #[test]
    fn cache_drop_invalidates_only_outstanding_extractions() {
        let state = state_with_limit(1, true);
        let (icons, _) = loaded_cache(1);

        let got = collect_icons(&state, &icons, paths(&["k0", "new"]), |_| {
            during_extraction(&icons, |cache| *cache = None);
            Ok(EXTRACTED.to_vec())
        });

        assert_eq!(
            got,
            [cached("k0"), ("new".to_owned(), IconOutcome::Unavailable)]
        );
        assert!(icons.lock().unwrap().is_none());
    }

    #[test]
    fn failure_reason_is_reported_for_every_occurrence() {
        let state = state_with_limit(1, true);
        let (icons, keys) = loaded_cache(1);

        let got = collect_icons(&state, &icons, paths(&["bad", "k0", "bad"]), |_| {
            Err(IconFailure::NoColorBitmap)
        });

        let bad = || {
            let reason = IconOutcome::Failed(IconFailure::NoColorBitmap);
            ("bad".to_string(), reason)
        };
        assert_eq!(got, [bad(), cached("k0"), bad()]);
        assert_eq!(keys_of(&icons), keys, "失敗したものは入れない");
    }

    #[test]
    fn failed_extraction_falls_back_to_what_another_worker_cached() {
        let state = state_with_limit(1, true);
        let cap = cap_of(&state);
        let (icons, _) = loaded_cache(0);

        let got = collect_icons(&state, &icons, paths(&["new"]), |p| {
            during_extraction(&icons, |cache| {
                cache.as_mut().unwrap().insert(p.to_string(), vec![0], cap);
            });
            Err(IconFailure::NoIconHandle)
        });

        assert_eq!(got, [cached("new")]);
    }
}
