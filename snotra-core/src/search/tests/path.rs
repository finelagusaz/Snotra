//! パスマッチング（区切り正規化・履歴キー統一・incremental 無効化）のテスト。

use super::common::{
    empty_history, migemo_config, pool_of, read_real_config_read_only, real_index_entries,
};
use crate::history::HistoryStore;
use crate::indexer::AppEntry;
use crate::query::is_path_sep;
use crate::search::*;

fn make_entry(name: &str, path: &str) -> AppEntry {
    AppEntry {
        name: name.to_string(),
        target_path: path.to_string(),
        is_folder: false,
    }
}

#[test]
fn path_match_substring_finds_entry_by_path_segment() {
    let entries = vec![make_entry("app", "C:\\tool\\editor\\app.exe")];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("tool\\editor", 8, &empty_history(), SearchMode::Substring);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "app");
}

#[test]
fn path_match_score_below_name_match() {
    // "editor" → name="editor" に Substring マッチ (score 5000系)
    //         → name="app" はマッチしない（path にも "editor" を含むがクエリにパス区切りなし）
    // パス区切りなしのクエリではパスマッチは試行されない
    let entries = vec![
        make_entry("editor", "C:\\tool\\editor\\editor.exe"),
        make_entry("app", "C:\\tool\\editor\\app.exe"),
    ];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("editor", 8, &empty_history(), SearchMode::Substring);
    // "editor" は name マッチ、"app" は name にもパスにも（パス区切りなしで試行されない）マッチしない
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "editor");

    // パス区切りありのクエリで比較: "tool\\editor" は両方のパスにマッチするが、
    // "editor" は name にも Substring マッチ → name_score(5000系) > path_score(3000系)
    let entries2 = vec![
        make_entry("editor", "C:\\tool\\editor\\editor.exe"),
        make_entry("app", "C:\\tool\\editor\\app.exe"),
    ];
    let mut engine2 = SearchEngine::new(entries2);
    let results2 = engine2.search("tool\\editor", 8, &empty_history(), SearchMode::Substring);
    assert_eq!(results2.len(), 2);
    // "editor" の lower_name は "editor"。クエリ "tool\editor" に対して
    // Substring マッチ: "editor".find("tool\editor") → None（クエリが長い）
    // 両方ともパスマッチのみ → path_score で順序が決まる
    // path_score は byte_position で比較 — 同じパスプレフィックスなのでスコア同等
    // タイブレーク: lower_name 昇順 → "app" < "editor"
    assert_eq!(results2[0].name, "app");
    assert_eq!(results2[1].name, "editor");
}

#[test]
fn path_match_slash_normalized() {
    let entries = vec![make_entry("app", "C:\\tool\\editor\\app.exe")];
    let mut engine = SearchEngine::new(entries);
    // `/` で入力しても `\` に正規化されてマッチする
    let results = engine.search("tool/editor", 8, &empty_history(), SearchMode::Substring);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "app");
}

#[test]
fn path_match_receives_history_boost() {
    let entries = vec![
        make_entry("app1", "C:\\tool\\editor\\app1.exe"),
        make_entry("app2", "C:\\tool\\editor\\app2.exe"),
    ];
    let mut history = HistoryStore::empty();
    for _ in 0..5 {
        history.record_launch("C:\\tool\\editor\\app1.exe", "");
    }
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("tool\\editor", 8, &history, SearchMode::Substring);
    assert_eq!(results.len(), 2);
    // app1 は history boost で上位
    assert_eq!(results[0].name, "app1");
    assert_eq!(results[1].name, "app2");
}

#[test]
fn path_match_incremental_cache_monotonic() {
    let entries = vec![
        make_entry("app", "C:\\tool\\editor\\app.exe"),
        make_entry("other", "C:\\other\\other.exe"),
    ];
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();

    // 1回目: "tool\\" でパスマッチ
    let r1 = engine.search("tool\\", 8, &h, SearchMode::Substring);
    assert_eq!(r1.len(), 1);
    assert_eq!(r1[0].name, "app");

    // 2回目: "tool\\ed" に拡張 → 前回もパスクエリで path_query を伸ばしたので、前回の候補を
    // 使い回す（IncrementalCache::can_reuse の path_monotonic・#1669）。fresh scan と一致することを検証。
    let r2 = engine.search("tool\\ed", 8, &h, SearchMode::Substring);
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].name, "app");

    // 比較: fresh engine と同じ結果になること
    let mut fresh = SearchEngine::new(vec![
        make_entry("app", "C:\\tool\\editor\\app.exe"),
        make_entry("other", "C:\\other\\other.exe"),
    ]);
    let fresh_result = fresh.search("tool\\ed", 8, &h, SearchMode::Substring);
    assert_eq!(r2.len(), fresh_result.len());
    assert_eq!(r2[0].name, fresh_result[0].name);
}

#[test]
fn path_match_no_match_returns_empty() {
    let entries = vec![make_entry("app", "C:\\tool\\editor\\app.exe")];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("xyz\\abc", 8, &empty_history(), SearchMode::Substring);
    assert!(results.is_empty());
}

#[test]
fn path_match_fuzzy_mode_skips_bitmask_prefilter() {
    // name="zzz" はクエリ "tool\\editor" の文字 (t,o,l,e,d,i,r) を含まない
    // → 通常ならビットマスクで除外されるが、has_path_sep でスキップされパスマッチする
    let entries = vec![make_entry("zzz", "C:\\tool\\editor\\zzz.exe")];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("tool\\editor", 8, &empty_history(), SearchMode::Fuzzy);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "zzz");
}

#[test]
fn path_match_yen_sign_normalized() {
    // ¥（U+00A5）は日本語 Windows でバックスラッシュとして使われる
    let entries = vec![make_entry("app", "C:\\tool\\editor\\app.exe")];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search(
        "tool\u{00a5}editor",
        8,
        &empty_history(),
        SearchMode::Substring,
    );
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "app");
}

#[test]
fn path_match_consecutive_spaces_preserved() {
    // パス成分に連続スペースを含む場合、normalize_for_match() で潰されない
    let entries = vec![make_entry("app", "C:\\My  Tools\\app.exe")];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("My  Tools\\", 8, &empty_history(), SearchMode::Substring);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "app");
}

#[test]
fn path_match_accent_change_does_not_reuse_candidates() {
    // 前回の候補を使い回した場合の false negative を検証する。
    // entry path に "café" を含み、"cafe\\" (no accent) → "café\\" (with accent)
    // の遷移で norm_query は両方 "cafe\\" だが、path_query は接頭辞の関係にない。
    // can_reuse は path_query の接頭辞を見るので（#1669）、full scan で正しくマッチする。
    let entries = vec![
        make_entry("app", "C:\\café\\app.exe"),
        make_entry("other", "C:\\other\\other.exe"),
    ];
    let mut engine = SearchEngine::new(entries);
    let h = empty_history();

    // 1回目: "cafe\\" — normalized_key は "c:\café\app.exe" (accent preserved)
    // path_query "cafe\\" は "café" にマッチしない
    let r1 = engine.search("cafe\\", 8, &h, SearchMode::Substring);
    assert!(r1.is_empty());

    // 2回目: "café\\" — path_query "café\\" は "café" にマッチすべき
    // incremental が有効だと前回の空結果を再利用して false negative になる
    let r2 = engine.search("café\\", 8, &h, SearchMode::Substring);
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].name, "app");
}

#[test]
fn path_match_history_key_unified_across_separators() {
    // tool/editor と tool\editor で履歴バケットが統一される
    let entries = vec![
        make_entry("app1", "C:\\tool\\editor\\app1.exe"),
        make_entry("app2", "C:\\tool\\editor\\app2.exe"),
    ];
    let mut history = HistoryStore::empty();
    // tool/editor（スラッシュ）で起動記録
    history.record_launch("C:\\tool\\editor\\app1.exe", "tool/editor");

    let mut engine = SearchEngine::new(entries);
    // tool\editor（バックスラッシュ）で検索 → 履歴が効くべき
    let results = engine.search("tool\\editor", 8, &history, SearchMode::Substring);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].name, "app1"); // history boost で上位
}

// --- PathCursor（祖先のチェーンの持ち回り）の正しさ ---

/// チェーンの当たり外れを両方通す fixture。**兄弟の連続**（当たり）と**部分木の割り込み**
/// （外れ）を意図的に混ぜる。区切り `\`(0x5C) は `-`(0x2D) や `.`(0x2E) より大きいので、
/// `C:\a` の直後に `C:\a-x` が割り込んで `C:\a` がチェーンから押し出される並びになる。
fn cursor_fixture() -> Vec<AppEntry> {
    let folders = [
        "C:\\a",
        "C:\\a-x",
        "C:\\a-x\\deep",
        "C:\\a-x\\deep\\deeper",
        "C:\\a.y",
        "C:\\a\\bin",
        "C:\\a\\bin\\sub",
        "C:\\a\\lib",
        "C:\\b",
        "C:\\b\\bin",
        // 親が集合に無い（側テーブル行き＝自分がフルパスを持つ）。
        "D:\\orphan\\deep\\dir",
    ];
    let files = [
        "C:\\a-x\\deep\\deeper\\tool.exe",
        "C:\\a\\bin\\tool.exe",
        "C:\\a\\lib\\tool.dll",
        "C:\\b\\bin\\tool.exe",
    ];
    let paths: Vec<(&str, bool)> = folders
        .iter()
        .map(|&p| (p, true))
        .chain(files.iter().map(|&p| (p, false)))
        .collect();
    entries_from_paths(&paths)
}

/// **カーソルは最適化であって意味の変更ではない。** チェーンの状態に依らない素直な組み立て
/// （`PathStore::normalized_into`）と 1 バイトも違わないことを、走査順を変えて固定する。
///
/// 3 通りを通すのが要点である——順方向はチェーンが当たり続ける経路、逆順と乱順は毎回外れて
/// 全書き直しへ落ちる経路。**片方だけ通しても、巻き戻しの誤りか全書き直しの誤りかの
/// どちらかが隠れる。** 現物（`normalize_entry_key`）との一致も同時に確かめる。
#[test]
fn path_store_cursor_matches_full_rebuild() {
    use crate::indexer::normalize_entry_key;
    use crate::search::path_store::{PathCursor, PathStore};

    let entries = cursor_fixture();
    let expected: Vec<String> = entries
        .iter()
        .map(|e| normalize_entry_key(&e.target_path))
        .collect();
    let n = entries.len();
    let store = PathStore::build(entries);

    // 乱順は固定の擬似乱数（決定的でなければ失敗が再現しない）。
    let mut scrambled: Vec<usize> = (0..n).collect();
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for i in (1..n).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        scrambled.swap(i, (seed % (i as u64 + 1)) as usize);
    }

    let orders: [(&str, Vec<usize>); 3] = [
        ("順方向", (0..n).collect()),
        ("逆順", (0..n).rev().collect()),
        ("乱順", scrambled),
    ];
    let mut full = String::new();
    for (label, order) in orders {
        // 3 通りの順序を独立に試すため、走査ごとにチェーンを空から始める。製品のカーソルは
        // スレッド寿命で索引をまたぐ。索引をまたいだときの正しさは
        // `path_store_cursor_discards_chain_across_stores` が固定する。
        let mut cursor = PathCursor::new();
        for i in order {
            store.normalized_into(&mut full, i);
            let via_cursor = cursor.normalized(&store, i).to_string();
            assert_eq!(
                via_cursor, full,
                "{label}: カーソルと素直な組み立てがずれた（index {i}）"
            );
            assert_eq!(
                via_cursor, expected[i],
                "{label}: 現物とずれた（index {i}）"
            );
        }
    }
}

/// 索引の差し替えをまたぐ fixture（#1442 の再現）。A と B は**同じ index に別の文字列**を持つ
/// ——同じ entries から 2 回建てると、チェーンを誤って流用しても出力が一致し、テストは
/// 何も検知しない。
fn swap_fixture_a() -> Vec<AppEntry> {
    entries_from_paths(&[
        ("C:\\aaa", true),
        ("C:\\aaa\\zzz", true),
        ("C:\\aaa\\zzz\\two.exe", false),
    ])
}

fn swap_fixture_b() -> Vec<AppEntry> {
    entries_from_paths(&[
        ("C:\\bbb", true),
        ("C:\\bbb\\abc", true),
        ("C:\\bbb\\abc\\one.exe", false),
        ("C:\\bbb\\one.exe", false),
    ])
}

fn entries_from_paths(paths: &[(&str, bool)]) -> Vec<AppEntry> {
    let mut entries: Vec<AppEntry> = paths
        .iter()
        .map(|&(p, is_folder)| {
            let tail = p.rsplit('\\').next().unwrap();
            let name = if is_folder {
                tail
            } else {
                tail.rsplit_once('.').unwrap().0
            };
            AppEntry {
                name: name.to_string(),
                target_path: p.to_string(),
                is_folder,
            }
        })
        .collect();
    entries.sort_by(|a, b| a.target_path.cmp(&b.target_path));
    entries
}

/// 回帰テスト: **カーソルは索引をまたいで生きる**（製品では `CURSOR` がスレッド寿命である）。
/// 別の索引で組み立てたチェーンを、同じ番号の親として流用してはならない（#1442）。
///
/// 系列 1 は**葉から**始める——A を全件走査すると index 0（根）でチェーンが捨てられ、
/// 流用が起きないまま通る。系列 2 は A → B の根 → A と往復する。この系列が検知するのは、
/// 根の分岐で索引の切り替わりを記録し損ねる形である（根でチェーンを作り直したのに、
/// どの索引のチェーンかを更新しない）。
#[test]
fn path_store_cursor_discards_chain_across_stores() {
    use crate::indexer::normalize_entry_key;
    use crate::search::path_store::{PathCursor, PathStore};

    let a_entries = swap_fixture_a();
    let b_entries = swap_fixture_b();
    let keys_of = |entries: &[AppEntry]| -> Vec<String> {
        entries
            .iter()
            .map(|e| normalize_entry_key(&e.target_path))
            .collect()
    };
    let (a_keys, b_keys) = (keys_of(&a_entries), keys_of(&b_entries));
    let a = PathStore::build(a_entries);
    let b = PathStore::build(b_entries);

    let stores = [(&a, &a_keys), (&b, &b_keys)];
    // 各手は（索引: 0 = A / 1 = B, index）。
    let series: [(&str, &[(usize, usize)]); 2] = [
        (
            "A の葉 → B",
            &[(0, 2), (1, 2), (1, 3), (1, 0), (1, 1), (1, 2), (1, 3)],
        ),
        ("A の葉 → B の根 → A", &[(0, 2), (1, 0), (0, 1)]),
    ];
    for (label, steps) in series {
        let mut cursor = PathCursor::new();
        for (step, &(which, i)) in steps.iter().enumerate() {
            let (store, keys) = stores[which];
            assert_eq!(
                cursor.normalized(store, i),
                keys[i],
                "{label}: {} 手目（index {i}）が現物とずれた",
                step + 1
            );
        }
    }
}

/// 回帰テスト: 製品の形での再現（#1442）。同じ worker で索引 A を検索した後に索引 B を検索しても、
/// B の履歴ブーストが効く。
///
/// **A と B は同じ `install` の中で走らせる**——`pool_of(1)` を 2 回呼ぶと別のスレッドになり、
/// カーソルが共有されない。再現の条件はほかに 3 つある:
///
/// - A のクエリは A の葉に当たる名前にする（当たらなければカーソルに触れない）
/// - B のクエリは根を読まない名前一致にする（パスクエリは index 0 の根でチェーンを
///   捨てるので、再現しない）
/// - fixture は、rayon の分割が起きない件数に保つ
#[test]
fn history_boost_survives_index_swap_on_same_worker() {
    let mut history = HistoryStore::empty();
    for _ in 0..3 {
        history.record_launch("C:\\bbb\\one.exe", "one");
    }
    let mut engine_a = SearchEngine::new(swap_fixture_a());
    let mut engine_b = SearchEngine::new(swap_fixture_b());

    let (a_results, b_results) = pool_of(1).install(|| {
        let a = engine_a.search("two", 8, &empty_history(), SearchMode::Substring);
        let b = engine_b.search("one", 8, &history, SearchMode::Substring);
        (a, b)
    });
    assert_eq!(a_results.len(), 1, "A のクエリが葉に当たっていない");
    let paths: Vec<&str> = b_results.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        ["C:\\bbb\\one.exe", "C:\\bbb\\abc\\one.exe"],
        "索引の差し替え後に履歴ブーストが外れた"
    );
}

/// 原文の再構築が `target_path` と 1 バイトも違わないことを、実データの全件で確かめる。
///
/// **正規化版の一致だけでは足りない**——tie-break の遅い経路（`PathStore::cmp_paths`）と
/// 表示パス（`SearchResult.path`）は原文のバイトに載る。1 バイトのずれは、同スコアの並びが
/// 入れ替わる・表示されたパスで開けない、という形で現れる。
///
/// **原文はファイルシステムを走査して取る。`index.bin` から取ってはならない。**
/// v7 の `index.bin` は `target_path` を持たないので、そこから読んだ値は既に
/// `raw_path_into` の出力である——それを組み直しと突き合わせても
/// **「組み直し対組み直し」の不動点を見るだけ**で、`raw_path_into` がどれだけ壊れていても
/// assert は落ちない（成功メッセージまで出る。実際にその形で一度書かれていた）。
/// スキャナの `target_path` だけが、ツリーを 1 度も通っていない原文である。
///
/// **`#[ignore]` はそのコスト**（実測 75 秒の全走査）。実インデックスの有無ではなく
/// config の scan パスの有無で成否が決まるので、CI では走らせない。
///
/// **撤去条件**: 原文の組み直し（`raw_path_into`）を製品から消す変更と同じ PR で消す。それまでは恒久の検知器である。
#[test]
#[ignore = "実データ照合。全走査 75 秒ゆえ手元で明示実行する"]
fn path_store_raw_matches_target_path_over_real_index() {
    use crate::search::path_store::PathStore;

    // **原文はファイルシステムの走査から取る**（`index.bin` から取ると不動点になる）。
    // 走査・整列・非空の検算は `common::real_scanned_entries` が持つ——**規則の写しを
    // ここへ書かないこと**。
    let Some(entries) = super::common::real_scanned_entries() else {
        return;
    };

    // `build` は `entries` を消費するので、比較相手は先に取り分ける。
    let expected: Vec<String> = entries.iter().map(|e| e.target_path.clone()).collect();
    let store = PathStore::build(entries);
    let mut buf = String::new();
    for (i, want) in expected.iter().enumerate() {
        store.raw_into(&mut buf, i);
        assert_eq!(&buf, want, "原文の再構築がずれている（index {i}）");
    }
    println!(
        "{} 件で原文の再構築が、走査した target_path とバイト一致しました。",
        expected.len()
    );
}

/// PATH のプレフィルタのキーが `normalize_file_name_key_into` と一致することを、実データの全件で確かめる。
///
/// **機構としての保証は合成 fixture のほう**（`index_tree.rs` の
/// `file_key_matches_normalize_file_name_key_on_both_arms`）が持つ。ここが足すのは規模と、
/// 合成では作れない実際のパスの形（深い階層・非 ASCII・空白・大文字の拡張子）である。
///
/// **入力が `index.bin` 由来でも循環しない。** プレフィルタはツリーの `name` + 拡張子から、比較相手は
/// フルパスの末尾成分から導くので、突き合わせているのは 2 つの正規化関数が末尾で一致するか
/// であって、組み直しの正しさではない。
#[test]
fn index_tree_file_key_matches_normalize_file_name_key_over_real_index() {
    let Some(entries) = real_index_entries() else {
        return;
    };
    let expected: Vec<String> = entries
        .iter()
        .map(|e| {
            let mut b = String::new();
            crate::indexer::normalize_file_name_key_into(&mut b, &e.target_path);
            b
        })
        .collect();
    let tree = crate::index_tree::IndexTree::build(entries);

    let (mut roots, mut children) = (0usize, 0usize);
    let (mut buf, mut seg) = (String::new(), String::new());
    let parent: Vec<u32> = (0..tree.len())
        .map(|i| crate::index_tree::TreeNodes::parent_of(&tree, i))
        .collect();
    for (i, want) in expected.iter().enumerate() {
        if parent[i] == crate::index_tree::NO_PARENT {
            roots += 1;
        } else {
            children += 1;
        }
        tree.file_key_into(&mut buf, &mut seg, i);
        assert_eq!(
            &buf, want,
            "プレフィルタのキーが正規化とずれている（index {i}）"
        );
    }
    // **両方の分岐が通ったことを数える。** 根は実データで 0.1% 未満しか居ないので、数えないと
    // 「根の分岐は 1 度も走らなかった」を一致と読み違える。
    assert!(roots > 0 && children > 0, "片方の分岐しか通っていない");
    println!(
        "{} 件でプレフィルタのキーが一致しました（根 {roots} 件 / 非根 {children} 件）。",
        expected.len()
    );
}

/// 正規化キーの組み立てが `normalize_entry_key` と 1 バイトも違わないことを、実インデックスの
/// 全件で確かめる。**組み立てるのは製品が実際に通る [`PathCursor`] のほうである**——全件走査は
/// カーソル経由であり、素直な組み立て（`PathStore::normalized_into`）はその参照実装にすぎない。
///
/// ここが 1 バイトずれると履歴照合が黙って外れる（クラッシュせず検索結果も返り、ブーストだけが
/// 消える）。走査順は製品と同じ昇順＝チェーンが当たり続ける経路で、外れる経路は
/// [`path_store_cursor_matches_full_rebuild`] が逆順・乱順で受け持つ。
#[test]
fn path_store_cursor_matches_normalize_entry_key_over_real_index() {
    use crate::indexer::normalize_entry_key;
    use crate::search::path_store::{PathCursor, PathStore};

    let Some(entries) = real_index_entries() else {
        return;
    };
    let expected: Vec<String> = entries
        .iter()
        .map(|e| normalize_entry_key(&e.target_path))
        .collect();
    let store = PathStore::build(entries);
    let mut cursor = PathCursor::new();
    for (i, want) in expected.iter().enumerate() {
        assert_eq!(
            cursor.normalized(&store, i),
            want.as_str(),
            "カーソルの組み立てが現物とずれている（index {i}）"
        );
    }
    println!(
        "{} 件でカーソルの組み立てが normalize_entry_key と一致しました。",
        expected.len()
    );
}

/// 履歴照合の手前でキーの組み立てを省く判定（`HistoryLookup::may_hit`・#1450）が、履歴のある
/// 候補を落とさない。同じ末尾セグメントを持つ兄弟を並べ、履歴の無い方は省かれても、ある方は
/// ブーストが効いて順位が入れ替わることを、global と folder_expansion の 2 つの表で確かめる。
/// global は空クエリで記録する——`record_launch` は空でないクエリを query 表にも書くので、
/// そうすると query 表のキーが global の漏れを隠す。記録は大文字小文字を変えて書く（照合は
/// 正規化キーで行う）。
#[test]
fn history_boost_survives_history_tail_skip() {
    let mut entries = vec![
        make_entry("tool", "C:\\a\\tool.exe"),
        make_entry("tool", "C:\\b\\tool.exe"),
    ];
    for path in ["C:\\x\\Proj", "C:\\y\\Proj"] {
        entries.push(AppEntry {
            name: "Proj".to_string(),
            target_path: path.to_string(),
            is_folder: true,
        });
    }

    let mut launched = HistoryStore::empty();
    launched.record_launch("c:\\B\\TOOL.EXE", "");
    let mut engine = SearchEngine::new(entries.clone());
    let results = engine.search("tool", 8, &launched, SearchMode::Substring);
    let paths: Vec<&str> = results.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        ["C:\\b\\tool.exe", "C:\\a\\tool.exe"],
        "global の履歴ブーストが外れた"
    );

    let mut expanded = HistoryStore::empty();
    expanded.record_folder_expansion("c:\\Y\\proj");
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("proj", 8, &expanded, SearchMode::Substring);
    let paths: Vec<&str> = results.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        ["C:\\y\\Proj", "C:\\x\\Proj"],
        "folder_expansion の履歴ブーストが外れた"
    );
}

/// **パスクエリで `entry_view` を一致の後まで遅らせても、順序とブーストが変わらない**（#1634）。
///
/// 遅らせた後も、一致した候補では `entry_view` が 2 か所で読まれる: 同点の第 3 キー
/// （`ScoredEntry::lower_name`）と、フォルダ展開のブーストが読む `is_folder` である。比較相手は
/// フラグを立てた同じ索引で、name・kana の照合と `entry_view` の後回しがどれも無効になる。
/// `c:\` は全件がパスの位置 0 で当たるので、順序は履歴のブーストと同点の解き方だけで決まる。
/// 空の履歴では `is_folder` の読みを検出しないので、展開と起動の履歴を置く。
#[test]
fn deferred_entry_view_keeps_order_and_boosts_for_path_queries() {
    let mut entries = vec![
        make_entry("tool", "C:\\a\\tool.exe"),
        make_entry("tool", "C:\\b\\tool.exe"),
        make_entry("Beta", "C:\\c\\beta.exe"),
        make_entry("alpha", "C:\\d\\alpha.exe"),
    ];
    for path in ["C:\\x\\Proj", "C:\\y\\Proj"] {
        entries.push(AppEntry {
            name: "Proj".to_string(),
            target_path: path.to_string(),
            is_folder: true,
        });
    }
    let mut history = HistoryStore::empty();
    history.record_launch("c:\\B\\TOOL.EXE", "");
    history.record_folder_expansion("c:\\Y\\proj");

    let mut optimized = SearchEngine::new(entries.clone());
    let mut baseline = SearchEngine::new(entries);
    baseline.any_name_has_path_sep = true;
    assert!(!optimized.any_name_has_path_sep, "テストの前提");

    for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
        for q in ["c:\\", "\\proj", "\\tool.exe"] {
            let run = |engine: &mut SearchEngine| -> Vec<(String, String)> {
                engine
                    .search_with_options(q, 20, &history, mode, migemo_config())
                    .into_iter()
                    .map(|r| (r.name, r.path))
                    .collect()
            };
            let got = run(&mut optimized);
            assert_eq!(got, run(&mut baseline), "{mode:?} {q:?}: 順序が変わった");
            if q == "c:\\" {
                assert_eq!(
                    got.len(),
                    6,
                    "{mode:?}: 全件が当たるはず（ブーストの比較が空になる）"
                );
                // 同点の第 3 キーは小文字化した名前で比べる（`ScoredEntry::lower_name`）。表示名で比べると
                // "Beta" が "alpha" より前に来る。両方の経路に効く変異は上の比較では捕まらない。
                let at = |n: &str| got.iter().position(|(name, _)| name == n);
                assert!(
                    at("alpha").unwrap() < at("Beta").unwrap(),
                    "{mode:?}: 同点の第 3 キー: {got:?}"
                );
            }
            let pos = |p: &str| got.iter().position(|(_, path)| path == p);
            for (boosted, plain) in [
                ("C:\\b\\tool.exe", "C:\\a\\tool.exe"),
                ("C:\\y\\Proj", "C:\\x\\Proj"),
            ] {
                if let (Some(b), Some(p)) = (pos(boosted), pos(plain)) {
                    assert!(
                        b < p,
                        "{mode:?} {q:?}: {boosted} のブーストが外れた: {got:?}"
                    );
                }
            }
        }
    }
}

/// 候補の末尾セグメントを、フルパスを組み立てずに書く `PathStore::key_tail_into` が、カーソルの
/// 組み立てたキーの末尾セグメントと 1 バイトも違わないことを、実 `index.bin` の全件で確かめる
/// （#1450。**実インデックスが無ければ自動スキップ**）。ずれると、履歴のある候補で
/// `HistoryLookup::may_hit` が偽を返し、ブーストだけが黙って消える。
#[test]
fn key_tail_into_matches_cursor_key_tail_over_real_index() {
    let Some(entries) = real_index_entries() else {
        return;
    };
    let n = entries.len();
    assert_key_tail_matches_cursor(entries);
    println!("{n} 件で末尾セグメントがカーソルのキーと一致しました。");
}

/// 同じ一致を、境界を揃えた合成 fixture で確かめる（実インデックスの無い CI でも走る）。
/// 根そのもの・`\` で終わる根・`/` を含む根・非 ASCII・ASCII の大文字を混ぜる。
#[test]
fn key_tail_into_matches_cursor_key_tail() {
    let mut entries = cursor_fixture();
    entries.extend([
        make_entry("C:\\", "C:\\"),
        make_entry("Tööl", "C:\\Ünï\\Tööl.EXE"),
        make_entry("fwd", "E:/fwd/Mixed.Lnk"),
        make_entry("root", " F:\\Root "),
    ]);
    assert_key_tail_matches_cursor(entries);
}

/// 期待値は**現物**（`normalize_entry_key`・履歴が記録するキー）の末尾セグメントから取る。
/// カーソルと `key_tail_into` は 1 段の書き方（`push_own_segment`）を共有するので、カーソルと
/// 比べるだけでは、共有した規則そのものの誤り（根の `trim` を外す等）を検出しない。
fn assert_key_tail_matches_cursor(entries: Vec<AppEntry>) {
    use crate::indexer::normalize_entry_key;
    use crate::search::path_store::{PathCursor, PathStore, key_tail};

    let keys: Vec<String> = entries
        .iter()
        .map(|e| normalize_entry_key(&e.target_path))
        .collect();
    let store = PathStore::build(entries);
    let mut cursor = PathCursor::new();
    let mut buf = String::new();
    for (i, key) in keys.iter().enumerate() {
        assert_eq!(
            cursor.normalized(&store, i),
            key.as_str(),
            "カーソルのキーが現物とずれている（index {i}）"
        );
        assert_eq!(
            store.key_tail_into(&mut buf, i),
            key_tail(key),
            "末尾セグメントが現物のキーとずれている（index {i}）"
        );
    }
}

/// **パスクエリでも、表示名へのマッチはどのモードでも失われない。**
///
/// `score_one_entry` はパスクエリのとき name の照合を飛ばすが、それが許されるのは、
/// 区切りを含まない名前に区切りを含む needle が当たりえないときだけである（論証の正本は
/// `search/scoring.rs` の `skips_name_match` の doc）。**表示名が区切りを含むエントリではその前提が
/// 崩れる**ので、飛ばす条件は `SearchEngine::any_name_has_path_sep` が測った実測値で閉じている。
///
/// このテストは**その閉じ方（表示名の側の条件）が効いていることの検知器**である——#1057 の実装当時、素朴に
/// `has_path_sep` だけで飛ばす変異を当てると既存テストと clippy は全て通り、これだけが落ちた
/// （実測）。パスにはわざと当たらないクエリを使うので、**name の照合が唯一のマッチ経路**である。
/// 3 モードを回すのは、飛ばす条件がモードを問わないからである（#1526）。
#[test]
fn name_match_survives_when_display_name_contains_path_separator_in_every_mode() {
    // 表示名が `\` を含む。target_path は別ドライブにしてパスマッチを成立させない。
    let entries = vec![make_entry("c:\\tool", "D:\\other\\app.exe")];
    let mut engine = SearchEngine::new(entries);

    for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
        let results = engine.search("c:\\tool", 8, &empty_history(), mode);

        assert_eq!(
            results.len(),
            1,
            "{mode:?}: 表示名へのマッチが失われた（パスは当たらないので唯一の経路である）"
        );
        assert_eq!(results[0].name, "c:\\tool", "{mode:?}");
    }
}

/// **PATH 併合が積むような形のエントリで、フラグが静かに立たない。**
///
/// 上のテストはフラグが**落ちる**向き（結果が壊れる）を守る。こちらは**立つ**向きを守る——フラグが
/// 立つと `score_one_entry` はパスクエリでも全件で name を照合し、**削減だけが全損する**。
/// 結果は正しいままなので、既存の挙動テストは 1 本も落ちない（#1057 のレビュー M-3）。
///
/// **併合の経路そのものを通す。** PATH 併合は `IndexTree::extend_with_roots` が表示名をファイル名、
/// `target_path` をフルパスにして根として積む形で、**`IndexTree::build` は通らない**（別実装）。
/// ゆえに `build` だけのテストでは併合側の変異を 1 つも検出できない。先例は
/// `search/tests/build.rs` の PATH マージ検証（同じ `build` → `extend_with_roots` →
/// `new_from_tree` の並び）。
///
/// **実 index のテスト（[`skipping_name_scoring_changes_nothing_over_real_index`]）では代用できない**
/// ——`index.bin` は PATH 併合の**前**に書かれるので、あちらの入力に PATH エントリは 1 件も
/// 含まれない。
#[test]
fn path_env_merge_does_not_raise_any_name_has_path_sep() {
    use crate::index_tree::IndexTree;

    let base = vec![make_entry("app", "C:\\tool\\editor\\app.exe")];
    // PATH 由来の形: 表示名はファイル名、`target_path` はフルパス。根として積まれる。
    let path_entries = vec![
        make_entry("node.exe", "C:\\Program Files\\nodejs\\node.exe"),
        make_entry("git.exe", "C:\\Program Files\\Git\\cmd\\git.exe"),
    ];
    let mut tree = IndexTree::build(base);
    tree.extend_with_roots(path_entries);
    let engine = SearchEngine::new_from_tree(tree, false);

    assert!(
        !engine.any_name_has_path_sep,
        "PATH 併合でフラグが立った。パスクエリで name の照合が全件で走り #1057 の削減が\
         全損する（**結果は正しいままなので他のテストは 1 本も落ちない**）"
    );
}

/// **かなの列も測る**（#1634）。かなの照合を飛ばす条件（`skips_kana_match`）は、かなの名前が区切りを
/// 含まないことに拠る。その前提を wana_kana の変換の性質に置かず、構築時に測る。ここでは関数そのものに、
/// かなの列だけが区切りを持つ入力を当てる——名前から作るかなは区切りを含まないので、索引を建てる経路
/// では、かなの列を測り忘れても挙動が変わらず、この 1 本と列ファイルのテストしか赤にならない。
#[test]
fn names_have_path_sep_measures_the_kana_column() {
    let engine = SearchEngine::new_with_migemo(vec![make_entry("app", "C:\\tool\\app.exe")], true);
    let measure = |kana: [&str; 2]| {
        names_have_path_sep(
            engine.entries.names_blobs(),
            &engine.lower_names,
            &engine.lower_file_names,
            kana,
        )
    };
    assert!(
        !measure(engine.kana_lower_names.blobs()),
        "区切りの無い名前で立った"
    );
    for kana in [["\\びん", ""], ["", "び/ん"], ["び¥ん", ""]] {
        assert!(measure(kana), "かなの列の区切りを見落とした: {kana:?}");
    }
}

/// 上のテストの、PATH 併合と migemo 有効の版（立つ向きを守る）。列ファイルから組む経路と同じく、
/// `set_kana` でかなを建ててから `extend_with_path_entries` で PATH の末尾を足す。
#[test]
fn path_env_merge_with_migemo_does_not_raise_any_name_has_path_sep() {
    let mut engine =
        SearchEngine::new_with_migemo(vec![make_entry("app", "C:\\tool\\editor\\app.exe")], false);
    engine.set_kana(true);
    engine.extend_with_path_entries(
        &[
            make_entry("node.exe", "C:\\Program Files\\nodejs\\node.exe"),
            make_entry("git.exe", "C:\\Program Files\\Git\\cmd\\git.exe"),
        ],
        true,
    );
    assert_eq!(
        engine.kana_lower_names.len(),
        engine.len(),
        "かなの列が伸びていない"
    );
    assert!(
        !engine.any_name_has_path_sep,
        "migemo 有効の PATH 併合でフラグが立った（削減が全損する。結果は正しいままである）"
    );
}

/// **実 index 全件 + PATH マージで、整列範囲の高速路を使っても結果が集合・順序とも変わらない。**
///
/// 比較相手は「範囲を 0 へ潰して高速路を殺した同じ索引」である（#1067）。**この検知器が
/// 要るのは `cmp_paths` が tie-break の最終キーだからである**——結果の集合は変わらず、
/// **順序だけ**が静かに動く形の退行しか起きない。件数の一致では検出されない。
///
/// **PATH マージを通すのが要点である。** 通さないと索引は全件が範囲の中に居て、A も B も
/// 同じ経路を通る（`force_unsorted_for_test` を当てた B 側だけが遅い経路になるので比較は
/// 成立するが、**この最適化が新しく生きた組み合わせ**——範囲の内と外をまたぐ比較——は
/// 1 回も走らない）。
///
/// **撤去条件**: 整列範囲の高速路（`sorted_by_path`）を製品から消す変更と同じ PR で消す。それまでは恒久の検知器である。
#[test]
#[ignore = "実インデックス依存。手元で release 実行する"]
fn sorted_prefix_fast_path_changes_nothing_over_real_index() {
    let Some(entries) = real_index_entries() else {
        return;
    };
    let config = read_real_config_read_only().expect("real_index_entries が読めた config");
    let build = || {
        // 製品と同じく、列ファイルを解析した索引の形で PATH を足す。
        let (tree, masks) = crate::indexer::derive_columns(entries.clone()).into_cached_masks();
        let column_file =
            SearchEngine::new_with_cached_masks(tree, masks, false).into_column_file_form();
        let mut material = crate::indexer::IndexMaterial::prepared(column_file);
        let path_entries = material.scan_path_env(config.search.show_hidden_system);
        material.extend_with_path_entries(path_entries);
        SearchEngine::from_material(material, false)
    };
    let mut optimized = build();
    let mut baseline = build();
    baseline.force_unsorted_for_test();

    let prefix = optimized.sorted_prefix_len();
    let n = optimized.entry_count();
    assert!(
        prefix > 0 && prefix < n,
        "範囲の内と外が同居していない（prefix {prefix} / 全 {n} 件）——\
         この形でないと、またぐ比較が 1 回も走らないまま緑になる"
    );
    assert_eq!(
        baseline.sorted_prefix_len(),
        0,
        "B 側で高速路が死んでいない"
    );

    let history = empty_history();
    let queries = [
        "c:\\",
        "c:\\users",
        "c:\\users\\",
        "\\program files\\",
        "\\zzz-no-such-path\\",
        "c:\\windows\\system32\\",
        "\\appdata\\local\\",
        "c:\\notepad.exe",
    ];
    for q in queries {
        let want: Vec<(String, String)> = baseline
            .search(q, 200, &history, SearchMode::Substring)
            .into_iter()
            .map(|r| (r.name, r.path))
            .collect();
        let got: Vec<(String, String)> = optimized
            .search(q, 200, &history, SearchMode::Substring)
            .into_iter()
            .map(|r| (r.name, r.path))
            .collect();
        assert_eq!(want, got, "クエリ {q:?} で結果または順序が変わった");
        println!("  {q:?}: {} 件が集合・順序とも一致", want.len());
    }
    println!(
        "{n} 件（うち範囲内 {prefix} 件）で全 {} クエリが一致しました。",
        queries.len()
    );
}

/// **実 index 全件で、name スコアリングを飛ばしても結果が集合・順序とも変わらない。**
///
/// 比較相手は「フラグを強制的に立てて最適化を無効にした同じエンジン」である（#1057）。合成 fixture では
/// なく実運用点の全件で突き合わせるのが要点で、**件数の一致では足りない**——パスマッチは
/// 同点が出やすく、tie-break の経路が変われば順序だけが動く。ゆえに `(name, path)` の列を
/// 順序ごと比べる。飛ばす条件はモードを問わないので、3 モードを回す（#1526）。
///
/// **migemo を有効にして建て、kana のクエリが生じるパスクエリ（`\bin\`・`/bin/`）を含める**（#1634）。
/// フラグは name・kana の照合と `entry_view` の後回しを同時に決めるので、立てた側では 3 つとも無効になる。
/// migemo 無効で建てると kana の経路を 1 度も通らない。
///
/// **このテストが見るのは、実運用点で前提（区切りを含む表示名と kana の名前が 0 件）が成り立つことと、
/// その下で結果が変わらないことだけである。** 前提が成り立つ入力では飛ばしても結果は同じに
/// なるので、飛ばす条件の誤り（前提を外す変異など）は落とせない。それを落とすのは合成 fixture の
/// [`name_match_survives_when_display_name_contains_path_separator_in_every_mode`] である。
///
/// **撤去条件**: パスクエリで name のスコアリングを飛ばす最適化を製品から消す変更と同じ PR で消す。それまでは恒久の検知器である。
#[test]
#[ignore = "実インデックス依存。手元で release 実行する"]
fn skipping_name_scoring_changes_nothing_over_real_index() {
    let Some(entries) = real_index_entries() else {
        return;
    };
    let n = entries.len();
    let mut optimized = SearchEngine::new_with_migemo(entries.clone(), true);
    let mut baseline = SearchEngine::new_with_migemo(entries, true);
    // フラグを立てる = 「区切りを含む名前が在る」＝ 飛ばさない＝ 改修前と同じ経路。
    baseline.any_name_has_path_sep = true;
    assert!(
        !optimized.any_name_has_path_sep,
        "実運用点では区切りを含む表示名・kana の名前は 0 件のはずで、立っていたら前提が崩れている"
    );

    let history = empty_history();
    let options = migemo_config();
    let queries = [
        "users",
        "\\bin\\",
        "/bin/",
        "c:\\",
        "c:\\users",
        "c:\\users\\",
        "\\program files\\",
        "\\zzz-no-such-path\\",
        "c:\\windows\\system32\\",
        "\\appdata\\local\\",
        "notepad.exe",
        "c:\\notepad.exe",
    ];
    let modes = [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy];
    for mode in modes {
        for q in queries {
            let want: Vec<(String, String)> = baseline
                .search_with_options(q, 200, &history, mode, options)
                .into_iter()
                .map(|r| (r.name, r.path))
                .collect();
            let got: Vec<(String, String)> = optimized
                .search_with_options(q, 200, &history, mode, options)
                .into_iter()
                .map(|r| (r.name, r.path))
                .collect();
            assert_eq!(
                want, got,
                "{mode:?}: クエリ {q:?} で結果または順序が変わった"
            );
            println!("  {mode:?} {q:?}: {} 件が集合・順序とも一致", want.len());
        }
    }
    println!(
        "{n} 件の実インデックスで、{} モード × {} クエリが一致しました。",
        modes.len(),
        queries.len()
    );
}

/// NFD（`か` + U+3099）で保存されたパス。macOS 由来のファイル名などで起きる。
const NFD_GAME: &str = "か\u{3099}ーむ";

/// **NFD で保存されたパスに、NFC のクエリがパスマッチで当たる**（`SPEC.md`「4.1 検索方式」・#1394）。
#[test]
fn path_match_nfc_query_finds_nfd_path() {
    let entries = vec![make_entry(
        "app",
        &format!("C:\\tools\\{NFD_GAME}\\app.exe"),
    )];
    let mut engine = SearchEngine::new(entries);
    for q in ["がーむ\\", "がーむ\\app", "tools\\が"] {
        let results = engine.search(q, 8, &empty_history(), SearchMode::Substring);
        assert_eq!(results.len(), 1, "{q:?}");
    }
}

/// **NFC で保存されたパスに、NFD のクエリがパスマッチで当たる**（#1394）。
#[test]
fn path_match_nfd_query_finds_nfc_path() {
    let entries = vec![make_entry("app", "C:\\tools\\がーむ\\app.exe")];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search(
        &format!("{NFD_GAME}\\"),
        8,
        &empty_history(),
        SearchMode::Substring,
    );
    assert_eq!(results.len(), 1);
}

/// **合成するので、結合文字の直前で終わる部分クエリは NFD のパスに当たらない**
/// （`SPEC.md`「4.2 クエリ正規化」・#1394）。合成しなかった頃は `tools\か` が `か` + U+3099 の
/// `か` に当たっていた。名前の照合（#1285）と同じ扱いである。
#[test]
fn path_match_query_ending_before_a_combining_mark_does_not_match() {
    let entries = vec![make_entry(
        "app",
        &format!("C:\\tools\\{NFD_GAME}\\app.exe"),
    )];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("tools\\か", 8, &empty_history(), SearchMode::Substring);
    assert!(results.is_empty(), "{results:?}");
}

/// **NFD のパスでも、パスマッチに履歴のブーストが乗る**（#1394）。履歴の照合は合成する前の
/// 識別用のキー（`normalize_entry_key`）で行う。記録したパスは合成していないので、合成したキーで
/// 照合するとブーストが消える。ブーストが無ければ名前の昇順で `a_app` が先に来る。
#[test]
fn path_match_on_nfd_path_receives_history_boost() {
    let dir = format!("C:\\tools\\{NFD_GAME}");
    let entries = vec![
        make_entry("a_app", &format!("{dir}\\a_app.exe")),
        make_entry("b_app", &format!("{dir}\\b_app.exe")),
    ];
    let mut history = HistoryStore::empty();
    for _ in 0..5 {
        history.record_launch(&format!("{dir}\\b_app.exe"), "");
    }
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("がーむ\\", 8, &history, SearchMode::Substring);
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["b_app", "a_app"]);
}

/// **クエリが ASCII でも、パス側は合成してから照合する**（#1394）。NFC は非 ASCII を ASCII へ写す
/// 字を持つ（U+037E GREEK QUESTION MARK → `;`）。「クエリが ASCII ならパス側の合成を飛ばす」近道を
/// 入れると、U+037E を含むパスに `;` のクエリが当たらなくなる。
#[test]
fn path_match_composes_the_path_even_for_an_ascii_query() {
    let entries = vec![make_entry("app", "C:\\tools\\x\u{37e}y\\app.exe")];
    let mut engine = SearchEngine::new(entries);
    let results = engine.search("x;y\\", 8, &empty_history(), SearchMode::Substring);
    assert_eq!(results.len(), 1);
}

/// **パスマッチの合成は NFC であり、互換分解（NFKC）はしない**（`SPEC.md`「4.1 検索方式」・#1394）。
/// 合字 `ﬁ`（U+FB01）と全角英字は互換分解で ASCII になるが、パスマッチでは別の字のままである。
/// 両辺が同じ関数を通る `assert_sides_agree` は、両方が NFKC になっても一致したままなので、ここで別に固定する。
#[test]
fn path_match_does_not_apply_compatibility_decomposition() {
    let entries = vec![
        make_entry("app", "C:\\\u{fb01}le\\app.exe"),
        make_entry("other", "C:\\ｇａｍｅ\\other.exe"),
    ];
    let mut engine = SearchEngine::new(entries);
    for q in ["file\\", "game\\"] {
        let results = engine.search(q, 8, &empty_history(), SearchMode::Substring);
        assert!(results.is_empty(), "{q:?}: {results:?}");
    }
}

/// **パスとクエリは、正準等価（NFC と NFD）なら同じ照合用の文字列になる**（#1394）。canonical 分解を
/// 持つ全コードポイントについて、片方を NFD・もう片方を NFC で与え、両向きで比べる（両辺の作り方は
/// `assert_sides_agree`）。小文字化と合成の順序が正準等価を壊す字が現れると、ここが落ちる。
#[test]
fn path_match_sides_agree_on_canonically_equivalent_input() {
    let singles = (0..=0x10FFFF_u32)
        .filter_map(char::from_u32)
        .map(|c| c.to_string());
    assert_sides_agree(singles, 10_000);
}

/// **2 字の列（基底 + 結合文字）でも、正準等価なら両辺が一致する**（#1394）。単一字の検知器は、
/// 小文字化で基底が変わった字が後ろの結合文字と合成する形を見ない（`É` + U+0301 のような列）。
///
/// 母集団は、1 字目が小文字化で変わる字と canonical 分解の 1 字目、2 字目が canonical 分解の 2 字目
/// （合成の相手になりうる結合文字）の組である。
#[test]
fn path_match_sides_agree_on_composing_pairs() {
    use icu_normalizer::properties::{CanonicalDecompositionBorrowed, Decomposed};
    let all = || (0..=0x10FFFF_u32).filter_map(char::from_u32);
    let dec = CanonicalDecompositionBorrowed::new();
    let pairs: Vec<(char, char)> = all()
        .filter_map(|c| match dec.decompose(c) {
            Decomposed::Expansion(a, b) => Some((a, b)),
            _ => None,
        })
        .collect();
    let mut firsts: Vec<char> = all()
        .filter(|&c| c.to_lowercase().ne(std::iter::once(c)))
        .chain(pairs.iter().map(|&(a, _)| a))
        .collect();
    firsts.sort_unstable();
    firsts.dedup();
    let mut seconds: Vec<char> = pairs.iter().map(|&(_, b)| b).collect();
    seconds.sort_unstable();
    seconds.dedup();
    let inputs = firsts
        .iter()
        .flat_map(|&a| seconds.iter().map(move |&b| format!("{a}{b}")));
    assert_sides_agree(inputs, 10_000);
}

/// `inputs` の各列について、NFD と NFC の片方をパス、もう片方をクエリとして両向きで照合用の文字列を
/// 比べる。クエリ側は製品の `prepare_query_plan` の `path_query` そのもの、パス側は
/// `normalize_entry_key` → [`crate::query::compose_for_path_match`] である。**パス側は `scoring.rs` の
/// 照合の配線を通らない**——そこで合成を外す誤りは、AC のテスト（`path_match_nfc_query_finds_nfd_path`
/// など）が捕まえる。NFD と NFC が同じ列は比べない。比べた件数が `min_compared` に届かなければ、母集団の作り方の誤りとして落とす。
fn assert_sides_agree(inputs: impl Iterator<Item = String> + Send, min_compared: usize) {
    use crate::indexer::normalize_entry_key;
    use crate::search::query_plan::prepare_query_plan;
    use rayon::iter::{ParallelBridge, ParallelIterator};
    let nfd = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd();
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
    let options = SearchOptions::default();
    let path_side = |s: &str| {
        let key = normalize_entry_key(&format!("\\{s}"));
        let mut buf = String::new();
        crate::query::compose_for_path_match(&mut buf, &key).to_owned()
    };
    let query_side = |s: &str| {
        prepare_query_plan(&format!("\\{s}"), SearchMode::Substring, &options)
            .and_then(|p| p.path_query)
            .expect("区切りを含むクエリは path_query を持つ")
    };
    let results: Vec<Vec<String>> = inputs
        .par_bridge()
        .filter_map(|s| {
            let d = nfd.normalize(&s);
            let composed = nfc.normalize(&s);
            if d == composed {
                return None;
            }
            let failures = [
                (d.as_ref(), composed.as_ref()),
                (composed.as_ref(), d.as_ref()),
            ]
            .into_iter()
            .filter_map(|(path, query)| {
                let (p, q) = (path_side(path), query_side(query));
                (p != q).then(|| format!("{s:?}: パス {path:?} → {p:?} / クエリ {query:?} → {q:?}"))
            })
            .collect();
            Some(failures)
        })
        .collect();
    assert!(
        results.len() >= min_compared,
        "母集団が {} 件しかない",
        results.len()
    );
    let mut failures: Vec<String> = results.into_iter().flatten().collect();
    failures.sort_unstable();
    assert!(
        failures.is_empty(),
        "{} 件: {:?}",
        failures.len(),
        &failures[..failures.len().min(10)]
    );
}

/// パス区切りの全体。`is_path_sep` を全コードポイントに当てて導く。
fn path_seps() -> Vec<char> {
    (0..=0x10FFFF_u32)
        .filter_map(char::from_u32)
        .filter(|&c| is_path_sep(c))
        .collect()
}

/// **Fuzzy の名前の一致が、無関係なエントリの名前に区切りがあるかどうかで変わらない**（#1588）。
///
/// 照合器へ渡す needle は書記素ごとの先頭の 1 文字なので、Grapheme_Cluster_Break=Prepend の文字（U+0600）の
/// 直後の区切りは消える。
/// name の照合を飛ばすかを、needle ではなくクエリの文字列で判定すると、`p\q` の有無で結果が変わる。
#[test]
fn fuzzy_name_match_does_not_depend_on_unrelated_names() {
    let seps = path_seps();
    assert!(
        !seps.is_empty(),
        "区切りが 1 つも無いと、下の検査が空振りする"
    );
    for sep in seps {
        let query = format!("\u{600}{sep}");
        // この 2 つが成り立たなくなったら、このテストは何も見ていない（nucleo が変わった）。
        assert!(crate::query::contains_path_sep(
            &crate::query::normalize_for_match(&query)
        ));
        assert!(
            !nucleo_matcher::Utf32String::from(query.as_str())
                .slice(..)
                .chars()
                .any(is_path_sep),
            "{query:?}: needle に区切りが残っている"
        );

        // パスは当たらないので、名前の照合が唯一の経路である。
        let target = || make_entry("\u{600}abc", "D:\\x\\y.exe");
        let names = |entries: Vec<AppEntry>, mode| -> Vec<String> {
            SearchEngine::new(entries)
                .search(&query, 8, &empty_history(), mode)
                .into_iter()
                .map(|r| r.name)
                .collect()
        };
        for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
            let alone = names(vec![target()], mode);
            let with_unrelated = names(vec![target(), make_entry("p\\q", "D:\\x\\z.exe")], mode);
            assert_eq!(alone, with_unrelated, "{mode:?} {query:?}");
            assert_eq!(
                alone.len(),
                usize::from(mode == SearchMode::Fuzzy),
                "{mode:?} {query:?}"
            );
        }
    }
}

/// 照合器の needle に区切りが残らないパスクエリでも、前回の候補を再利用しない（`SPEC.md`「4.2.1
/// インクリメンタル検索の不変条件」）。再利用すると、パスでだけ当たる `tool` が落ちる。
/// 非パス → パスの遷移を、`IncrementalCache::can_reuse` が `path_query`（`has_path_sep`）ではなく
/// needle の区切りで判定する取り違えを検出する。
#[test]
fn path_query_whose_needle_has_no_separator_does_not_reuse_candidates() {
    let entries = || {
        vec![
            make_entry("\u{600}abc", "D:\\x\\y.exe"),
            make_entry("tool", "D:\\\u{600}\\z.exe"),
        ]
    };
    let h = empty_history();
    let mut engine = SearchEngine::new(entries());
    let first = engine.search("\u{600}", 8, &h, SearchMode::Fuzzy);
    assert_eq!(first.len(), 1, "1 打鍵目は名前だけで当たる");

    let names: Vec<String> = engine
        .search("\u{600}\\", 8, &h, SearchMode::Fuzzy)
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert!(
        names.iter().any(|n| n == "tool"),
        "パスで当たるエントリが候補の再利用で落ちた: {names:?}"
    );
}

// --- 親の照合状態（#1631）---

/// 字母 `alpha` の語を、長さ `min..=max` で全部並べる。
fn all_words(alpha: &[u8], min: usize, max: usize) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut layer: Vec<Vec<u8>> = vec![Vec::new()];
    for len in 0..=max {
        if len >= min {
            out.extend(layer.iter().cloned());
        }
        layer = layer
            .iter()
            .flat_map(|w| {
                alpha.iter().map(move |&c| {
                    let mut v = w.clone();
                    v.push(c);
                    v
                })
            })
            .collect();
    }
    out
}

/// **境界の照合が、子のキーを組み立てて `find` した結果と全数で一致する**（#1631）。
///
/// 親のキー（字母 `a` `b` `\`・長さ 1〜5）、子の 1 段（字母 `a` `B`・長さ 0〜4。名前と拡張子への
/// 切り方も全部）、needle（字母 `a` `b` `\`・長さ 1〜4 で `\` を含むもの）の全組について、
/// `parent_match_state` と `child_match` の位置が、`push_separator` の規則で継いだキー（1 段は
/// 小文字化）での `Finder::find` と一致する。親のキーが `\` で終わる組（ドライブ直下の `c:\` の子）と、
/// 大文字を含む 1 段を含む。
///
/// 照らすのは参照実装の `parent_match_state` である。製品は親の照合状態を照合オートマトンから得る
/// （#1635）。製品の経路との一致は `path_boundary_automaton_matches_reference_exhaustively` が守る。
#[test]
fn path_boundary_matches_find_exhaustively() {
    use crate::index_tree::push_separator;
    use crate::search::scoring::{child_match, parent_match_state};
    use memchr::memmem::Finder;

    let keys = all_words(b"ab\\", 1, 5);
    let segs = all_words(b"aB", 0, 4);
    let needles: Vec<Vec<u8>> = all_words(b"ab\\", 1, 4)
        .into_iter()
        .filter(|n| n.contains(&b'\\'))
        .collect();
    let mut checked = 0usize;
    for n in &needles {
        let finder = Finder::new(n);
        let last = n.iter().rposition(|&c| c == b'\\').unwrap();
        let (head, tail) = (&n[..last], &n[last + 1..]);
        for k in &keys {
            let state = parent_match_state(k, finder.find(k), head);
            for s in &segs {
                let mut child = String::from_utf8(k.clone()).unwrap();
                push_separator(&mut child);
                child.push_str(&String::from_utf8(s.to_ascii_lowercase()).unwrap());
                let expected = finder.find(child.as_bytes());
                for cut in 0..=s.len() {
                    assert_eq!(
                        child_match(state, &s[..cut], &s[cut..], tail),
                        expected,
                        "K={:?} name={:?} ext={:?} n={:?}",
                        String::from_utf8_lossy(k),
                        String::from_utf8_lossy(&s[..cut]),
                        String::from_utf8_lossy(&s[cut..]),
                        String::from_utf8_lossy(n),
                    );
                    checked += 1;
                }
            }
        }
    }
    // 母集団が縮んで空振りしていないこと（1 段 31 語の切り方は 1+2·2+3·4+4·8+5·16 = 129 通り）。
    assert_eq!(checked, needles.len() * keys.len() * 129);
}

/// 親の照合状態の近道を試す fixture。ドライブ直下の根（`C:\`・キーが `\` で終わる）、親と子の間に
/// 兄弟が挟まる並び（`a\b`・`a\b c`・`a\b.txt`・`a\b\x`。`\` は空白・`.` より大きい）、大文字の 1 段、
/// 非 ASCII の祖先、親が集合に無い根を混ぜる。
fn boundary_fixture() -> Vec<AppEntry> {
    entries_from_paths(&[
        ("C:\\", true),
        ("C:\\a", true),
        ("C:\\a b", true),
        ("C:\\a.txt", false),
        ("C:\\a\\b", true),
        ("C:\\a\\b c", true),
        ("C:\\a\\b.txt", false),
        ("C:\\a\\b\\x", true),
        ("C:\\a\\b\\x\\Tool.EXE", false),
        ("C:\\a\\bin", true),
        ("C:\\a\\bin\\tool.exe", false),
        ("C:\\a\\\u{e9}", true),
        ("C:\\a\\\u{e9}\\bin.exe", false),
        ("C:\\a\\\u{e9}\\sub", true),
        ("C:\\a\\\u{e9}\\sub\\b.exe", false),
        ("D:\\orphan\\deep\\dir", true),
        ("D:\\orphan\\deep\\dir\\b.exe", false),
        // 親フォルダも索引に入れた非 ASCII。合成（U+037E → `;`、e + U+0301 → é）で一致が変わる親と、
        // 大文字・合成で一致が変わる子の段。近道が ASCII の条件で退かないと、一致を落とす。
        ("C:\\x\u{37e}y", true),
        ("C:\\x\u{37e}y\\app.exe", false),
        ("C:\\e\u{301}", true),
        ("C:\\e\u{301}\\bin.exe", false),
        ("C:\\a\\\u{c9}x.exe", false),
        ("C:\\a\\e\u{301}y.exe", false),
    ])
}

/// パスクエリの needle。区切りを先頭・途中・末尾に置き、ドライブ直下・兄弟・大文字・非 ASCII・0 件を混ぜる。
const BOUNDARY_QUERIES: &[&str] = &[
    "\\",
    "c:\\",
    "c:\\a",
    "a\\",
    "\\b",
    "a\\b",
    "a\\b\\",
    "\\a b",
    "\\a.t",
    "b\\x\\tool",
    "x\\TOOL.exe",
    "\u{e9}\\",
    "\u{e9}\\sub\\b",
    "\\bin",
    "deep\\dir\\b",
    "x;y\\app",
    "\u{e9}\\bin",
    "a\\\u{e9}x",
    "a\\\u{e9}y",
    "\\zzz",
    // ASCII の接頭辞で needle が尽き、直後に結合文字が続くキー（`C:\e` + U+0301）。合成で一致が消える。
    "c:\\e",
    "\\a\\e",
];

/// 参照: キーを組み立て、合成（NFC）してから `find` する（近道を入れる前の経路）。
fn reference_path_pos(plan: &super::super::QueryPlan<'_>, key: &str) -> Option<usize> {
    let mut buf = String::new();
    let composed = crate::query::compose_for_path_match(&mut buf, key);
    plan.path_finder.as_ref().unwrap().find(composed.as_bytes())
}

/// **親の照合状態の近道が、キーを組み立てて `find` する参照と、全エントリで位置まで一致する**（#1631）。
///
/// 1 本のカーソルで、needle を替えながら（検索をまたいで状態が残る形）、順・逆順・乱順に走査する。
/// 近道の合間に、同じカーソルで組み立てたキーが現物と一致することも確かめる（近道が親を載せる
/// 動きが、組み立てを乱さないこと）。最後に、別の索引へ同じ needle で移っても一致することを確かめる。
#[test]
fn path_boundary_shortcut_matches_reference_over_fixture() {
    use crate::indexer::normalize_entry_key;
    use crate::search::path_store::{PathCursor, PathStore};
    use crate::search::query_plan::prepare_query_plan;

    let entries = boundary_fixture();
    let keys: Vec<String> = entries
        .iter()
        .map(|e| normalize_entry_key(&e.target_path))
        .collect();
    let n = entries.len();
    let store = PathStore::build(entries);

    let mut scrambled: Vec<usize> = (0..n).collect();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    for i in (1..n).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        scrambled.swap(i, (seed % (i as u64 + 1)) as usize);
    }
    let orders: [(&str, Vec<usize>); 3] = [
        ("順方向", (0..n).collect()),
        ("逆順", (0..n).rev().collect()),
        ("乱順", scrambled),
    ];
    let (mut used, mut matched, mut fell_back) = (0usize, 0usize, 0usize);
    for (label, order) in &orders {
        let mut cursor = PathCursor::new();
        for q in BOUNDARY_QUERIES {
            let plan = prepare_query_plan(q, SearchMode::Substring, &SearchOptions::default())
                .expect("非空クエリ");
            let needle = plan.boundary_needle().expect("区切りを含む needle");
            for &i in order {
                let want = reference_path_pos(&plan, &keys[i]);
                match cursor.boundary_match(&store, i, &needle) {
                    Some(got) => {
                        assert_eq!(got, want, "{label}: q={q:?} の index {i}（{}）", keys[i]);
                        used += 1;
                        matched += usize::from(got.is_some());
                    }
                    None => fell_back += 1,
                }
                assert_eq!(
                    cursor.normalized(&store, i),
                    keys[i],
                    "{label}: q={q:?} の近道の後に組み立てたキーがずれた（index {i}）"
                );
            }
        }
    }
    assert!(
        used > 0 && matched > 0 && fell_back > 0,
        "近道の一致・不一致・戻りのどれかを通っていない（近道 {used} / 一致 {matched} / 戻り {fell_back}）"
    );

    // 別の索引へ、同じ needle（同じ通し番号）のまま移る。状態は索引の差し替えで捨てられる。
    let plan = prepare_query_plan("\\b", SearchMode::Substring, &SearchOptions::default()).unwrap();
    let needle = plan.boundary_needle().unwrap();
    let mut cursor = PathCursor::new();
    for i in 0..n {
        cursor.boundary_match(&store, i, &needle);
    }
    let other = swap_fixture_b();
    let other_keys: Vec<String> = other
        .iter()
        .map(|e| normalize_entry_key(&e.target_path))
        .collect();
    let other_store = PathStore::build(other);
    for (i, key) in other_keys.iter().enumerate() {
        if let Some(got) = cursor.boundary_match(&other_store, i, &needle) {
            assert_eq!(
                got,
                reference_path_pos(&plan, key),
                "索引の差し替え後の index {i}"
            );
        }
    }
}

/// **needle を替えた次の検索は、前の検索の親の照合状態を使わない**（#1631・通し番号による失効）。
///
/// 根の下の部分木だけを歩く。根を読み直すとチェーンごと捨てられ、通し番号を見なくても状態が
/// 消えてしまうので、根に触れずに needle だけを替える。
#[test]
fn path_boundary_state_expires_between_searches() {
    use crate::indexer::normalize_entry_key;
    use crate::search::path_store::{PathCursor, PathStore};
    use crate::search::query_plan::prepare_query_plan;

    let entries = boundary_fixture();
    let keys: Vec<String> = entries
        .iter()
        .map(|e| normalize_entry_key(&e.target_path))
        .collect();
    let subtree: Vec<usize> = (0..keys.len())
        .filter(|&i| keys[i].starts_with("c:\\a\\"))
        .collect();
    let store = PathStore::build(entries);
    let mut cursor = PathCursor::new();
    let (mut used, mut flipped) = (0usize, 0usize);
    for pair in BOUNDARY_QUERIES.windows(2) {
        let mut before = Vec::new();
        for q in pair {
            let plan = prepare_query_plan(q, SearchMode::Substring, &SearchOptions::default())
                .expect("非空クエリ");
            let needle = plan.boundary_needle().expect("区切りを含む needle");
            let mut now = Vec::new();
            for &i in &subtree {
                let got = cursor.boundary_match(&store, i, &needle);
                if let Some(got) = got {
                    assert_eq!(
                        got,
                        reference_path_pos(&plan, &keys[i]),
                        "{pair:?} の {q:?} で index {i}（{}）",
                        keys[i]
                    );
                    used += 1;
                }
                now.push(got.map(|g| g.is_some()));
            }
            flipped += usize::from(!before.is_empty() && before != now);
            before = now;
        }
    }
    assert!(
        used > 0 && flipped > 0,
        "近道を通っていないか、needle を替えても判定が一度も変わらない（近道 {used} / 変化 {flipped}）"
    );
}

/// **名前に区切りを含む段では、近道を使わずにキーを組み立てる経路へ戻る**（#1631）。
///
/// 走査から建てる索引はそのような段を作らないが、列ファイルから組む索引は名前の区切りを検証しない。
#[test]
fn path_boundary_falls_back_on_segments_with_separators() {
    use crate::search::path_store::{PathCursor, PathStore};
    use crate::search::query_plan::prepare_query_plan;

    let entries = entries_from_paths(&[("C:\\", true), ("C:\\a", true), ("C:\\a\\xy.exe", false)]);
    let leaf = entries
        .iter()
        .position(|e| e.target_path == "C:\\a\\xy.exe")
        .unwrap();
    for name in ["x/y", "x\\y"] {
        let store = PathStore::build(entries.clone()).with_name_for_test(leaf, name);
        let mut cursor = PathCursor::new();
        let key = cursor.normalized(&store, leaf).to_owned();
        let plan =
            prepare_query_plan("x\\y", SearchMode::Substring, &SearchOptions::default()).unwrap();
        let want = reference_path_pos(&plan, &key);
        assert_eq!(
            want,
            Some(5),
            "前提: 組み立てたキー {key:?} が needle を含む"
        );
        let needle = plan.boundary_needle().unwrap();
        assert_eq!(
            cursor.boundary_match(&store, leaf, &needle),
            None,
            "名前 {name:?}: 区切りを含む段で近道を使った"
        );
    }
}

/// **検索の結果が、参照で一致するエントリの集合と一致し、参照の位置のスコア順に並ぶ**（#1631）。3 モード。
///
/// needle が区切りを含み、名前は区切りを含まないので、名前では当たらない（`skips_name_match`）。
/// 当たるのはパスマッチだけで、その基準スコアは位置で決まる。同じエンジンで needle を替えて続けて
/// 検索する（スレッドに住むカーソルの状態が、前の検索から残る形）。
#[test]
fn path_boundary_search_matches_reference_in_every_mode() {
    use crate::indexer::normalize_entry_key;
    use crate::search::query_plan::prepare_query_plan;
    use crate::search::scoring::path_match_score;

    let entries = boundary_fixture();
    for mode in [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy] {
        let mut engine = SearchEngine::new(entries.clone());
        for q in BOUNDARY_QUERIES {
            let plan = prepare_query_plan(q, mode, &SearchOptions::default()).unwrap();
            let score_of = |path: &str| {
                reference_path_pos(&plan, &normalize_entry_key(path)).map(path_match_score)
            };
            let mut want: Vec<&str> = entries
                .iter()
                .filter(|e| score_of(&e.target_path).is_some())
                .map(|e| e.target_path.as_str())
                .collect();
            let results = engine.search(q, 1000, &empty_history(), mode);
            let mut got: Vec<&str> = results.iter().map(|r| r.path.as_str()).collect();
            let scores: Vec<i64> = got.iter().map(|p| score_of(p).unwrap_or(0)).collect();
            assert!(
                scores.windows(2).all(|w| w[0] >= w[1]),
                "{mode:?} q={q:?}: 参照のスコア順に並んでいない: {got:?} {scores:?}"
            );
            got.sort_unstable();
            want.sort_unstable();
            assert_eq!(got, want, "{mode:?} q={q:?}");
        }
    }
}

/// **近道で一致した兄弟にも、履歴のブーストが乗る**（#1631・#1450）。フォルダの項目を持つ木にして、
/// 親が needle を含む兄弟（`Found`）と、境界で一致するフォルダ（`Boundary`）を、どちらも近道で決める。
/// 履歴のある方だけが上がり、順位が入れ替わる。
#[test]
fn path_boundary_match_receives_history_boost() {
    let entries = entries_from_paths(&[
        ("C:\\tool", true),
        ("C:\\tool\\editor", true),
        ("C:\\tool\\editor\\app1.exe", false),
        ("C:\\tool\\editor\\app2.exe", false),
        ("C:\\tool\\editorx", true),
    ]);
    let order = |history: &HistoryStore| -> Vec<String> {
        SearchEngine::new(entries.clone())
            .search("tool\\editor", 8, history, SearchMode::Substring)
            .into_iter()
            .map(|r| r.path)
            .collect()
    };
    let plain = order(&empty_history());
    assert_eq!(plain.len(), 4, "近道で当たるはずの 4 件: {plain:?}");

    let mut history = HistoryStore::empty();
    for _ in 0..5 {
        history.record_launch("C:\\tool\\editor\\app2.exe", "");
        history.record_launch("C:\\tool\\editorx", "");
    }
    let boosted = order(&history);
    let rank = |v: &[String], p: &str| v.iter().position(|x| x == p).unwrap();
    // 4 件とも位置 3 で一致して同点になる。履歴が無ければ同点は path の順で並ぶ。
    for (label, lifted, other) in [
        (
            "Found の兄弟",
            "C:\\tool\\editor\\app2.exe",
            "C:\\tool\\editor\\app1.exe",
        ),
        (
            "Boundary のフォルダ",
            "C:\\tool\\editorx",
            "C:\\tool\\editor",
        ),
    ] {
        assert!(
            rank(&plain, lifted) > rank(&plain, other),
            "{label}: 履歴が無いときの前提が崩れた: {plain:?}"
        );
        assert!(
            rank(&boosted, lifted) < rank(&boosted, other),
            "{label}: ブーストが乗っていない: {boosted:?}"
        );
    }
}

/// 親の照合状態の近道が、参照と実インデックスの全件で一致する（**実インデックスが無ければ自動スキップ**）。
/// 走査は製品と同じ昇順で、needle を替えても同じカーソルを使い続ける。
#[test]
fn path_boundary_shortcut_matches_reference_over_real_index() {
    use crate::indexer::normalize_entry_key;
    use crate::search::path_store::{PathCursor, PathStore};
    use crate::search::query_plan::prepare_query_plan;

    let Some(entries) = real_index_entries() else {
        return;
    };
    let keys: Vec<String> = entries
        .iter()
        .map(|e| normalize_entry_key(&e.target_path))
        .collect();
    let store = PathStore::build(entries);
    let mut cursor = PathCursor::new();
    for q in ["\\zzz-no-such-path\\", "c:\\users\\", "\\bin\\"] {
        let plan = prepare_query_plan(q, SearchMode::Substring, &SearchOptions::default()).unwrap();
        let needle = plan.boundary_needle().unwrap();
        let (mut used, mut matched) = (0usize, 0usize);
        for (i, key) in keys.iter().enumerate() {
            if let Some(got) = cursor.boundary_match(&store, i, &needle) {
                assert_eq!(got, reference_path_pos(&plan, key), "q={q:?} の index {i}");
                used += 1;
                matched += usize::from(got.is_some());
            }
        }
        println!(
            "q={q:?}: {} 件中 {used} 件を近道で決め、{matched} 件が一致",
            keys.len()
        );
    }
}

/// 照合オートマトンを全数で試す木（#1635）。根は 2 つで、ドライブ直下（キーが `\` で終わる）と、
/// 前に空白を持つ根（`trim` が要る）。その下に、字母 `a` `B` の 1〜2 文字の段を 3 段まで張る。
/// 各フォルダには、名前と拡張子に分かれる葉を置く。いくつかの親の名前には `/` を入れる
/// （正規化キーでは `\` になる）。非 ASCII の親（出現の直後に結合文字が続く形）も混ぜる。
fn automaton_fixture() -> crate::search::path_store::PathStore {
    use crate::search::path_store::PathStore;

    let words: Vec<String> = all_words(b"aB", 1, 2)
        .into_iter()
        .map(|w| String::from_utf8(w).unwrap())
        .collect();
    let mut paths: Vec<(String, bool)> = Vec::new();
    for root in ["C:\\", " D:\\r"] {
        paths.push((root.to_string(), true));
        let join = |base: &str, seg: &str| {
            let mut path = base.to_string();
            crate::index_tree::push_separator(&mut path);
            path.push_str(seg);
            path
        };
        let mut layer = vec![root.to_string()];
        for _ in 0..3 {
            let mut next = Vec::new();
            for base in &layer {
                for w in &words {
                    let dir = join(base, w);
                    for leaf in ["a.a", "b.B", "ab.b"] {
                        paths.push((join(&dir, leaf), false));
                    }
                    paths.push((dir.clone(), true));
                    next.push(dir);
                }
            }
            layer = next;
        }
    }
    for (p, is_folder) in [
        ("C:\\e\u{301}", true),
        ("C:\\e\u{301}\\a", true),
        ("C:\\e\u{301}\\a\\b.b", false),
        ("C:\\a\\e\u{301}x", true),
        ("C:\\a\\e\u{301}x\\a.a", false),
        // 拡張子を持つ親（索引のフォルダは拡張子を持たないが、型は親をファイルにできる）。
        ("C:\\f.ab", false),
        ("C:\\f.ab\\a.a", false),
    ] {
        paths.push((p.to_string(), is_folder));
    }
    let refs: Vec<(&str, bool)> = paths.iter().map(|(p, f)| (p.as_str(), *f)).collect();
    let entries = entries_from_paths(&refs);
    let index_of = |p: &str| entries.iter().position(|e| e.target_path == p).unwrap();
    let renamed = [
        (index_of("C:\\a"), "a/"),
        (index_of("C:\\B\\a"), "/b"),
        (index_of(" D:\\r\\aB"), "a/B"),
    ];
    let mut store = PathStore::build(entries);
    for (i, name) in renamed {
        store = store.with_name_for_test(i, name);
    }
    store
}

/// **照合オートマトンで求めた近道の位置が、キーを組み立てて合成してから `find` する参照と、木の全件で
/// 一致する**（#1635）。
///
/// needle は字母 `a` `b` `\` の 1〜4 文字で `\` を含むものの全部と、`h` が自己重複するもの
/// （`a\a\b` 形。KMP の DFA の戻り先が誤ると外れる）。参照のキーは [`automaton_fixture`] の
/// `PathStore::normalized_into` で組むので、オートマトンに流すバイトの直し方
/// （`/` → `\`・小文字化）が正規化キーの規則と一致することも、ここで確かめる（根の `trim` は
/// 参照と同じ `own_segment_parts` を通るので、ここでは測れない。現物と照らすのは
/// `key_tail_into_matches_cursor_key_tail`）。
/// 1 本のカーソルで needle を替えながら、順と逆順に走査する。
#[test]
fn path_boundary_automaton_matches_reference_exhaustively() {
    use crate::search::query_plan::prepare_query_plan;

    let store = automaton_fixture();
    let n = store.len();
    let mut keys = vec![String::new(); n];
    for (i, key) in keys.iter_mut().enumerate() {
        store.normalized_into(key, i);
    }
    let mut needles: Vec<String> = all_words(b"ab\\", 1, 4)
        .into_iter()
        .filter(|w| w.contains(&b'\\'))
        .map(|w| String::from_utf8(w).unwrap())
        .collect();
    needles.extend(
        [
            "a\\a\\b",
            "a\\a\\a\\b",
            "ab\\ab\\b",
            "\\a\\a\\",
            "c:\\a",
            "c:\\e",
            "d:\\r\\a",
            "r\\ab\\",
        ]
        .map(String::from),
    );

    let mut cursor = crate::search::path_store::PathCursor::new();
    let (mut used, mut matched, mut fell_back) = (0usize, 0usize, 0usize);
    for (label, order) in [
        ("順方向", (0..n).collect::<Vec<_>>()),
        ("逆順", (0..n).rev().collect()),
    ] {
        for q in &needles {
            let plan = prepare_query_plan(q, SearchMode::Substring, &SearchOptions::default())
                .expect("非空クエリ");
            let needle = plan.boundary_needle().expect("区切りを含む needle");
            for &i in &order {
                match cursor.boundary_match(&store, i, &needle) {
                    Some(got) => {
                        assert_eq!(
                            got,
                            reference_path_pos(&plan, &keys[i]),
                            "{label}: q={q:?} の index {i}（{}）",
                            keys[i]
                        );
                        used += 1;
                        matched += usize::from(got.is_some());
                    }
                    None => fell_back += 1,
                }
            }
        }
    }
    // 母集団が縮んで空振りしていないこと。
    assert!(n > 2_000, "木が小さすぎる（{n} 件）");
    assert!(
        used > 100_000 && matched > 10_000 && fell_back > 0,
        "近道の一致・不一致・戻りのどれかが少なすぎる（近道 {used} / 一致 {matched} / 戻り {fell_back}）"
    );
}

/// **`buf` を遅れて書くカーソルが、近道と組み立てを任意の順で交互に呼んでも、正規化キーとバイト一致する**
/// （#1635）。近道は親の段をチェーンへ積むだけで `buf` には書かない。そのあとの組み立てが、
/// 書いていない段を書き足す。2 つの索引を乱順に行き来し、巻き戻し・根の作り直し・索引の差し替えを混ぜる。
/// 非 ASCII の段を含む fixture を使う（非 ASCII の段は、小文字化でバイト長が変わりうる）。
#[test]
fn path_cursor_materializes_lazily_between_shortcut_and_normalized() {
    use crate::search::path_store::{PathCursor, PathStore};
    use crate::search::query_plan::prepare_query_plan;

    let stores = [
        PathStore::build(boundary_fixture()),
        PathStore::build(cursor_fixture()),
    ];
    let plans: Vec<_> = ["\\b", "a\\", "c:\\a\\b"]
        .iter()
        .map(|q| prepare_query_plan(q, SearchMode::Substring, &SearchOptions::default()).unwrap())
        .collect();
    let mut cursor = PathCursor::new();
    let mut want = String::new();
    let (mut shortcuts, mut builds) = (0usize, 0usize);
    let mut seed = 0xD1B5_4A32_D192_ED03u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut s = 0usize;
    for _ in 0..20_000 {
        let r = next();
        if r % 10 == 0 {
            s = 1 - s;
        }
        let store = &stores[s];
        let i = (r >> 8) as usize % store.len();
        if (r >> 4) % 3 == 0 {
            store.normalized_into(&mut want, i);
            assert_eq!(cursor.normalized(store, i), want, "索引 {s} の index {i}");
            builds += 1;
        } else {
            let plan = &plans[(r >> 16) as usize % plans.len()];
            cursor.boundary_match(store, i, &plan.boundary_needle().unwrap());
            shortcuts += 1;
        }
    }
    assert!(
        shortcuts > 5_000 && builds > 5_000,
        "近道 {shortcuts} / 組み立て {builds}"
    );
}

/// **照合オートマトンを作れない長い needle では近道を使わず、キーを組み立てる経路で同じ結果を返す**
/// （#1635）。上限は `PathAutomaton` の `MAX_NEEDLE_LEN`。上限ちょうどの needle では近道を使い、
/// 1 バイト超える needle では使わないことと、どちらでも同じ葉が当たることを確かめる。
#[test]
fn path_boundary_falls_back_when_needle_is_too_long_for_automaton() {
    use crate::search::path_store::PathAutomaton;
    use crate::search::query_plan::prepare_query_plan;

    for (len, uses_automaton) in [
        (PathAutomaton::MAX_NEEDLE_LEN, true),
        (PathAutomaton::MAX_NEEDLE_LEN + 1, false),
    ] {
        // クエリは `a\` + name なので、name は 2 バイト短い。
        let name = "b".repeat(len - 2);
        let leaf = format!("C:\\a\\{name}.exe");
        let entries = entries_from_paths(&[("C:\\a", true), (leaf.as_str(), false)]);
        let query = format!("a\\{name}");
        assert_eq!(query.len(), len);
        let plan =
            prepare_query_plan(&query, SearchMode::Substring, &SearchOptions::default()).unwrap();
        assert_eq!(
            plan.boundary_needle().is_some(),
            uses_automaton,
            "長さ {len} の needle で近道を使うかが違う"
        );
        let results =
            SearchEngine::new(entries).search(&query, 8, &empty_history(), SearchMode::Substring);
        let got: Vec<&str> = results.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(
            got,
            [leaf.as_str()],
            "長さ {len} の needle で一致しなかった"
        );
    }
}

/// **近道が読むビット（`PathStore` の `plain_segments`）が、全件で、根でなく名前と拡張子がどちらも ASCII で
/// `\` も `/` も含まないことと一致する**（#1647）。ビットが偽陽性を出すと、区切り入りの段や合成（NFC）が当たる段で近道を
/// 使い、一致の位置が変わる。偽陰性は速さだけが落ちる。両向きを、索引を組む口（`build` を通る `adopt`・
/// `with_name_for_test` を通る `from_parts`・`extend_with_roots`）の後で見る。
///
/// fixture は、非 ASCII の名前・非 ASCII の拡張子・非 ASCII の親の下の ASCII の葉（ビットは自分の 1 段だけを見る）・
/// 区切り入りの名前・PATH の根を含み、64 件の語の境界を跨ぐ（根を足すのは、語の途中から）。`build` を通る根には、
/// フルパスが ASCII で区切りを含まないもの（`tool`）も置く——根の 1 段（`table` のフルパス）だけでは偽にならず、
/// `plain_segment_bits` が根を除くことで偽になる形である。
#[test]
fn plain_segment_bits_match_byte_scan() {
    use crate::index_tree::NO_PARENT;
    use crate::search::path_store::PathStore;
    use std::collections::HashMap;

    let mut paths: Vec<(String, bool)> = vec![
        ("C:\\".into(), true),
        ("C:\\a".into(), true),
        ("C:\\日本".into(), true),
        ("tool".into(), true),
        ("C:\\a\\é.txt".into(), false),
        ("C:\\a\\x.tñt".into(), false),
        ("C:\\a\\xy.exe".into(), false),
        ("C:\\日本\\b.exe".into(), false),
    ];
    paths.extend((0..70).map(|k| (format!("C:\\a\\f{k:02}.exe"), false)));
    let borrowed: Vec<(&str, bool)> = paths.iter().map(|(p, f)| (p.as_str(), *f)).collect();
    let entries = entries_from_paths(&borrowed);
    // 参照: パスごとの (名前, 拡張子)。拡張子は末尾の段から名前を除いた残り（フォルダは空）。
    let mut segments: HashMap<String, (String, String)> = entries
        .iter()
        .map(|e| {
            let tail = e.target_path.rsplit('\\').next().unwrap();
            let ext = tail.strip_prefix(e.name.as_str()).unwrap().to_string();
            (e.target_path.clone(), (e.name.clone(), ext))
        })
        .collect();
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii() && b != b'\\' && b != b'/');
    let check = |store: &PathStore, segments: &HashMap<String, (String, String)>, label: &str| {
        assert!(store.len() > 64, "前提: 64 件の語の境界を跨ぐ");
        for i in 0..store.len() {
            let path = store.to_path(i);
            let (name, ext) = &segments[&path];
            assert_eq!(
                store.name_at(i),
                name,
                "前提: 参照の名前が索引と同じ（{path:?}）"
            );
            let want = store.get(i).parent != NO_PARENT && plain(name) && plain(ext);
            assert_eq!(
                store.plain_segment_at(i),
                want,
                "{label}: {path:?}（名前 {name:?}・拡張子 {ext:?}）のビットが違う"
            );
        }
    };

    let store = PathStore::build(entries.clone());
    check(&store, &segments, "build");
    // 区切りを含む名前は、列ファイルから組む口でだけ作れる（`build` の経路は区切りを含む段を作らない）。
    for name in ["x/y", "x\\y"] {
        let leaf = (0..store.len())
            .find(|&i| store.to_path(i) == "C:\\a\\xy.exe")
            .unwrap();
        let renamed = PathStore::build(entries.clone()).with_name_for_test(leaf, name);
        let mut renamed_segments = segments.clone();
        renamed_segments.remove("C:\\a\\xy.exe");
        renamed_segments.insert(
            renamed.to_path(leaf),
            (name.to_string(), ".exe".to_string()),
        );
        check(&renamed, &renamed_segments, "from_parts");
        assert!(
            !renamed.plain_segment_at(leaf),
            "前提: 区切り入りの名前 {name:?} が偽になる"
        );
    }
    // PATH の根を足す（PATH 由来の形: 表示名はファイル名、`target_path` はフルパス）。
    let roots = [
        make_entry("node.exe", "C:\\Program Files\\nodejs\\node.exe"),
        make_entry("git.exe", "C:\\Program Files\\Git\\cmd\\git.exe"),
    ];
    let mut extended = PathStore::build(entries);
    extended.extend_with_roots(&roots);
    for root in &roots {
        segments.insert(root.target_path.clone(), (root.name.clone(), String::new()));
    }
    check(&extended, &segments, "extend_with_roots");
}
