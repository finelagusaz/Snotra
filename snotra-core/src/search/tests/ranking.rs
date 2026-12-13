//! top-k 選択・タイブレーク・履歴ブースト正規化・文字ビットマスクのテスト。

use super::common::{empty_history, make_entries, pool_of};
use crate::config::SearchHistoryNormalizationConfig;
use crate::indexer::AppEntry;
use crate::query::{char_bitmask, normalize_for_match};
use crate::search::scoring::{ScoredEntry, TopK, adjusted_history_boost, name_prefix_key};
use crate::search::*;
use nucleo_matcher::Utf32String;

#[test]
fn search_top_k_replaces_worst_when_better_arrives_late() {
    let entries = make_entries(&["appabcdefghij", "appabcdefghi", "appx", "app"]);
    let mut engine = SearchEngine::new(entries);

    let results = engine.search("app", 2, &empty_history(), SearchMode::Prefix);
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();

    assert_eq!(names, vec!["app", "appx"]);
}

#[test]
fn search_top_k_is_independent_from_input_order() {
    let ordered = make_entries(&["appabcdefghij", "appabcdefghi", "appx", "app"]);
    let reversed = make_entries(&["app", "appx", "appabcdefghi", "appabcdefghij"]);
    let mut ordered_engine = SearchEngine::new(ordered);
    let mut reversed_engine = SearchEngine::new(reversed);

    let ordered_results = ordered_engine.search("app", 2, &empty_history(), SearchMode::Prefix);
    let reversed_results = reversed_engine.search("app", 2, &empty_history(), SearchMode::Prefix);

    let ordered_names: Vec<&str> = ordered_results.iter().map(|r| r.name.as_str()).collect();
    let reversed_names: Vec<&str> = reversed_results.iter().map(|r| r.name.as_str()).collect();

    assert_eq!(ordered_names, vec!["app", "appx"]);
    assert_eq!(reversed_names, vec!["app", "appx"]);
}

#[test]
fn rank_cmp_breaks_full_tie_with_target_path() {
    // tie-break キーは score→last_launched→（名前の先頭 8 バイトの鍵）→lower_name→path。**`index` は順序に不参加である**
    // ——`ScoredEntry` は `index` を持つが、それは `paths` からフルパスを組み立てるための
    // 添字であって順序のキーではない。index の小さい `B` が後ろへ回ることがそれを示す。
    let paths = PathStore::build(vec![
        AppEntry {
            name: "tool".into(),
            target_path: "C:\\B\\tool.exe".into(),
            is_folder: false,
        },
        AppEntry {
            name: "tool".into(),
            target_path: "C:\\A\\tool.exe".into(),
            is_folder: false,
        },
    ]);
    let ra = ScoredEntry::new(100, 200, "tool", &paths, 0);
    let rb = ScoredEntry::new(100, 200, "tool", &paths, 1);
    let mut scored = [ra, rb];
    scored.sort();
    assert_eq!(paths.to_path(scored[0].index), "C:\\A\\tool.exe");
    assert_eq!(paths.to_path(scored[1].index), "C:\\B\\tool.exe");
}

/// 鍵が違う 2 つの名前で、鍵の大小が `str::cmp` と同じ向きになる（#1664）。鍵が等しい組は
/// 比較を名前へ落とすので、ここでは何も言わない（並びの全体は下の同点のテストが見る）。
#[test]
fn name_prefix_key_orders_like_str_cmp() {
    let mut names: Vec<String> = [
        "",
        "a",
        "ab",
        "abcdefgh",  // 8 バイトちょうど
        "abcdefgha", // 9 バイト・先頭 8 バイトが上と同じ
        "abcdefghb",
        "abcdefg",   // 7 バイト・上の接頭辞
        "abcdefg\0", // 実の 0 で 8 バイト目を埋めた名前
        "abd",
        "b",
        "microsoft edge",
        "microsoft teams",
        "microsof",
        "zzzzzzzz",
        "あいう", // 9 バイト（3 バイト × 3）・8 バイト目が文字の途中
        "あいえ",
        "あい",
        "abcdefgあ", // マルチバイトが 8 バイト目をまたぐ
        "abcdefgい",
        "abcdefg~",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // 疑似乱数の名前を足す（先頭の文字の種類を絞り、鍵が近い組を多く作る）。
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    for _ in 0..300 {
        let len = (x % 12) as usize;
        let mut s = String::new();
        for _ in 0..len {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            s.push(['a', 'b', 'c', '\0', 'あ', '~'][(x % 6) as usize]);
        }
        x = x.wrapping_add(0x9e37_79b9);
        names.push(s);
    }
    for a in &names {
        for b in &names {
            let (ka, kb) = (name_prefix_key(a), name_prefix_key(b));
            if ka != kb {
                assert_eq!(ka.cmp(&kb), a.as_str().cmp(b.as_str()), "{a:?} vs {b:?}");
            }
        }
    }
}

/// 点も最終起動も同じ候補（同点）が、名前の昇順→パスの順に並ぶ。先頭 8 バイトが同じ名前と、
/// 同名で別のパスの組を含める（#1664: 鍵を前段に置いても並びが変わらない）。
#[test]
fn tie_order_with_shared_8_byte_prefix_is_name_then_path() {
    let entry = |name: &str, path: &str| AppEntry {
        name: name.into(),
        target_path: path.into(),
        is_folder: false,
    };
    let mut engine = SearchEngine::new(vec![
        entry("Microsoft Teams", "C:\\p\\teams.lnk"),
        entry("Microsoft Edge", "C:\\q\\edge.lnk"),
        entry("Microsoft Edge", "C:\\p\\edge.lnk"),
        entry("Microsoft Edge Beta", "C:\\p\\edgebeta.lnk"),
        entry("Microsof", "C:\\p\\microsof.lnk"),
        entry("Microsoft", "C:\\p\\microsoft.lnk"),
    ]);
    // Substring の点は一致位置だけで決まり、全件が位置 0 で同点になる。
    let got: Vec<(String, String)> = engine
        .search("microsof", 10, &empty_history(), SearchMode::Substring)
        .into_iter()
        .map(|r| (r.name, r.path))
        .collect();
    let want: Vec<(String, String)> = [
        ("Microsof", "C:\\p\\microsof.lnk"),
        ("Microsoft", "C:\\p\\microsoft.lnk"),
        ("Microsoft Edge", "C:\\p\\edge.lnk"),
        ("Microsoft Edge", "C:\\q\\edge.lnk"),
        ("Microsoft Edge Beta", "C:\\p\\edgebeta.lnk"),
        ("Microsoft Teams", "C:\\p\\teams.lnk"),
    ]
    .iter()
    .map(|(n, p)| (n.to_string(), p.to_string()))
    .collect();
    assert_eq!(got, want);
}

#[test]
fn adjusted_history_boost_disabled_uses_raw_value() {
    let adjusted = adjusted_history_boost(SearchMode::Fuzzy, 100, 250, SearchOptions::default());
    assert_eq!(adjusted, 250);
}

#[test]
fn adjusted_history_boost_caps_only_in_fuzzy_mode() {
    let config = SearchOptions {
        normalization: SearchHistoryNormalizationConfig::FuzzyRelativeCap,
        fuzzy_history_cap_ratio: 0.30,
        ..SearchOptions::default()
    };
    let adjusted = adjusted_history_boost(SearchMode::Prefix, 100, 250, config);
    assert_eq!(adjusted, 250);
}

#[test]
fn adjusted_history_boost_caps_fuzzy_history_by_base_ratio() {
    let config = SearchOptions {
        normalization: SearchHistoryNormalizationConfig::FuzzyRelativeCap,
        fuzzy_history_cap_ratio: 0.30,
        ..SearchOptions::default()
    };
    let adjusted = adjusted_history_boost(SearchMode::Fuzzy, 100, 250, config);
    assert_eq!(adjusted, 30);
}

#[test]
fn adjusted_history_boost_zeroes_when_base_is_non_positive() {
    let config = SearchOptions {
        normalization: SearchHistoryNormalizationConfig::FuzzyRelativeCap,
        fuzzy_history_cap_ratio: 0.30,
        ..SearchOptions::default()
    };
    let adjusted = adjusted_history_boost(SearchMode::Fuzzy, -50, 250, config);
    assert_eq!(adjusted, 0);
}

#[test]
fn bitmask_lowercase_letters() {
    let mask = char_bitmask("abc");
    assert_ne!(mask & (1 << 0), 0); // a
    assert_ne!(mask & (1 << 1), 0); // b
    assert_ne!(mask & (1 << 2), 0); // c
    assert_eq!(mask & (1 << 3), 0); // d not present
}

#[test]
fn bitmask_digits() {
    let mask = char_bitmask("a1b2");
    assert_ne!(mask & (1 << 0), 0); // a
    assert_ne!(mask & (1 << 1), 0); // b
    assert_ne!(mask & (1 << 27), 0); // '1' = bit 26+1
    assert_ne!(mask & (1 << 28), 0); // '2' = bit 26+2
}

#[test]
fn bitmask_non_alnum_ignored() {
    let mask = char_bitmask("a-b.c");
    assert_ne!(mask & (1 << 0), 0); // a
    assert_ne!(mask & (1 << 1), 0); // b
    assert_ne!(mask & (1 << 2), 0); // c
    // '-' and '.' don't set any bits
    assert_eq!(mask.count_ones(), 3);
}

#[test]
fn bitmask_filter_skips_non_matching_entries() {
    // "xyz" のクエリでビットマスクが "Firefox" にマッチしないことを確認
    let entries = make_entries(&["Firefox", "Chrome", "Xyzer"]);
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("xyz", 8, &empty_history(), SearchMode::Fuzzy);
    // "Firefox" と "Chrome" は x,y,z の全文字を含まないのでスキップされる
    // "Xyzer" は x,y,z を含むのでマッチ候補になる
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "Xyzer");
}

#[test]
fn bitmask_filter_does_not_skip_accented_entries() {
    // 照合の入口がアクセントを畳む（é→e）ので、どのモードもアクセント付きの名前に当たる。
    // ビットマスクフィルタ（全モードで通る・#1445）がアクセント付きエントリを除外してはならない
    for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
        let entries = vec![AppEntry {
            name: "Café".to_string(),
            target_path: "C:\\fake\\Café.lnk".to_string(),
            is_folder: false,
        }];
        let mut engine = SearchEngine::new(entries);
        let results = engine.search("cafe", 8, &empty_history(), mode);
        assert_eq!(results.len(), 1, "{mode:?}");
        assert_eq!(results[0].name, "Café");
    }
}

/// 直後に打った英数字が Fuzzy の needle から消える文字。照合器へ渡す needle は書記素ごとの先頭の 1 文字なので、
/// Grapheme_Cluster_Break=Prepend の文字（U+0600 など）が当たる。
fn chars_hiding_next_alnum() -> Vec<char> {
    (0..=0x10FFFF_u32)
        .filter_map(char::from_u32)
        .filter(|c| {
            let norm = normalize_for_match(&format!("{c}a")).into_owned();
            char_bitmask(&norm) != 0
                && !Utf32String::from(norm.as_str())
                    .slice(..)
                    .chars()
                    .any(|x| x == 'a')
        })
        .collect()
}

/// 回帰テスト: クエリのマスクに立つ英数字が needle から消えても、照合で当たる名前をプレフィルタが棄却しない（#1591）。
///
/// 非 ASCII の名前のマスクが全ビットであること（`name_char_mask`）に頼る。
#[test]
fn bitmask_filter_keeps_fuzzy_matches_when_needle_drops_alnum() {
    let hiding = chars_hiding_next_alnum();
    assert!(
        !hiding.is_empty(),
        "該当する文字が無いと、下の検査が空振りする"
    );
    let entry = |name: String, file: String| AppEntry {
        name,
        target_path: format!("D:\\x\\{file}.exe"),
        is_folder: false,
    };
    let entries = || -> Vec<AppEntry> {
        hiding
            .iter()
            .enumerate()
            .flat_map(|(i, c)| {
                [
                    entry(format!("{c}xyz"), format!("n{i}")),
                    // 表示名は当たらず、file name だけが当たる。
                    entry(format!("zzz{i}"), format!("{c}q{i}")),
                ]
            })
            .collect()
    };
    // `new` と、保存の経路（`new_with_cached_masks`）では、マスクを作る関数が違う。
    let (tree, masks) = crate::indexer::derive_columns(entries()).into_cached_masks();
    let cached = SearchEngine::new_with_cached_masks(tree, masks, false).into_column_file_form();
    for (label, mut engine) in [("new", SearchEngine::new(entries())), ("cached", cached)] {
        for (i, c) in hiding.iter().enumerate() {
            for (query, name) in [
                (format!("{c}a"), format!("{c}xyz")),
                (format!("{c}a."), format!("zzz{i}")),
            ] {
                // 直前のクエリの候補を再利用させない。
                let _ = engine.search("zzzz", 8, &empty_history(), SearchMode::Fuzzy);
                let results = engine.search(&query, 10_000, &empty_history(), SearchMode::Fuzzy);
                assert!(
                    results.iter().any(|r| r.name == name),
                    "{label}: {query:?} が {name:?} に当たらない"
                );
            }
        }
    }
}

/// `formal/Snotra/Search/Prefilter.lean` の定理は、クエリのマスクが正規化したクエリから作られることを前提にする。
#[test]
fn query_mask_is_taken_from_normalized_query() {
    let plan = prepare_query_plan("CAFÉ", SearchMode::Fuzzy, &SearchOptions::default())
        .expect("非空クエリは QueryPlan を生成する");
    assert_eq!(plan.query_mask, char_bitmask("cafe"));
    // ケースフォールディングで ASCII へ落ちる字（`ẛ` → `ṡ` → `s`）も、クエリのマスクに入る（#1593）。
    let plan = prepare_query_plan("ẛx", SearchMode::Fuzzy, &SearchOptions::default())
        .expect("非空クエリは QueryPlan を生成する");
    assert_eq!(plan.query_mask, char_bitmask("sx"));
}

/// **`formal/Snotra/Search/Prefilter.lean` の仮定 (D) を、全コードポイント 1 文字と英数字の列で測る。**
/// 英数字は `a` と `0` だけを試し、3 文字以上の列は見ない。
#[test]
fn premise_prefilter_needle_drops_alnum_only_behind_non_ascii() {
    let mut dropped = 0;
    let mut broken = Vec::new();
    for c in (0..=0x10FFFF_u32).filter_map(char::from_u32) {
        for x in ['a', '0'] {
            let needle = Utf32String::from(format!("{c}{x}").as_str());
            if needle.slice(..).chars().any(|n| n == x) {
                continue;
            }
            dropped += 1;
            if needle.slice(..).chars().all(|n| n.is_ascii()) {
                broken.push(c as u32);
            }
        }
    }
    assert!(dropped > 0, "英数字が消える列が無く、検査が空振りしている");
    assert!(
        broken.is_empty(),
        "英数字が消えて ASCII だけが残る: {broken:X?}"
    );
}

// --- TopK 単体テスト（#602: top-k 更新規則の一元化） ---

/// index i を name "e{i}" に対応させる索引（`TopK::into_results` の照合用）。
fn topk_entries(n: usize) -> PathStore {
    PathStore::build(
        (0..n)
            .map(|i| AppEntry {
                name: format!("e{i}"),
                target_path: format!("C:\\fake\\e{i}.lnk"),
                is_folder: false,
            })
            .collect(),
    )
}

/// score と index を指定した `ScoredEntry`。lower_name は索引から借用し、フルパスは
/// `paths` + `index` から組み立てるため、`paths` は TopK より長生きする必要がある。
fn se(score: i64, index: usize, paths: &PathStore) -> ScoredEntry<'_> {
    ScoredEntry::new(score, 0, paths.name_at(index), paths, index)
}

/// `(score, index)` 列を limit の TopK に push し、best-first の name 列を返す。
fn topk_names(limit: usize, scores: &[(i64, usize)], paths: &PathStore) -> Vec<String> {
    let mut t = TopK::new(limit);
    for &(score, index) in scores {
        t.push(se(score, index, paths));
    }
    t.into_results(paths).into_iter().map(|r| r.name).collect()
}

#[test]
fn topk_replaces_worst_when_better_arrives_late() {
    // limit 2 が満杯（10,20）後に、worst(10) より良い 30 が来たら置換する。
    let entries = topk_entries(3);
    let names = topk_names(2, &[(10, 0), (20, 1), (30, 2)], &entries);
    assert_eq!(names, vec!["e2", "e1"]); // best-first: 30, 20
}

#[test]
fn topk_limit_zero_stays_empty() {
    let entries = topk_entries(3);
    let names = topk_names(0, &[(10, 0), (20, 1), (30, 2)], &entries);
    assert!(names.is_empty());
}

#[test]
fn topk_limit_one_keeps_best() {
    let entries = topk_entries(3);
    let names = topk_names(1, &[(10, 0), (30, 1), (20, 2)], &entries);
    assert_eq!(names, vec!["e1"]); // 最高スコア 30 のみ
}

#[test]
fn topk_under_capacity_keeps_all_best_first() {
    // 候補が limit 未満なら全件を best-first で返す。
    let entries = topk_entries(3);
    let names = topk_names(5, &[(10, 0), (30, 1), (20, 2)], &entries);
    assert_eq!(names, vec!["e1", "e2", "e0"]); // 30, 20, 10
}

#[test]
fn topk_over_capacity_keeps_top_k() {
    // 候補が limit 超過なら上位 K 件を best-first で返す。
    let entries = topk_entries(4);
    let names = topk_names(2, &[(10, 0), (40, 1), (20, 2), (30, 3)], &entries);
    assert_eq!(names, vec!["e1", "e3"]); // 40, 30
}

#[test]
fn topk_full_tie_keeps_first_inserted_and_does_not_thrash() {
    // 完全 tie（score/last_launched/lower_name/path すべて同一）では cmp == Equal ゆえ
    // 満杯後の候補は置換しない（Ordering::Less のときだけ置換）。
    let entries = topk_entries(1);
    let names = topk_names(2, &[(100, 0), (100, 0), (100, 0)], &entries);
    assert_eq!(names.len(), 2); // limit 分だけ保持、3 件目は Equal で不採用
    assert!(names.iter().all(|n| n == "e0"));
}

#[test]
fn topk_merge_is_order_independent() {
    // task 統合（merge）の順序を変えても最終集合は同一。
    let entries = topk_entries(4);
    let build = |seed: &[(i64, usize)]| {
        let mut t = TopK::new(2);
        for &(s, i) in seed {
            t.push(se(s, i, &entries));
        }
        t
    };

    let mut a1 = build(&[(10, 0), (40, 1)]);
    a1.merge(build(&[(20, 2), (30, 3)]));
    let names_ab: Vec<String> = a1
        .into_results(&entries)
        .into_iter()
        .map(|r| r.name)
        .collect();

    let mut b1 = build(&[(20, 2), (30, 3)]);
    b1.merge(build(&[(10, 0), (40, 1)]));
    let names_ba: Vec<String> = b1
        .into_results(&entries)
        .into_iter()
        .map(|r| r.name)
        .collect();

    assert_eq!(names_ab, vec!["e1", "e3"]); // top2 of {10,40,20,30} = 40,30
    assert_eq!(names_ab, names_ba); // merge 順に依存しない
}

/// rayon の分割が起きる規模でも、プールのスレッド数と入力順に依らず結果が順序込みで一致する。
///
/// 回帰テスト: `search_with_options` の fold / reduce は葉ごとの `TopK` を併合する（#1280 で
/// reduce の identity を外した）。上の 2 本は `MIN_PAR_CANDIDATES` 未満の規模で、分割を通らない。
/// **fixture は tie を厚くしてある**——表示名を 97 種に絞るので、同じ `lower_name` が約 42 件ずつ並び、
/// top-k の境目は tie-break の最後のキー（フルパス）で決まる。併合が要素を落とす・重ねる誤りは、
/// その境目で結果の列を変える。
#[test]
fn search_top_k_is_independent_from_thread_count_and_input_order_when_split() {
    let n = 8 * MIN_PAR_CANDIDATES;
    let forward: Vec<AppEntry> = (0..n)
        .map(|i| {
            let name = format!("tool {:03}", i % 97);
            AppEntry {
                target_path: format!("C:\\t{i:05}\\{name}.lnk"),
                name,
                is_folder: false,
            }
        })
        .collect();
    let reversed: Vec<AppEntry> = forward.iter().rev().cloned().collect();
    let h = empty_history();
    let run = |entries: &[AppEntry], threads: usize, mode: SearchMode| -> Vec<(String, String)> {
        pool_of(threads)
            .install(|| SearchEngine::new(entries.to_vec()).search("tool", 200, &h, mode))
            .into_iter()
            .map(|r| (r.name, r.path))
            .collect()
    };
    for mode in [SearchMode::Fuzzy, SearchMode::Substring] {
        let expected = run(&forward, 1, mode);
        assert_eq!(
            expected.len(),
            200,
            "{mode:?}: 上限まで埋まる前提を固定する"
        );
        for (label, entries, threads) in [
            ("正順・4 スレッド", &forward, 4),
            ("逆順・1 スレッド", &reversed, 1),
            ("逆順・4 スレッド", &reversed, 4),
        ] {
            assert_eq!(
                run(entries, threads, mode),
                expected,
                "{mode:?}: {label} の結果が正順・1 スレッドと食い違う"
            );
        }
    }
}

// --- 順序同一性の検知器（`target_path` の表現を変える改修用） ---

/// 検知器の fixture。**`target_path` の保持形式を変えても結果順序が 1 バイトも動かない**ことを
/// 固定するためにある。狙って含めているもの:
///
/// - **完全 tie**: 同名のフォルダ/ファイルを複数置き、score / last_launched / lower_name が
///   揃うようにする。tie-break が `path` まで落ちてはじめて順序が決まる
/// - **バイト順とセグメント順のずれ**: 区切り `\`(0x5C) は `-`(0x2D) や `.`(0x2E) より大きいので
///   `C:\a` < `C:\a-x` < `C:\a.y` < `C:\a\bin` の順に並ぶ。**セグメント単位で比べる実装は
///   ここで必ず壊れる**（親子の接頭辞共有はこの誤りを誘発しやすい）
/// - **親が集合に無いエントリ**: 接頭辞共有では側テーブル行きになる経路を通す
/// - **拡張子つきファイル**: `name` は `file_stem`（拡張子なし）ゆえ末尾成分と一致しない
///
/// 並びは `sort_entries_canonical` と同じ `target_path` のバイト順に揃える（本番の索引は
/// 常にこの順で `SearchEngine` へ渡る）。
fn ordering_fixture() -> Vec<AppEntry> {
    let folders = [
        "C:\\a",
        "C:\\a-x",
        "C:\\a-x\\bin",
        "C:\\a.y",
        "C:\\a.y\\bin",
        "C:\\a\\bin",
        "C:\\b",
        "C:\\b\\bin",
        "C:\\b\\bin\\bin",
        "C:\\orphan\\deep",
    ];
    let files = [
        "C:\\a-x\\tool.lnk",
        "C:\\a\\tool.exe",
        "C:\\b\\tool.exe",
        "C:\\orphan\\deep\\tool.exe",
    ];
    let mut entries: Vec<AppEntry> = folders
        .iter()
        .map(|p| AppEntry {
            name: p.rsplit('\\').next().unwrap().to_string(),
            target_path: (*p).to_string(),
            is_folder: true,
        })
        .chain(files.iter().map(|p| {
            let tail = p.rsplit('\\').next().unwrap();
            AppEntry {
                name: tail.rsplit_once('.').unwrap().0.to_string(),
                target_path: (*p).to_string(),
                is_folder: false,
            }
        }))
        .collect();
    entries.sort_by(|a, b| a.target_path.cmp(&b.target_path));
    entries
}

/// クエリ 1 本の結果を `path` の列にする（この fixture では `name` と `is_folder` が `path` から
/// 一意に決まるため、`path` の列が `SearchResult` の同一性を代表する）。
fn ordering_paths(engine: &mut SearchEngine, query: &str, mode: SearchMode) -> Vec<String> {
    engine
        .search(query, 20, &empty_history(), mode)
        .into_iter()
        .map(|r| r.path)
        .collect()
}

/// **`target_path` の保持形式を変える改修の検算はこれが唯一の手段である。**
/// 順序の後退は挙動テストに現れない——件数も内容も同じで並びだけが変わるため、
/// 列そのものを固定しない限り誰も気づかない（余剰容量が挙動テストに現れないのと同じ形）。
///
/// 期待値は改修**前**のコードから採り、改修後も 1 バイトも動かないことを要求する。
#[test]
fn search_result_order_is_stable_across_target_path_representations() {
    let cases: &[(&str, SearchMode, &[&str])] = &[
        // 完全 tie: name が全て "bin" ゆえ tie-break は path まで落ちる。
        (
            "bin",
            SearchMode::Prefix,
            &[
                "C:\\a-x\\bin",
                "C:\\a.y\\bin",
                "C:\\a\\bin",
                "C:\\b\\bin",
                "C:\\b\\bin\\bin",
            ],
        ),
        // 完全 tie（ファイル・`name` は file_stem ゆえ末尾成分と一致しない）。
        (
            "tool",
            SearchMode::Prefix,
            &[
                "C:\\a-x\\tool.lnk",
                "C:\\a\\tool.exe",
                "C:\\b\\tool.exe",
                "C:\\orphan\\deep\\tool.exe",
            ],
        ),
        // パスクエリ: bitmask pre-filter で検出されず、正規化キーの部分一致で拾う経路。
        (
            "\\a\\",
            SearchMode::Fuzzy,
            &["C:\\a\\bin", "C:\\a\\tool.exe"],
        ),
        (
            "a-x\\",
            SearchMode::Fuzzy,
            &["C:\\a-x\\bin", "C:\\a-x\\tool.lnk"],
        ),
    ];

    let mut engine = SearchEngine::new(ordering_fixture());
    for (query, mode, golden) in cases {
        let got = ordering_paths(&mut engine, query, *mode);
        assert_eq!(got, *golden, "クエリ {query:?}（{mode:?}）で順序が動いた");
    }
}

// --- 履歴のビット列（#1664） ---

fn hist_entry(name: &str, path: &str, is_folder: bool) -> AppEntry {
    AppEntry {
        name: name.into(),
        target_path: path.into(),
        is_folder,
    }
}

/// 検索の結果を `(名前, パス)` の列で返す。
fn ranked(
    engine: &mut SearchEngine,
    query: &str,
    history: &crate::history::HistoryStore,
) -> Vec<(String, String)> {
    engine
        .search(query, 20, history, SearchMode::Substring)
        .into_iter()
        .map(|r| (r.name, r.path))
        .collect()
}

/// 同期の直後、ビット列は全件で素の答え（`HistoryLookup::may_hit_slow`）と一致する。履歴は
/// global・query・folder_expansion の 3 つの表にキーを持ち、`prune` を経ていない。64 件を
/// またぐ件数にして、語の境目と最後の語の端を通す。
#[test]
fn history_bits_match_slow_answer_after_sync() {
    let mut entries = Vec::new();
    for i in 0..150 {
        entries.push(hist_entry(
            &format!("e{i}"),
            &format!("C:\\d{}\\t{}.exe", i % 7, i % 11),
            false,
        ));
    }
    for i in 0..20 {
        entries.push(hist_entry(
            &format!("f{i}"),
            &format!("C:\\dirs\\folder{}", i % 5),
            true,
        ));
    }
    let mut history = crate::history::HistoryStore::empty();
    history.record_launch("C:\\d0\\T3.EXE", ""); // global
    history.record_launch("C:\\d1\\t5.exe", "t5"); // global + query
    history.record_folder_expansion("c:\\dirs\\FOLDER2"); // folder_expansion
    let mut engine = SearchEngine::new(entries);
    engine.sync_history_bits(&history);

    let lookup = crate::search::scoring::HistoryLookup::new(&history);
    let n = engine.entry_count();
    let mut hits = 0;
    for i in 0..n {
        let slow = lookup.may_hit_slow(&engine.entries, i);
        assert_eq!(engine.history_bit(i), slow, "{i}");
        hits += usize::from(slow);
    }
    assert!(
        0 < hits && hits < n,
        "前提: 立つ件と立たない件の両方がある（{hits}/{n}）"
    );
    // 覆った末尾を覚えている（覚えないと、次の同期が毎回全件を走査し直す。結果は変わらないので、
    // 挙動のテストでは捕まらない）。
    for t in lookup.tails() {
        assert!(
            engine.history_bits.covered.contains(*t),
            "覆った末尾を忘れた: {t}"
        );
    }
}

/// 同期の後に履歴へ新しい末尾が載ると、次の検索がその件に履歴の加点を与える（起動・フォルダの展開）。
/// 最初の検索で別の末尾を覆わせておき、「末尾が増えたときだけ走査する」経路を通す。
#[test]
fn history_bits_follow_new_launch_and_folder_expansion() {
    let mut engine = SearchEngine::new(vec![
        hist_entry("app", "C:\\a\\alpha.exe", false),
        hist_entry("app", "C:\\b\\beta.exe", false),
        hist_entry("proj", "C:\\x\\proj1", true),
        hist_entry("proj", "C:\\y\\proj2", true),
        hist_entry("other", "C:\\o\\other.exe", false),
    ]);
    let mut history = crate::history::HistoryStore::empty();
    history.record_launch("C:\\o\\other.exe", "");
    let base = ranked(&mut engine, "app", &history);
    assert_eq!(base[0].1, "C:\\a\\alpha.exe", "前提: 同点はパスの順");

    history.record_launch("C:\\b\\beta.exe", "");
    let after = ranked(&mut engine, "app", &history);
    assert_eq!(
        after[0].1, "C:\\b\\beta.exe",
        "新しい起動の加点が外れた: {after:?}"
    );

    let base = ranked(&mut engine, "proj", &history);
    assert_eq!(base[0].1, "C:\\x\\proj1", "前提: 同点はパスの順");
    history.record_folder_expansion("C:\\y\\proj2");
    let after = ranked(&mut engine, "proj", &history);
    assert_eq!(
        after[0].1, "C:\\y\\proj2",
        "新しい展開の加点が外れた: {after:?}"
    );
}

/// `prune` で履歴から消えた末尾は、ビットが立ったまま残っても結果を変えない（上位集合）。
/// 比べる相手は、消えた後の履歴だけを見た新しい索引である。
#[test]
fn history_bits_left_set_after_prune_do_not_change_results() {
    let entries = vec![
        hist_entry("app", "C:\\a\\alpha.exe", false),
        hist_entry("app", "C:\\b\\beta.exe", false),
        hist_entry("app", "C:\\c\\gamma.exe", false),
    ];
    let mut history = crate::history::HistoryStore::empty();
    history.record_launch("C:\\a\\alpha.exe", "");
    history.record_launch("C:\\a\\alpha.exe", "");
    history.record_launch("C:\\c\\gamma.exe", "");
    let mut engine = SearchEngine::new(entries.clone());
    let before = ranked(&mut engine, "app", &history);
    assert_eq!(
        before[1].1, "C:\\c\\gamma.exe",
        "前提: gamma は加点で beta より前"
    );

    // 起動回数の上位 1 件だけを残す（gamma が消える）。書き込みはしない（準備だけ）。
    let _ = history.prepare_flush_in(1, &std::env::temp_dir());
    assert_eq!(
        history.global_count("C:\\c\\gamma.exe"),
        0,
        "前提: prune で消えた"
    );

    let got = ranked(&mut engine, "app", &history);
    let fresh = ranked(&mut SearchEngine::new(entries), "app", &history);
    assert_eq!(got, fresh);
    assert_eq!(got[1].1, "C:\\b\\beta.exe", "消えた加点が残った: {got:?}");
}

/// PATH エントリを足した後の検索で、足した件が履歴の加点を受ける。末尾は足す前の同期で
/// 覆わせておく（覆った末尾を新しい件へ当て直さないと、加点が外れる）。
#[test]
fn history_bits_cover_entries_added_by_path_merge() {
    let mut engine = SearchEngine::new(vec![
        hist_entry("tool", "C:\\a\\tool.exe", false),
        hist_entry("other", "C:\\o\\other.exe", false),
    ]);
    let mut history = crate::history::HistoryStore::empty();
    history.record_launch("C:\\p\\tool.exe", "");
    // 末尾を覆わせるのは検索ではなく同期で行う。同じクエリを検索すると、PATH の件を足した後の
    // 検索が前回の候補を使い回し、足した件がそもそも候補に入らない（製品では PATH の件を足すのは
    // 最初の検索より前に限る・`SearchEngine::from_material`）。
    engine.sync_history_bits(&history);

    engine.extend_with_path_entries(&[hist_entry("tool", "C:\\p\\tool.exe", false)], false);
    let got = ranked(&mut engine, "tool", &history);
    assert_eq!(
        got[0].1, "C:\\p\\tool.exe",
        "PATH の件の加点が外れた: {got:?}"
    );
}
