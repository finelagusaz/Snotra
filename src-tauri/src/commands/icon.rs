use rayon::prelude::*;

use crate::icon::{IconCache, IconCacheState, IconFailure, extract_png};
use crate::state::AppState;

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
    /// 抽出が失敗した。`IconFailure::is_transient` が再試行の可否を示す。
    Failed(IconFailure),
    /// キャッシュ自体が使えなかった（`show_icons=false`、または無効化と競合）。
    /// パス固有の失敗ではないので、**恒久的な欠落として扱ってはならない**。
    Unavailable,
}

fn all_unavailable(paths: Vec<String>) -> Vec<(String, IconOutcome)> {
    paths
        .into_iter()
        .map(|p| (p, IconOutcome::Unavailable))
        .collect()
}

/// egui worker 用: paths のアイコン PNG を（キャッシュ get-or-extract-insert して）owned で返す。
/// ensure-loaded（件数上限の適用を含む）+ 3 段ロック規律（ヒットの複製 → ロック外抽出 → 挿入）。
/// show_icons=false 時は全 `Unavailable`。
///
/// **返す PNG を、挿入した後のキャッシュから引き直さない。** 取得の間に、この取得の挿入や並行する
/// worker が、要求したものを退避しうる（#1692）。
///
/// 抽出の間にキャッシュが捨てられ、別の worker が読み直していると、捨てる前にキャッシュにあった
/// 版を返しうる（受容する残余）。その版は返すだけで、読み直したキャッシュへは入れない。
pub(crate) fn load_icon_pngs(
    state: &AppState,
    icons: &IconCacheState,
    paths: Vec<String>,
) -> Vec<(String, IconOutcome)> {
    load_icon_pngs_with(state, icons, paths, extract_png)
}

/// [`load_icon_pngs`] の中身。抽出を引数で受けるのは、テストがシェルを呼ばずに、抽出の成否と、
/// 抽出の間に起きる並行の変化（別の worker の挿入・キャッシュの破棄）を決めるためである。
fn load_icon_pngs_with(
    state: &AppState,
    icons: &IconCacheState,
    paths: Vec<String>,
    extract: impl Fn(&str) -> Result<Vec<u8>, IconFailure> + Sync,
) -> Vec<(String, IconOutcome)> {
    let Some(cap) = ensure_icon_cache_loaded_if_enabled(state, icons) else {
        return all_unavailable(paths);
    };
    // Step 1: キャッシュにあるものを複製する（1 ロック）。無いものは `None` のまま次へ渡す。
    let requested: Vec<(String, Option<Vec<u8>>)> = {
        let cache = icons.lock().unwrap();
        let Some(c) = cache.as_ref() else {
            return all_unavailable(paths);
        };
        paths
            .into_iter()
            .map(|p| {
                let hit = c.get(&p).map(<[u8]>::to_vec);
                (p, hit)
            })
            .collect()
    };
    // Step 2: 無いものだけをロック外で抽出する（rayon）。結果は `requested` の `None` と同じ順に並ぶ。
    // **キャッシュにあるものを rayon へ流さない**——検索や索引の構築が同じスレッドを使っていると、
    // 抽出の要らないものまで空きを待つ。
    let misses: Vec<&str> = requested
        .iter()
        .filter(|(_, hit)| hit.is_none())
        .map(|(p, _)| p.as_str())
        .collect();
    let extracted: Vec<Result<Vec<u8>, IconFailure>> = misses
        .into_par_iter()
        .map(|p| {
            let outcome = extract(p);
            if let Err(reason) = &outcome {
                // #692: 失敗を握りつぶさず理由を残す。呼び出し側は「アイコンが無い」と
                // 「一時的に取れなかった」を区別できないため、ここが唯一の観測点である。
                crate::commands::trace_command(
                    "icon:extract_failed",
                    serde_json::json!({
                        "path": p,
                        "reason": format!("{reason:?}"),
                        "transient": reason.is_transient(),
                        "exists": std::path::Path::new(p).exists(),
                    }),
                );
            }
            outcome
        })
        .collect();
    // Step 3: 抽出したものを挿入し、手元の PNG を返す（1 ロック）。
    let mut cache = icons.lock().unwrap();
    let Some(c) = cache.as_mut() else {
        return all_unavailable(requested.into_iter().map(|(p, _)| p).collect());
    };
    let mut extracted = extracted.into_iter();
    requested
        .into_iter()
        .map(|(p, hit)| {
            if let Some(png) = hit {
                return (p, IconOutcome::Png(png));
            }
            let outcome = match extracted.next().expect("無いものと同じ数だけ抽出した")
            {
                Ok(png) => {
                    c.insert(p.clone(), png.clone(), cap);
                    IconOutcome::Png(png)
                }
                // 抽出の間に、並行する worker が同じ path を入れていれば、それを返す。
                Err(reason) => match c.get(&p) {
                    Some(png) => IconOutcome::Png(png.to_vec()),
                    None => IconOutcome::Failed(reason),
                },
            };
            (p, outcome)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use snotra_core::config::Config;
    use snotra_core::engine::Engine;
    use snotra_core::history::HistoryStore;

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

        let got = load_icon_pngs_with(&state, &icons, paths(&["new", "k0"]), |p| {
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

    /// 抽出の結果は、要求の順だけでパスと対になる。取り違えると、別のファイルのアイコンが行に出る。
    #[test]
    fn each_miss_gets_its_own_extraction() {
        let state = state_with_limit(1, true);
        let (icons, _) = loaded_cache(1);

        let got = load_icon_pngs_with(&state, &icons, paths(&["a", "k0", "b"]), |p| {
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

        load_icon_pngs_with(&state, &icons, paths(&["new"]), |_| Ok(EXTRACTED.to_vec()));

        assert!(icons.lock().unwrap().as_ref().unwrap().is_dirty());
        let again = load_icon_pngs_with(&state, &icons, paths(&["new"]), |p| {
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

        let got = load_icon_pngs_with(&state, &icons, names.clone(), |_| Ok(EXTRACTED.to_vec()));

        let expected: Vec<_> = names.iter().map(|n| extracted(n)).collect();
        assert_eq!(got, expected);
        assert_eq!(keys_of(&icons), names[2..], "保持するのは上限まで");
    }

    #[test]
    fn requested_hit_survives_eviction_by_another_worker() {
        let state = state_with_limit(1, true);
        let cap = cap_of(&state);
        let (icons, _) = loaded_cache(cap);

        let got = load_icon_pngs_with(&state, &icons, paths(&["k0", "new"]), |_| {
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

        let got = load_icon_pngs_with(&state, &icons, paths(&["k1", "k0"]), |p| {
            panic!("キャッシュにあるものを抽出した: {p}")
        });

        assert_eq!(got, [cached("k1"), cached("k0")]);
        assert_eq!(keys_of(&icons), keys);
        assert!(!icons.lock().unwrap().as_ref().unwrap().is_dirty());
    }

    /// 捨てられたキャッシュを建て直さない。手元の PNG も返さない（捨てたのは、古いか不要だから）。
    #[test]
    fn cache_dropped_during_extraction_makes_everything_unavailable() {
        let state = state_with_limit(1, true);
        let (icons, _) = loaded_cache(1);

        let got = load_icon_pngs_with(&state, &icons, paths(&["k0", "new"]), |_| {
            during_extraction(&icons, |cache| *cache = None);
            Ok(EXTRACTED.to_vec())
        });

        assert_eq!(got, all_unavailable(paths(&["k0", "new"])));
        assert!(icons.lock().unwrap().is_none());
    }

    #[test]
    fn failure_reason_is_reported_for_every_occurrence() {
        let state = state_with_limit(1, true);
        let (icons, keys) = loaded_cache(1);

        let got = load_icon_pngs_with(&state, &icons, paths(&["bad", "k0", "bad"]), |_| {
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

        let got = load_icon_pngs_with(&state, &icons, paths(&["new"]), |p| {
            during_extraction(&icons, |cache| {
                cache.as_mut().unwrap().insert(p.to_string(), vec![0], cap);
            });
            Err(IconFailure::NoIconHandle)
        });

        assert_eq!(got, [cached("new")]);
    }
}
