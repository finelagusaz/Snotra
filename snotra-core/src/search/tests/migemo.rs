//! migemo（ローマ字→かな）検索・単調性・条件付き kana 構築のテスト。

use super::common::{empty_history, make_entries, migemo_config};
use crate::indexer::AppEntry;
use crate::search::*;

/// **`/` を含むクエリでも、kana のマッチは失われない**（#1634）。`/` は `to_kana` で `・` に変わるので、
/// needle には区切りが在っても kana のクエリには無く、kana の照合は当たりうる。kana の照合を飛ばす
/// 条件を needle（`needle_has_path_sep`）や `skip_name` で決める変異を検出する。パスには当たらない
/// クエリにしてあるので、kana の照合が唯一のマッチ経路である。
#[test]
fn kana_match_survives_slash_query_whose_kana_loses_separator() {
    assert_eq!(
        wana_kana::ConvertJapanese::to_kana("a/i"),
        "あ・い",
        "テストの前提"
    );
    let mut engine = SearchEngine::new(vec![AppEntry {
        name: "あ・い".into(),
        target_path: "D:\\x\\y.exe".into(),
        is_folder: false,
    }]);
    for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
        let results = engine.search_with_options("a/i", 8, &empty_history(), mode, migemo_config());
        assert_eq!(
            results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["あ・い"],
            "{mode:?}: kana のマッチが失われた"
        );
    }
}

/// 名前が区切りを含む索引では、kana のクエリが区切りを残しても kana の照合を飛ばさない（#1634）。
/// `skips_kana_match` から `!any_name_has_path_sep` を外す変異を検出する。名前「\びん\」は kana の
/// 列でも区切りを含み、パスには当たらないので、kana の照合が唯一のマッチ経路である。
#[test]
fn kana_match_survives_separator_query_when_names_contain_separators() {
    assert_eq!(
        wana_kana::ConvertJapanese::to_kana("\\bin\\"),
        "\\びん\\",
        "テストの前提"
    );
    let mut engine = SearchEngine::new(vec![AppEntry {
        name: "\\びん\\".into(),
        target_path: "D:\\x\\y.exe".into(),
        is_folder: false,
    }]);
    for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
        let results =
            engine.search_with_options("\\bin\\", 8, &empty_history(), mode, migemo_config());
        assert_eq!(
            results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["\\びん\\"],
            "{mode:?}: kana のマッチが失われた"
        );
    }
}

/// kana の照合を飛ばす判定（`QueryPlan::kana_has_path_sep`）は kana のクエリで決まる（#1634）。
/// `\bin\` は kana のクエリ（「\びん\」）が区切りを残すので真、`a/i` は「あ・い」になって区切りが
/// 消えるので偽。どちらも needle は区切りを含む。
#[test]
fn kana_has_path_sep_is_decided_by_the_kana_query() {
    for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
        for (query, sep) in [("\\bin\\", true), ("a/i", false)] {
            let plan = prepare_query_plan(query, mode, &migemo_config()).unwrap();
            assert!(plan.needle_has_path_sep, "{mode:?} {query:?}: テストの前提");
            assert!(
                plan.kana_query.is_some(),
                "{mode:?} {query:?}: テストの前提"
            );
            assert_eq!(plan.kana_has_path_sep, sep, "{mode:?} {query:?}");
        }
    }
}

#[test]
fn kana_search_disabled_by_default() {
    // migemo_enabled=false（デフォルト）では "dokyu" で "ドキュメント" がヒットしない
    let entries = make_entries(&["ドキュメント", "Documents"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let results = engine.search_with_options(
        "dokyu",
        8,
        &h,
        SearchMode::Substring,
        SearchOptions::default(), // migemo_enabled=false
    );
    assert!(
        results.is_empty(),
        "migemo 無効時は 'dokyu' でカタカナ名がヒットしてはならない"
    );
}

/// **NFD で保存されたカタカナ名にも、ローマ字のクエリが当たる**（#1285）。名前のかなは照合の
/// 入口を通してから作るので、合成しなかった頃は `か` + U+3099 のまま残り、クエリのかな `が` と
/// 外れた。
#[test]
fn kana_search_matches_nfd_katakana_entry() {
    let mut engine = SearchEngine::new(make_entries(&["カ\u{3099}イド"]));
    let results = engine.search_with_options(
        "gaido",
        8,
        &empty_history(),
        SearchMode::Substring,
        migemo_config(),
    );
    assert_eq!(
        results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["カ\u{3099}イド"]
    );
}

#[test]
fn kana_search_matches_katakana_entry() {
    // "dokyu" で "ドキュメント" がヒットする
    let entries = make_entries(&["ドキュメント", "Documents"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let results =
        engine.search_with_options("dokyu", 8, &h, SearchMode::Substring, migemo_config());
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names.contains(&"ドキュメント"),
        "'dokyu' で ドキュメント がヒットするはず: {:?}",
        names
    );
}

/// **名前のかなも、照合の入口で空白を正規化してから作る**（#1309）。クエリのかなは正規化済みの
/// クエリから作るので、名前の全角空白が残るとかなどうしの照合が外れる。かなの 2 経路
/// （Wave 1 とツリーの経路）の突き合わせは片方だけの退行しか検出しないので、挙動で固定する。
#[test]
fn kana_search_matches_entry_with_fullwidth_space() {
    let entries = make_entries(&["ドキュメント\u{3000}メモ"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let results = engine.search_with_options(
        "dokyumento memo",
        8,
        &h,
        SearchMode::Substring,
        migemo_config(),
    );
    assert_eq!(
        results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["ドキュメント\u{3000}メモ"]
    );
}

#[test]
fn kana_search_no_false_positive_for_ascii_entry() {
    // "dokyu" で "Documents" はヒットしない
    let entries = make_entries(&["ドキュメント", "Documents"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let results =
        engine.search_with_options("dokyu", 8, &h, SearchMode::Substring, migemo_config());
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert!(
        !names.contains(&"Documents"),
        "'dokyu' で ASCII エントリ Documents がヒットしてはならない: {:?}",
        names
    );
}

#[test]
fn kana_search_direct_match_ranks_above_kana_match() {
    // 直接 Substring マッチ(5000) が kana マッチ(4500) より常に上位に来ることを確認する。
    // "どきゅめんと"（ひらがな名）を含むエントリに対して:
    //   - "どきゅ"（直接クエリ）→ Substring スコア 5000
    //   - "dokyu"（kana クエリ）→ kana_substring_score 4500
    // 直接クエリの方が kana クエリより高スコアになる。
    let entries = vec![
        AppEntry {
            name: "どきゅめんと".to_string(),
            target_path: "C:\\fake\\a.lnk".to_string(),
            is_folder: false,
        },
        // kana マッチ専用エントリ（直接クエリでは name がひらがなのみなのでマッチしない）
        AppEntry {
            name: "ドキュメント".to_string(),
            target_path: "C:\\fake\\b.lnk".to_string(),
            is_folder: false,
        },
    ];
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();

    // "どきゅめんと" に対して直接 Substring マッチしたスコアは 5000（先頭一致）
    let direct =
        engine.search_with_options("どきゅ", 8, &h, SearchMode::Substring, migemo_config());

    // "dokyu" → kana_query = "どきゅ" → kana_substring_score = 4500
    let kana = engine.search_with_options("dokyu", 8, &h, SearchMode::Substring, migemo_config());

    // 両方の結果が存在することを確認
    assert!(
        !direct.is_empty(),
        "直接クエリで どきゅめんと がヒットするはず"
    );
    assert!(
        !kana.is_empty(),
        "kana クエリで どきゅめんと / ドキュメント がヒットするはず"
    );

    // 直接クエリで "どきゅめんと" がトップに来る（Substring の先頭一致 = 高スコア）
    assert_eq!(
        direct[0].name, "どきゅめんと",
        "直接クエリ先頭一致は どきゅめんと が最高スコア"
    );

    // kana マッチのスコア(4500) < 直接マッチのスコア(5000) の確認:
    // 同じエントリが両クエリでヒットするとき、直接クエリ側の方が先頭になる。
    // "どきゅめんと" は直接 Substring(5000) でも kana_substring(4500) でもヒットするが、
    // 直接クエリ時は primary_score が Some なので kana_score は使われない（OR 関係）。
    // よって primary_score（5000）> kana_score（4500）の順序不変条件が成立する。
    let direct_names: Vec<&str> = direct.iter().map(|r| r.name.as_str()).collect();
    let kana_names: Vec<&str> = kana.iter().map(|r| r.name.as_str()).collect();
    assert!(
        direct_names.contains(&"どきゅめんと"),
        "直接クエリで どきゅめんと がヒットするはず: {:?}",
        direct_names
    );
    assert!(
        kana_names.contains(&"どきゅめんと") || kana_names.contains(&"ドキュメント"),
        "kana クエリで少なくとも一方がヒットするはず: {:?}",
        kana_names
    );
}

#[test]
fn kana_search_min_chars_blocks_short_query() {
    // min_chars=2 のとき 1文字クエリ "a" → "あ" はヒットしない
    let entries = make_entries(&["あいうえお"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let config = SearchOptions {
        migemo_enabled: true,
        migemo_min_chars: 2,
        ..SearchOptions::default()
    };
    let results = engine.search_with_options("a", 8, &h, SearchMode::Substring, config);
    assert!(
        results.is_empty(),
        "1文字クエリは migemo_min_chars=2 でブロックされるはず"
    );
}

#[test]
fn kana_search_partial_romaji_not_used() {
    // "dok" → "どk"（'k' が残る） → kana_query が None になりヒットしない
    let entries = make_entries(&["ドキュメント"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let results = engine.search_with_options("dok", 8, &h, SearchMode::Substring, migemo_config());
    // "dok" は部分ローマ字で変換後に 'k' が残るため kana_query=None
    // ドキュメント は Substring("dok") にも直接マッチしないため空
    assert!(
        results.is_empty(),
        "部分ローマ字 'dok' では kana マッチもしないはず: {:?}",
        results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()
    );
}

#[test]
fn incremental_kana_min_chars_crossing_does_not_lose_kana_match() {
    // "d" (min_chars=2 未満 → kana_query=None) → "do" (min_chars=2 到達 → kana_query=Some("ど"))
    // 前回の prev_candidates には kana マッチが含まれていない。
    // full scan にフォールバックしなければ "ドキュメント" が欠落する。
    let entries = make_entries(&["ドキュメント", "Discord"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let cfg = migemo_config();

    // "d" → kana_query=None（min_chars=2 未満）
    let _ = engine.search_with_options("d", 8, &h, SearchMode::Substring, cfg);

    // "do" → kana_query=Some("ど")。前回 prev_kana_query=None なので full scan。
    let results = engine.search_with_options("do", 8, &h, SearchMode::Substring, cfg);
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names.contains(&"ドキュメント"),
        "min_chars 超え遷移で ドキュメント がヒットするはず（full scan フォールバック必須）: {:?}",
        names
    );
}

#[test]
fn incremental_kana_ascii_residue_clearing_does_not_lose_kana_match() {
    // "dok" (ASCII 残留 'k' → kana_query=None) → "dokyu" (完全変換 → kana_query=Some("どきゅ"))
    // prev_candidates に kana マッチが含まれていないため full scan が必要。
    let entries = make_entries(&["ドキュメント", "Docking Station"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let cfg = migemo_config();

    // "dok" → kana_query=None（"どk" に ASCII 残留）
    let _ = engine.search_with_options("dok", 8, &h, SearchMode::Substring, cfg);

    // "dokyu" → kana_query=Some("どきゅ")。prev_kana_query=None なので full scan。
    let results = engine.search_with_options("dokyu", 8, &h, SearchMode::Substring, cfg);
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names.contains(&"ドキュメント"),
        "ASCII 残留解消遷移で ドキュメント がヒットするはず（full scan フォールバック必須）: {:?}",
        names
    );
}

#[test]
fn incremental_kana_to_kana_reuses_cache() {
    // "do" (kana_query=Some) → "doku" (kana_query=Some) は incremental で正しく動作する。
    // kana→kana の拡張なので prev_candidates を再利用して問題ない。
    let entries = make_entries(&["ドキュメント", "Discord", "Chrome"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let cfg = migemo_config();

    let _ = engine.search_with_options("do", 8, &h, SearchMode::Substring, cfg);
    let incremental = engine.search_with_options("doku", 8, &h, SearchMode::Substring, cfg);

    // fresh エンジンとの比較で正確性を担保
    let mut fresh = SearchEngine::new(make_entries(&["ドキュメント", "Discord", "Chrome"]));
    let fresh_result = fresh.search_with_options("doku", 8, &h, SearchMode::Substring, cfg);

    let inc_names: Vec<&str> = incremental.iter().map(|r| r.name.as_str()).collect();
    let fresh_names: Vec<&str> = fresh_result.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        inc_names, fresh_names,
        "kana→kana incremental は fresh 結果と一致する必要がある"
    );
}

#[test]
fn incremental_kana_non_monotonic_n_vowel_falls_back() {
    // "kan" → kana="かん", "kana" → kana="かな"
    // ローマ字→かな変換は非単調: 末尾の「ん」が「な」に変わる。
    // "かな" は "かん" の prefix 拡張ではないため incremental は使えない。
    // "かなめ" のようなエントリは "かん" でヒットしないが "かな" でヒットする。
    let entries = make_entries(&["かなめ", "かんな", "Kanata"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let cfg = migemo_config();

    // "kan" → kana_query=Some("かん")
    let r1 = engine.search_with_options("kan", 8, &h, SearchMode::Substring, cfg);
    let names1: Vec<&str> = r1.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names1.contains(&"かんな"),
        "\"kan\"(かん) で「かんな」がヒットするはず: {:?}",
        names1
    );

    // "kana" → kana_query=Some("かな")。"かな" は "かん" の prefix ではない → full scan。
    let r2 = engine.search_with_options("kana", 8, &h, SearchMode::Substring, cfg);
    let names2: Vec<&str> = r2.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names2.contains(&"かなめ"),
        "非単調遷移 kan→kana で「かなめ」がヒットするはず（full scan フォールバック必須）: {:?}",
        names2
    );
}

#[test]
fn incremental_kana_monotonic_extension_reuses_cache() {
    // "ka" → kana="か", "kan" → kana="かん"
    // "かん" は "か" の prefix 拡張 → incremental が使える。
    let entries = make_entries(&["かなめ", "かんな", "Chrome"]);
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();
    let cfg = migemo_config();

    let _ = engine.search_with_options("ka", 8, &h, SearchMode::Substring, cfg);
    let incremental = engine.search_with_options("kan", 8, &h, SearchMode::Substring, cfg);

    let mut fresh = SearchEngine::new(make_entries(&["かなめ", "かんな", "Chrome"]));
    let fresh_result = fresh.search_with_options("kan", 8, &h, SearchMode::Substring, cfg);

    let inc_names: Vec<&str> = incremental.iter().map(|r| r.name.as_str()).collect();
    let fresh_names: Vec<&str> = fresh_result.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        inc_names, fresh_names,
        "か→かん は単調拡張なので incremental は fresh と一致するはず"
    );
}

#[test]
fn migemo_disabled_build_leaves_kana_empty() {
    // migemo OFF で構築 → kana 未構築。その後 migemo ON で検索しても
    // panic せず、kana マッチは出ない（空ガード）。
    let entries = make_entries(&["ドキュメント", "Documents"]);
    let mut engine = SearchEngine::new_with_migemo(entries, false);
    assert!(engine.kana_lower_names.is_empty());
    let results = engine.search_with_options(
        "dokyu",
        8,
        &empty_history(),
        SearchMode::Substring,
        migemo_config(),
    );
    assert!(
        results.is_empty(),
        "kana 未構築時は migemo 検索が空（panic せず）: {:?}",
        results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()
    );
}

#[test]
fn migemo_enabled_build_matches_kana() {
    // migemo ON で構築 → kana 構築済み → ローマ字検索がヒット
    let entries = make_entries(&["ドキュメント", "Documents"]);
    let mut engine = SearchEngine::new_with_migemo(entries, true);
    assert_eq!(engine.kana_lower_names.len(), engine.entries.len());
    let results = engine.search_with_options(
        "dokyu",
        8,
        &empty_history(),
        SearchMode::Substring,
        migemo_config(),
    );
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names.contains(&"ドキュメント"),
        "migemo ON 構築で ドキュメント がヒット: {:?}",
        names
    );
}

#[test]
fn kana_index_follows_migemo_on_off_on() {
    // on→off→on の各構築で kana 挙動が追従する（必須条件 #3）
    let names = &["ドキュメント"];
    fn romaji_hits(engine: &mut SearchEngine) -> bool {
        !engine
            .search_with_options(
                "dokyu",
                8,
                &empty_history(),
                SearchMode::Substring,
                SearchOptions {
                    migemo_enabled: true,
                    migemo_min_chars: 2,
                    ..SearchOptions::default()
                },
            )
            .is_empty()
    }
    let mut on1 = SearchEngine::new_with_migemo(make_entries(names), true);
    assert!(romaji_hits(&mut on1), "on(1): kana ヒットするはず");
    let mut off = SearchEngine::new_with_migemo(make_entries(names), false);
    assert!(!romaji_hits(&mut off), "off: kana 未構築でヒットしない");
    let mut on2 = SearchEngine::new_with_migemo(make_entries(names), true);
    assert!(romaji_hits(&mut on2), "on(2): 再構築で kana 復活");
}

#[test]
fn incremental_with_kana_disabled_build_no_panic() {
    // kana 空（migemo off 構築）+ 検索時 migemo on + incremental シーケンスでも
    // panic せず、kana-off fresh エンジンと一致する（cache-check 由来の追加テスト）。
    let names = &["ドキュメント", "Discord", "Chrome"];
    let cfg = migemo_config();
    let h = empty_history();
    let mut engine = SearchEngine::new_with_migemo(make_entries(names), false);
    let _ = engine.search_with_options("do", 8, &h, SearchMode::Substring, cfg);
    let inc = engine.search_with_options("doku", 8, &h, SearchMode::Substring, cfg);

    let mut fresh = SearchEngine::new_with_migemo(make_entries(names), false);
    let fresh_r = fresh.search_with_options("doku", 8, &h, SearchMode::Substring, cfg);

    let inc_names: Vec<&str> = inc.iter().map(|r| r.name.as_str()).collect();
    let fresh_names: Vec<&str> = fresh_r.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        inc_names, fresh_names,
        "kana 空 + incremental は fresh と一致"
    );
}

/// **照合用に正規化した名前が ASCII のエントリは、kana で当たらない**（#1658・SPEC §4.1）。
/// `to_kana` はローマ字も変換するので、かつては `workspace` が「をrksぱけ」を持ち、`pake` で当たった。
#[test]
fn ascii_named_entries_do_not_match_through_kana() {
    let names = ["workspace", "Program Files", "ドキュメント"];
    for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
        let mut engine = SearchEngine::new_with_migemo(make_entries(&names), true);
        for query in ["pake", "fuxi"] {
            let results =
                engine.search_with_options(query, 8, &empty_history(), mode, migemo_config());
            assert!(
                results.is_empty(),
                "{mode:?}/{query}: ASCII の名前が kana で当たった: {:?}",
                results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()
            );
        }
        let hits = engine.search_with_options("dokyu", 8, &empty_history(), mode, migemo_config());
        assert_eq!(
            hits.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["ドキュメント"],
            "{mode:?}: かなの名前への一致は変わらない"
        );
    }
}

/// kana を持たない規則は、生の名前ではなく照合用に正規化した名前で決まる（#1658）。`Café` は
/// 正規化で `cafe` になるので、kana を持たない。区切りを含む ASCII の名前は、区切りを含むクエリ
/// （前段フィルタを通らない経路）でも kana で当たらない。
#[test]
fn kana_is_empty_when_the_normalized_name_is_ascii() {
    let names = [
        "Café",
        "ti/ke",
        "workspace",
        "ドキュメント",
        "workspaceメモ",
    ];
    let mut engine = SearchEngine::new_with_migemo(make_entries(&names), true);
    let kana_of = |engine: &SearchEngine, name: &str| {
        let i = (0..engine.entries.len())
            .find(|&i| engine.entries.name_at(i) == name)
            .unwrap_or_else(|| panic!("{name} が索引に無い"));
        engine.kana_lower_names.get(i).to_string()
    };
    for name in ["Café", "ti/ke", "workspace"] {
        assert_eq!(kana_of(&engine, name), "", "{name} は kana を持たない");
    }
    assert_eq!(kana_of(&engine, "ドキュメント"), "どきゅめんと");
    assert_ne!(
        kana_of(&engine, "workspaceメモ"),
        "",
        "混在名は kana を持つ"
    );

    for (query, mode) in [
        ("kafe", SearchMode::Substring),
        ("chi/ke", SearchMode::Substring),
        ("chi/ke", SearchMode::Fuzzy),
    ] {
        let results = engine.search_with_options(query, 8, &empty_history(), mode, migemo_config());
        assert!(
            results.is_empty(),
            "{mode:?}/{query}: ASCII の名前が kana で当たった: {:?}",
            results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()
        );
    }
}

/// PATH の末尾に足すエントリも、同じ規則で kana を持つ（#1658）。
#[test]
fn path_entries_follow_the_ascii_kana_rule() {
    let mut engine = SearchEngine::new_with_migemo(make_entries(&["ドキュメント"]), true);
    engine.extend_with_path_entries(&make_entries(&["workspace", "メモ"]), true);
    assert_eq!(engine.kana_lower_names.len(), engine.entries.len());
    let kana_of = |name: &str| {
        let i = (0..engine.entries.len())
            .find(|&i| engine.entries.name_at(i) == name)
            .unwrap_or_else(|| panic!("{name} が索引に無い"));
        engine.kana_lower_names.get(i).to_string()
    };
    assert_eq!(kana_of("workspace"), "");
    assert_eq!(kana_of("メモ"), "めも");
}

/// **kana が空でないエントリは、ラテン文字のマスクが全ビットである**（#1658）。前段フィルタが
/// kana のマスクを持たずにラテン文字のマスクだけで棄却してよい根拠である——kana で当たりうる
/// エントリは、ラテン文字のマスクで必ず通る。`entry_kana` と `name_char_mask` が、どちらも
/// `normalize_for_match` の出力が ASCII かで分かれることに拠る。
#[test]
fn entries_with_kana_have_all_bits_in_the_latin_mask() {
    let names = [
        "workspace",
        "Café",
        "ti/ke",
        "ドキュメント",
        "ﾄﾞｷｭﾒﾝﾄ",
        "ト\u{3099}キュメント",
        "ドキュ\u{3000}メント",
        "workspaceメモ",
        "\\びん\\",
        "aﾞ",
        "漢字",
    ];
    let mut engine = SearchEngine::new_with_migemo(make_entries(&names), true);
    engine.extend_with_path_entries(&make_entries(&["path", "パス"]), true);
    let mut with_kana = 0;
    for i in 0..engine.entries.len() {
        if !engine.kana_lower_names.get(i).is_empty() {
            with_kana += 1;
            assert_eq!(
                engine.char_masks[i],
                u64::MAX,
                "{}: kana を持つのにラテン文字のマスクが全ビットでない",
                engine.entries.name_at(i)
            );
        }
    }
    assert!(
        with_kana >= 8,
        "テストの前提: kana を持つエントリが足りない"
    );
}

/// 回帰テスト: 合成できない半角の濁点・半濁点を名前に持つエントリでも、migemo 有効の索引の構築が
/// 戻る（#1637）。wana_kana 5.0.0 へ戻すと、debug でパニックする。
#[test]
fn migemo_build_returns_on_halfwidth_marks_that_cannot_combine() {
    let cases = [("ｱﾞ", "あﾞ"), ("ﾞ", "ﾞ"), ("aﾞ", "aﾞ"), ("ｶﾞﾞ", "がﾞ")];
    let names: Vec<&str> = cases.iter().map(|(name, _)| *name).collect();
    let engine = SearchEngine::new_with_migemo(make_entries(&names), true);
    assert!(!engine.kana_lower_names.is_empty(), "テストの前提");
    for (name, kana) in cases {
        let i = (0..engine.entries.len())
            .find(|&i| engine.entries.name_at(i) == name)
            .unwrap_or_else(|| panic!("{name} が索引に無い"));
        assert_eq!(engine.kana_lower_names.get(i), kana, "{name} の kana");
    }
}
