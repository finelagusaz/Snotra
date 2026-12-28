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
/// ensure-loaded（件数上限の適用を含む）+ 3 段ロック規律（miss 収集 → ロック外抽出 → 挿入）。
/// show_icons=false 時は全 `Unavailable`。
pub(crate) fn load_icon_pngs(
    state: &AppState,
    icons: &IconCacheState,
    paths: Vec<String>,
) -> Vec<(String, IconOutcome)> {
    let Some(cap) = ensure_icon_cache_loaded_if_enabled(state, icons) else {
        return all_unavailable(paths);
    };
    // Step 1: miss 収集（1 ロック）
    let mut misses: Vec<String> = Vec::new();
    {
        let cache = icons.lock().unwrap();
        match cache.as_ref() {
            None => {
                return all_unavailable(paths);
            }
            Some(c) => {
                for p in &paths {
                    if c.get(p).is_none() {
                        misses.push(p.clone());
                    }
                }
            }
        }
    }
    // Step 2: ロック外抽出（rayon）。**失敗した path と理由も保持する**——落とすと
    // Step 3 で「キャッシュに無い」としか分からず、恒久/一過性の区別が消える（#692）。
    let extracted: Vec<(String, Result<Vec<u8>, IconFailure>)> = misses
        .into_par_iter()
        .map(|p| {
            let outcome = extract_png(&p);
            if let Err(reason) = &outcome {
                // #692: 失敗を握りつぶさず理由を残す。呼び出し側は「アイコンが無い」と
                // 「一時的に取れなかった」を区別できないため、ここが唯一の観測点である。
                crate::commands::trace_command(
                    "icon:extract_failed",
                    serde_json::json!({
                        "path": p,
                        "reason": format!("{reason:?}"),
                        "transient": reason.is_transient(),
                        "exists": std::path::Path::new(&p).exists(),
                    }),
                );
            }
            (p, outcome)
        })
        .collect();
    // Step 3: 挿入して owned で返す（clone・16x16 PNG ≤8 件ゆえ許容）
    let mut cache = icons.lock().unwrap();
    let Some(c) = cache.as_mut() else {
        return all_unavailable(paths);
    };
    // 失敗の理由は path 単位で引けるようにしてから挿入する。
    let mut failures: std::collections::HashMap<String, IconFailure> =
        std::collections::HashMap::new();
    for (p, outcome) in extracted {
        match outcome {
            Ok(png) => c.insert(p, png, cap),
            Err(reason) => {
                failures.insert(p, reason);
            }
        }
    }
    paths
        .into_iter()
        .map(|p| {
            // キャッシュにあれば PNG。無ければ、この呼び出しで失敗した理由を返す。
            // どちらでもない（= Step 1 では在ったのに、返す前に退避された）なら、恒久扱いしないよう
            // `Unavailable` にする。退避したのは上の挿入か、並行する worker である（#1692）。
            let outcome = match c.get(&p) {
                Some(png) => IconOutcome::Png(png.to_vec()),
                None => match failures.remove(&p) {
                    Some(reason) => IconOutcome::Failed(reason),
                    None => IconOutcome::Unavailable,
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
}
