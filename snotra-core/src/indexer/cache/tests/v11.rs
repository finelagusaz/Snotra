//! 列ファイル（v11 から）の読み書き・v10 の cache-miss・旧版の列ファイルの導き直しと書き戻し・kana の書き戻し
//! （#1563・#1593・#1640）。

use super::*;
use crate::history::HistoryStore;
use crate::search::{SearchMode, SearchOptions};

/// 2 つの索引の検索結果が、代表クエリ・全モードで一致することを確かめる。
fn assert_same_results(a: &mut SearchEngine, b: &mut SearchEngine, migemo: bool, what: &str) {
    let history = HistoryStore::empty();
    let options = SearchOptions {
        migemo_enabled: migemo,
        ..SearchOptions::default()
    };
    for q in [
        "fire", "f", "memo", "proj", "c:\\apps", "pw", "doc", "app", "a¥b",
    ] {
        for mode in [SearchMode::Fuzzy, SearchMode::Substring, SearchMode::Prefix] {
            let ra = a.search_with_options(q, 50, &history, mode, options);
            let rb = b.search_with_options(q, 50, &history, mode, options);
            assert_eq!(
                format!("{ra:?}"),
                format!("{rb:?}"),
                "{what}: q={q} mode={mode:?}"
            );
        }
    }
}

fn path_entries() -> Vec<AppEntry> {
    vec![
        AppEntry {
            name: "pwsh".into(),
            target_path: "C:\\Program Files\\PowerShell\\7\\pwsh.exe".into(),
            is_folder: false,
        },
        AppEntry {
            // file name 成分が name と一致する（SameAsLowerName の経路を通す）。
            name: "tools".into(),
            target_path: "C:\\tools".into(),
            is_folder: true,
        },
        AppEntry {
            // 表示名に区切り（`¥`）を持つ。本体に区切りを持つ名前が無いので、末尾が測り直さないと
            // パスクエリ（`a¥b`）が名前の照合を飛ばし、所有で建てた索引と結果がずれる。
            name: "a¥b".into(),
            target_path: "C:\\tools\\a¥b.exe".into(),
            is_folder: false,
        },
    ]
}

/// **v10 は cache-miss であり、ロードは書き戻さない**（#1593。`snotra-core/CLAUDE.md`
/// 「IndexCache バージョン変更チェックリスト」の「直前の版を受け取る側を数え直す」(b)(c)）。派生の列は
/// 大文字小文字を畳まずに書かれており、以前は昇格の書き手を通っていたので、そこへ戻ると旧い意味の列が
/// 現行版として書き戻される。
///
/// **`Write` と `Skip` の両方を渡す。** 旧版の分岐へ誤って落ちれば、`Write` は書き戻してバイト列を変え、
/// `Skip` は読めた扱いにする。
#[test]
fn frozen_v10_is_a_cache_miss_and_is_not_rewritten() {
    let _guard = INDEX_LOCK_TEST_GUARD
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bytes = v10_bytes();
    for upgrade in [LegacyUpgrade::Write, LegacyUpgrade::Skip] {
        let dir = temp_dir("frozen_v10_cache_miss");
        fs::write(dir.join("index.bin"), &bytes).expect("write index.bin");
        assert!(
            load_cache_in_with(&dir, 12345, upgrade, true).is_none(),
            "v10 を読めた扱いにしてはならない（{upgrade:?}）"
        );
        assert_eq!(
            fs::read(dir.join("index.bin")).expect("read back"),
            bytes,
            "v10 の cache-miss のロードで index.bin を書き換えてはならない（{upgrade:?}）"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

/// 解析した 2 つの列ファイルの kana が全件一致することを確かめる（持つかどうかも）。
fn assert_same_kana(a: &colfile::Parsed, b: &colfile::Parsed, what: &str) {
    match (&a.columns.kana, &b.columns.kana) {
        (None, None) => {}
        (Some(ka), Some(kb)) => {
            assert_eq!(ka.len(), kb.len(), "{what}: kana の件数");
            for i in 0..ka.len() {
                assert_eq!(ka.get(i), kb.get(i), "{what}: kana {i}");
            }
        }
        (ka, kb) => panic!(
            "{what}: kana を持つか（期待 {} / 実際 {}）",
            ka.is_some(),
            kb.is_some()
        ),
    }
}

/// 索引を列ファイルへ書いて解析し直す（`Skip` で読んだ索引を、書き戻したファイルと同じ形で比べるため）。
fn reparse(engine: &SearchEngine) -> colfile::Parsed {
    let owned = colfile::write(&engine.columns_ref(), 1_700_000_000, 12345);
    colfile::parse(Arc::new(owned)).expect("書いた列ファイルは検証を通る")
}

/// **凍結した v11 は全走査せずに読み、今の規則で導き直して現行版へ書き戻す**（#1640。版上げの
/// チェックリストの (c)）。`Write` なら書き戻し、`built_at` と `config_hash` を持ち越し、もう一度読むと
/// 現行版で書かない。`Skip` なら書かない。kana は migemo の設定に従う。
///
/// **凍結した v11 は全件 ASCII で、派生の列は今の規則で導いても変わらない。** ゆえにこのテストは導き直しを
/// 外しても緑のままである。旧い意味の列が導き直されることは
/// `stale_derived_columns_are_rederived_from_an_old_column_file` が確かめる。
#[test]
fn frozen_v11_is_rederived_and_written_back() {
    let _guard = INDEX_LOCK_TEST_GUARD
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    for (what, v11) in [("v11", GOLDEN_V11), ("v11（kana あり）", GOLDEN_V11_KANA)] {
        for migemo in [false, true] {
            let what = format!("{what}・migemo = {migemo}");
            let expected = colfile::parse(Arc::new(Backing::owned_from(&golden_bytes(
                golden_fixture(),
                migemo,
            ))))
            .expect("今の規則で書いた列ファイル");

            // Skip: 書かずに、導き直した索引を返す。1 回は `load_cache_in`（製品の入口）経由で読む。
            let dir = temp_dir("frozen_v11_skip");
            fs::write(dir.join("index.bin"), v11).expect("write v11");
            let skipped = if migemo {
                load_cache_in_with(&dir, 12345, LegacyUpgrade::Skip, true)
            } else {
                load_cache_in(&dir, 12345, LegacyUpgrade::Skip)
            }
            .expect("v11 は読める");
            assert_eq!(skipped.version, INDEX_V11, "{what}: 読めた版を報告する");
            assert!(skipped.upgrade_save.is_none(), "{what}: Skip は書かない");
            assert_eq!(
                fs::read(dir.join("index.bin")).unwrap(),
                v11,
                "{what}: Skip は書かない"
            );
            let engine = SearchEngine::from_material(skipped.material, migemo);
            let got = reparse(&engine);
            assert_same_columns_except_kana(&expected, &got, &what);
            assert_same_kana(&expected, &got, &what);
            let _ = fs::remove_dir_all(&dir);

            // Write: 現行版へ書き戻す。
            let dir = temp_dir("frozen_v11_write");
            fs::write(dir.join("index.bin"), v11).expect("write v11");
            let written = load_cache_in_with(&dir, 12345, LegacyUpgrade::Write, migemo)
                .expect("v11 は読める");
            assert_eq!(written.version, INDEX_V11, "{what}: 読めた版を報告する");
            assert!(written.upgrade_save.is_some(), "{what}: Write は書き戻す");
            let parsed = read_v11_in(&dir);
            assert_eq!(
                parsed.built_at, 1_700_000_000,
                "{what}: built_at を持ち越す"
            );
            assert_eq!(parsed.config_hash, 12345, "{what}: config_hash を持ち越す");
            assert_same_columns_except_kana(&expected, &parsed, &what);
            assert_same_kana(&expected, &parsed, &what);
            let again =
                load_cache_in_with(&dir, 12345, LegacyUpgrade::Write, migemo).expect("読める");
            assert_eq!(again.version, INDEX_CACHE_VERSION, "{what}");
            assert!(
                again.upgrade_save.is_none(),
                "{what}: 書き戻した後は、もう書かない"
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }

    // 壊れた v11・走査対象（config_hash）が違う v11 は cache-miss で、ファイルを書き換えない。
    let truncated = &GOLDEN_V11_KANA[..GOLDEN_V11_KANA.len() - 16];
    for (what, bytes, hash) in [
        ("壊れた v11", truncated, 12345),
        ("config_hash の違う v11", GOLDEN_V11_KANA, 54321),
    ] {
        for upgrade in [LegacyUpgrade::Write, LegacyUpgrade::Skip] {
            let dir = temp_dir("frozen_v11_miss");
            fs::write(dir.join("index.bin"), bytes).expect("write v11");
            assert!(
                load_cache_in_with(&dir, hash, upgrade, true).is_none(),
                "{what} は cache-miss（{upgrade:?}）"
            );
            assert_eq!(
                fs::read(dir.join("index.bin")).unwrap(),
                bytes,
                "{what} を書き換えない（{upgrade:?}）"
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

/// 根と非根・ドライブ直下・非 ASCII・NFD・`µ`・全角・大文字の拡張子・名前とファイル名が違うもの・
/// フォルダ・PATH 風のフルパスの根を混ぜる。
fn synthetic_entries() -> Vec<AppEntry> {
    let mut v = Vec::new();
    let mut push = |name: &str, path: &str, is_folder: bool| {
        v.push(AppEntry {
            name: name.to_string(),
            target_path: path.to_string(),
            is_folder,
        });
    };
    push("C:", "C:\\", true);
    push("Projects", "C:\\Projects", true);
    push("app", "C:\\Projects\\app.exe", false);
    push("README", "C:\\Projects\\README", false);
    push("ドキュメント", "C:\\Projects\\ドキュメント", true);
    push("メモ", "C:\\Projects\\ドキュメント\\メモ.txt", false);
    push("Cafe\u{301}", "C:\\Projects\\Cafe\u{301}.md", false);
    push("µTorrent", "C:\\Projects\\µTorrent.lnk", false);
    push("Firefox", "C:\\apps\\firefox.lnk", false);
    push("メモ帳", "C:\\apps\\notepad.lnk", false);
    push("notepad", "C:\\Windows\\System32\\notepad.exe", false);
    for i in 0..300 {
        push(
            &format!("Ｆｉｌｅ {i}"),
            &format!("C:\\Projects\\many\\file{i}.TXT"),
            false,
        );
    }
    v
}

/// 今の規則の索引 A と、旧い規則で書かれた派生の列を持つ v11 のバイト列を返す。
///
/// 旧い規則の列は、同じパスで名前だけを変えたエントリ（B）から導いて作る。B の名前は、A で bit1 が立つ件
/// には区切りを含む接尾辞を付けて落とし、A で bit1 が立たずファイル名を持つ件はファイル名そのものにして
/// 立てる。ファイルには A の表示名・ツリー・表と、B の派生の列（照合用の名前・マスク・kana）と B の bit1 を
/// 書き、版の欄を 11 にする。
fn stale_v11(migemo: bool) -> (colfile::Parsed, Vec<u8>) {
    let mut entries = synthetic_entries();
    sort_entries_canonical(&mut entries);
    let originals = entries.clone();
    let (tree, masks) = derive_columns(entries).into_cached_masks();
    let a = SearchEngine::new_with_cached_masks(tree, masks, migemo);
    let a_cols = a.columns_ref();

    let b_entries: Vec<AppEntry> = originals
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let file = std::path::Path::new(&e.target_path)
                .file_name()
                .and_then(|f| f.to_str());
            let name = match file {
                Some(f) if !a_cols.entries[i].file_name_is_lower_name() => f.to_string(),
                _ => format!("{}\u{a5}old", e.name),
            };
            AppEntry {
                name,
                target_path: e.target_path.clone(),
                is_folder: e.is_folder,
            }
        })
        .collect();
    // B を整列しても添字は A と揃う（整列はパスを先に比べ、パスは A と同じ）。
    let mut sorted = b_entries.clone();
    sort_entries_canonical(&mut sorted);
    assert_eq!(
        sorted.iter().map(|e| &e.target_path).collect::<Vec<_>>(),
        b_entries.iter().map(|e| &e.target_path).collect::<Vec<_>>(),
        "前提: B の並びは A と同じ"
    );
    let b_derived = derive_columns(b_entries);
    let b_same: Vec<bool> = (0..originals.len())
        .map(|i| {
            matches!(
                b_derived.lower_file_names.get(i),
                LowerFileSlot::SameAsLowerName
            )
        })
        .collect();
    let b_kana = migemo.then(|| {
        let (tree, masks) = derive_columns(sorted).into_cached_masks();
        SearchEngine::new_with_cached_masks(tree, masks, true)
    });

    let a_same: Vec<bool> = (0..originals.len())
        .map(|i| a_cols.entries[i].file_name_is_lower_name())
        .collect();
    assert!(
        (0..originals.len()).any(|i| a_same[i] && !b_same[i]),
        "前提: bit1 が A で真・B で偽の件がある"
    );
    assert!(
        (0..originals.len()).any(|i| !a_same[i] && b_same[i]),
        "前提: bit1 が A で偽・B で真の件がある"
    );
    assert!(
        (0..originals.len()).any(|i| a_cols.lower_names.get(i) != b_derived.lower_names.get(i)),
        "前提: 照合用の名前が A と B で食い違う件がある"
    );

    let stale_entries: crate::columns::SegVec<_> = (0..originals.len())
        .map(|i| a_cols.entries[i].with_file_name_is_lower_name(b_same[i]))
        .collect();
    let b_char_masks: crate::columns::SegVec<u64> = b_derived.char_masks.iter().copied().collect();
    let b_fn_masks: crate::columns::SegVec<u64> =
        b_derived.file_name_char_masks.iter().copied().collect();
    let b_kana_cols = b_kana.as_ref().map(SearchEngine::columns_ref);
    let stale = colfile::ColumnsRef {
        entries: &stale_entries,
        names: a_cols.names,
        table: a_cols.table,
        sorted_prefix_len: a_cols.sorted_prefix_len,
        lower_names: &b_derived.lower_names,
        lower_file_names: &b_derived.lower_file_names,
        char_masks: &b_char_masks,
        file_name_char_masks: &b_fn_masks,
        kana: b_kana_cols.as_ref().and_then(|c| c.kana),
    };
    let bytes = colfile::write(&stale, 1_700_000_000, 12345)
        .bytes()
        .to_vec();
    let expected = reparse(&a);
    (
        expected,
        with_version(&bytes, INDEX_CACHE_VERSION, INDEX_V11),
    )
}

/// **旧い規則で書かれた派生の列を持つ v11 を読むと、今の規則で導き直した列になる**（#1640）。照合用の
/// 名前 2 本・マスク 2 本・bit1（立てる向きと落とす向きの両方）・kana を、`Write` で書き戻したファイルと
/// `Skip` で読んだ索引の両方で、今の規則の索引 A と全件比べる。
///
/// A の側も導き直しと同じ `derive_entry_collapsed` を通るので、3 件は手書きの期待値とも比べる。
#[test]
fn stale_derived_columns_are_rederived_from_an_old_column_file() {
    let _guard = INDEX_LOCK_TEST_GUARD
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    for migemo in [false, true] {
        let (expected, v11) = stale_v11(migemo);

        let dir = temp_dir("stale_v11_skip");
        fs::write(dir.join("index.bin"), &v11).expect("write v11");
        let skipped = load_cache_in_with(&dir, 12345, LegacyUpgrade::Skip, migemo).expect("読める");
        let engine = SearchEngine::from_material(skipped.material, migemo);
        let got = reparse(&engine);
        assert_same_columns_except_kana(&expected, &got, &format!("Skip・migemo = {migemo}"));
        assert_same_kana(&expected, &got, &format!("Skip・migemo = {migemo}"));
        let _ = fs::remove_dir_all(&dir);

        let dir = temp_dir("stale_v11_write");
        fs::write(dir.join("index.bin"), &v11).expect("write v11");
        load_cache_in_with(&dir, 12345, LegacyUpgrade::Write, migemo).expect("読める");
        let written = read_v11_in(&dir);
        assert_same_columns_except_kana(&expected, &written, &format!("Write・migemo = {migemo}"));
        assert_same_kana(&expected, &written, &format!("Write・migemo = {migemo}"));
        let _ = fs::remove_dir_all(&dir);

        // 手書きの期待値（導き直しと A が同じ誤りを共有しても、ここは落ちる）。
        let cols = &written.columns;
        let at = |name: &str| {
            (0..cols.names.len())
                .find(|&i| cols.names.get(i) == name)
                .unwrap_or_else(|| panic!("前提: {name} がある"))
        };
        assert_eq!(
            cols.lower_names.get(at("µTorrent")),
            Some("\u{3bc}torrent"),
            "µ（U+00B5）は μ（U+03BC）へ畳む（#1593）"
        );
        assert_eq!(
            cols.lower_file_names.get(at("Ｆｉｌｅ 7")),
            LowerFileSlot::Text("file7.txt"),
            "大文字の拡張子は小文字になる"
        );
        assert!(
            cols.entries[at("Projects")].file_name_is_lower_name(),
            "フォルダ Projects はファイル名が照合用の名前と同じ（bit1 が立つ）"
        );
    }
}

/// **導き直した列の `any_name_has_path_sep` は、導き直した列から測る**（#1640）。旧い列が区切りを含めば
/// `parse` は真と測るが、今の規則の列に区切りが無ければ偽になる（持ち越すと、パスクエリが名前の照合を
/// 飛ばせなくなる）。
#[test]
fn rederived_columns_measure_path_separators_afresh() {
    let (_, v11) = stale_v11(false);
    let parsed = colfile::parse_version(Arc::new(Backing::owned_from(&v11)), INDEX_V11)
        .expect("v11 として解析できる");
    assert!(
        parsed.columns.any_name_has_path_sep,
        "前提: 旧い列は区切りを含む"
    );
    let rederived = rederive_derived_columns(parsed.columns);
    assert!(
        !rederived.any_name_has_path_sep,
        "今の規則の列は区切りを含まない"
    );
}

/// **導き直して読む版の宣言は、解析が受け付ける版の中にある**（#1640）。食い違うと、宣言した版が解析で
/// 落ち、静かに cache-miss になる（次の版上げで直前の版がそうならないことを、ここで固定する）。
#[test]
fn every_rederivable_version_is_accepted_by_the_parser() {
    let base = golden_bytes(golden_fixture(), false);
    let mut seen = 0;
    for version in 0..=INDEX_CACHE_VERSION + 1 {
        let Some(_) = rederive_plan(version) else {
            continue;
        };
        seen += 1;
        let bytes = with_version(&base, INDEX_CACHE_VERSION, version);
        assert!(
            colfile::parse_version(Arc::new(Backing::owned_from(&bytes)), version).is_some(),
            "v{version} は導き直して読む版なのに、解析が受け付けない"
        );
    }
    assert!(seen > 0, "前提: 導き直して読む版がある");
    assert_eq!(
        rederive_plan(INDEX_CACHE_VERSION),
        None,
        "現行版は導き直さない"
    );
    assert_eq!(rederive_plan(INDEX_V11 - 1), None, "v10 は導き直さない");
    assert_eq!(
        rederive_plan(INDEX_V11),
        Some(Rederive {
            names: true,
            kana: true
        })
    );
    assert_eq!(
        rederive_plan(INDEX_V12),
        Some(Rederive {
            names: false,
            kana: true
        })
    );
}

/// **kana の書き戻しは旧版の昇格と同じ扱いである**——migemo が有効で kana の節を持たない現行版の列ファイルを
/// `Write` で読むと kana を足して書き戻し、`Skip` では書かない。
#[test]
fn kana_section_is_written_back_only_on_write() {
    let dir = temp_dir("kana_write_back");
    write_v11_in(&dir, rebuild_fixture_entries(), 7, 1_600_000_000, false);
    assert!(read_v11_in(&dir).columns.kana.is_none());
    let before = fs::read(dir.join("index.bin")).unwrap();

    let skipped = load_cache_in_with(&dir, 7, LegacyUpgrade::Skip, true).expect("読める");
    assert!(skipped.upgrade_save.is_none());
    assert_eq!(
        fs::read(dir.join("index.bin")).unwrap(),
        before,
        "Skip は書かない"
    );

    let off = load_cache_in_with(&dir, 7, LegacyUpgrade::Write, false).expect("読める");
    assert!(
        off.upgrade_save.is_none(),
        "migemo 無効なら kana は要らない"
    );
    assert_eq!(fs::read(dir.join("index.bin")).unwrap(), before);

    let written = load_cache_in_with(&dir, 7, LegacyUpgrade::Write, true).expect("読める");
    assert!(
        written.upgrade_save.is_some(),
        "kana の書き戻しは昇格の書き手を通る"
    );
    assert_eq!(written.version, INDEX_CACHE_VERSION);
    let parsed = read_v11_in(&dir);
    assert!(parsed.columns.kana.is_some(), "kana の節が書かれている");
    assert_eq!(
        parsed.built_at, 1_600_000_000,
        "書き戻しは built_at を持ち越す"
    );

    // 書き戻した後は、もう書かない。
    let again = load_cache_in_with(&dir, 7, LegacyUpgrade::Write, true).expect("読める");
    assert!(again.upgrade_save.is_none());
    let _ = fs::remove_dir_all(&dir);
}

/// **自プロセスがマップしている `index.bin` を置き換えられる**（受け入れ条件 7）。古いマップは
/// 古い中身を読み続ける。
#[test]
fn saving_while_the_index_is_mapped_replaces_the_file() {
    let _guard = INDEX_LOCK_TEST_GUARD
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("save_while_mapped");
    let mappable = mappable_dir(&dir);
    let (first, saved) =
        save_cache_sorted_in(&dir, rebuild_fixture_entries(), 7, BuiltAt::Scanned, false);
    assert!(saved);
    let mut old = SearchEngine::from_material(first, false);
    let before = old.materialize();
    if mappable {
        assert!(
            old.columns_ref().entries.is_mapped(),
            "保存した索引が index.bin のマップを指していない（この検査の前提が立たない）"
        );
    }

    let mut more = rebuild_fixture_entries();
    more.push(AppEntry {
        name: "Zed".into(),
        target_path: "C:\\zed.exe".into(),
        is_folder: false,
    });
    let (second, saved) = save_cache_sorted_in(&dir, more, 7, BuiltAt::Scanned, false);
    assert!(saved, "マップしたままでも保存できる");
    assert_eq!(second.len(), before.len() + 1);
    assert_eq!(read_v11_in(&dir).columns.entries.len(), before.len() + 1);

    assert_eq!(
        old.materialize().len(),
        before.len(),
        "古いマップは古い中身のまま"
    );
    let history = HistoryStore::empty();
    let _ = old.search_with_options(
        "fire",
        10,
        &history,
        SearchMode::Fuzzy,
        SearchOptions::default(),
    );
    let _ = fs::remove_dir_all(&dir);
}

/// **マップした `index.bin` へは他のハンドルが書き込みで開けない**（中身が変わらない根拠・
/// `crate::font_file::map_shared` の `SAFETY`）。
#[cfg(windows)]
#[test]
fn a_mapped_index_rejects_other_writers() {
    let dir = temp_dir("mapped_rejects_writers");
    // **マップできる場所かは、別のファイルで先に測る**——`index.bin` そのもので測ると、書き込みの
    // ハンドルを開いた後では共有違反で開けず、判定が「マップできない」へ落ちて assert を飛ばす。
    let mappable = mappable_dir(&dir);
    let (material, _) =
        save_cache_sorted_in(&dir, rebuild_fixture_entries(), 7, BuiltAt::Scanned, false);
    let engine = SearchEngine::from_material(material, false);
    // temp がローカルの固定ドライブでない環境では読み写しへ落ちるので、その場合は何も言わない。
    if mappable {
        assert!(
            engine.columns_ref().entries.is_mapped(),
            "保存した索引が index.bin のマップを指していない（読み写しへ落ちた）"
        );
        let opened = fs::OpenOptions::new()
            .write(true)
            .open(dir.join("index.bin"));
        assert!(
            opened.is_err(),
            "マップ中の index.bin を書き込みで開けてしまった"
        );
    }
    drop(engine);
    let _ = fs::remove_dir_all(&dir);
}

/// `dir` がメモリマップできる場所か（別のファイルで測る・`crate::font_file::map_shared`）。
fn mappable_dir(dir: &Path) -> bool {
    let probe = dir.join("probe.bin");
    fs::write(&probe, b"x").expect("write probe");
    let mapped = Backing::open(&probe).is_some_and(|b| b.is_mapped());
    let _ = fs::remove_file(&probe);
    mapped
}

/// **列ファイルが持つ kana はそのまま使う**（起動のたびに建て直さない・`engine_build` の 0 ms の根拠）。
/// migemo 有効の索引の本体は kana の列を含み、無効の索引より大きい。kana を建て直す退行では、
/// kana が所有の末尾へ移り、本体の大きさが無効の索引と同じになる。
#[test]
fn kana_in_the_file_is_used_as_is() {
    let dir = temp_dir("kana_used_as_is");
    write_v11_in(&dir, rebuild_fixture_entries(), 7, 0, true);
    let body = |migemo| {
        let material = load_cached_material_in(&dir, 7).expect("読める");
        SearchEngine::from_material(material, migemo)
            .column_file_bytes()
            .0
    };
    assert!(
        body(true) > body(false),
        "ファイルの kana を使わず建て直した"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// 壊れた v11 は cache-miss（`None`）として扱い、panic しない（壊れ方の網羅は `colfile` のテスト）。
#[test]
fn a_broken_v11_is_a_cache_miss() {
    let dir = temp_dir("broken_v11");
    write_v11_in(&dir, rebuild_fixture_entries(), 7, 0, true);
    let mut bytes = fs::read(dir.join("index.bin")).unwrap();
    let n = bytes.len();
    bytes.truncate(n - 3);
    fs::write(dir.join("index.bin"), &bytes).unwrap();
    assert!(load_cache_in(&dir, 7, LegacyUpgrade::Write).is_none());
    assert!(load_cached_material_in(&dir, 7).is_none());
    let _ = fs::remove_dir_all(&dir);
}

/// **列ファイルの本体＋PATH の末尾の索引は、全件を所有で建てた索引と同じ結果を返す**
/// （kana の節の有無 × migemo の 4 通り・受け入れ条件 4）。
#[test]
fn mapped_index_with_path_tail_matches_an_owned_build() {
    for kana_in_file in [false, true] {
        for migemo in [false, true] {
            let dir = temp_dir("mapped_tail_matches_owned");
            write_v11_in(&dir, rebuild_fixture_entries(), 7, 0, kana_in_file);
            let mut prepared = load_cached_material_in(&dir, 7).expect("読める");
            assert!(prepared.is_prepared());
            prepared.extend_with_path_entries(path_entries());

            let mut all = rebuild_fixture_entries();
            sort_entries_canonical(&mut all);
            // 所有の側はツリーから導く（列ファイルの読みとも、その追記とも別の導出）。
            let mut owned = IndexMaterial::from_tree(IndexTree::build(all));
            owned.extend_with_path_entries(path_entries());

            let mut a = SearchEngine::from_material(prepared, migemo);
            let mut b = SearchEngine::from_material(owned, migemo);
            assert_same_results(
                &mut a,
                &mut b,
                migemo,
                &format!("kana_in_file={kana_in_file} migemo={migemo}"),
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

/// golden bytes を作る（golden の fixture の原文から製品の導出で組む）。
fn golden_bytes(mut entries: Vec<AppEntry>, kana: bool) -> Vec<u8> {
    sort_entries_canonical(&mut entries);
    let (tree, masks) = derive_columns(entries).into_cached_masks();
    let engine = SearchEngine::new_with_cached_masks(tree, masks, kana);
    colfile::write(&engine.columns_ref(), 1_700_000_000, 12345)
        .bytes()
        .to_vec()
}

/// kana ありの golden の fixture。golden の fixture は全件 ASCII で、kana の連結バイト列が長さ 0 に
/// なる（#1658）。空でない kana の符号化を凍結するために、カタカナの名前を 1 件足す。
fn golden_kana_fixture() -> Vec<AppEntry> {
    let mut entries = golden_fixture();
    entries.push(AppEntry {
        name: "メモ".to_string(),
        target_path: "C:\\docs\\メモ.txt".to_string(),
        is_folder: false,
    });
    entries
}

/// **列ファイルの線上表現の凍結**（`snotra-core/CLAUDE.md`「IndexCache バージョン変更チェックリスト」の golden bytes の項）。
///
/// kana の節を持つ版と持たない版の 2 つを固定する——省略できる節の符号化（長さ 0 の列）が動いても、
/// 片方しか凍結していなければ気づかない。golden は新コードの出力であり、forward-stability しか示さない
/// ので、旧形式の扱いは `frozen_v10_is_a_cache_miss_and_is_not_rewritten`・
/// `frozen_v11_is_rederived_and_written_back`・`frozen_v12_is_read_with_its_kana_rebuilt` が別に持つ。
#[test]
fn v11_on_disk_format_is_stable() {
    // kana の節を持たない形は、v11 から線上表現が変わっていない（v12 は派生の列の意味だけを変えた・
    // #1593。v13 で廃止した kana のマスクの列は、kana を持たない形ではもとから長さ 0）。凍結 v11 との
    // 差は版のバイトだけである。
    assert_eq!(
        golden_bytes(golden_fixture(), false),
        with_version(GOLDEN_V11, INDEX_V11, INDEX_CACHE_VERSION),
        "列ファイルの線上表現が変わった。意図的なら INDEX_CACHE_VERSION を上げ、golden を更新すること"
    );
    // kana の節を持つ形は v13 で変わった（ASCII の名前の kana が空になり、kana のマスクの列を廃止・#1658）。
    assert_eq!(
        golden_bytes(golden_kana_fixture(), true),
        GOLDEN_V13_KANA,
        "列ファイル（kana あり）の線上表現が変わった"
    );
    for (bytes, kana) in [
        (
            with_version(GOLDEN_V11, INDEX_V11, INDEX_CACHE_VERSION),
            false,
        ),
        (GOLDEN_V13_KANA.to_vec(), true),
    ] {
        let parsed = colfile::parse(Arc::new(Backing::owned_from(&bytes)))
            .expect("凍結した列ファイルが読める");
        assert_eq!(parsed.columns.kana.is_some(), kana);
        assert_eq!(parsed.built_at, 1_700_000_000);
        assert_eq!(parsed.config_hash, 12345);
    }
    // v12 の kana ありを版の欄だけ現行にしても読まない（廃止した列に中身がある）。
    assert!(
        colfile::parse(Arc::new(Backing::owned_from(&with_version(
            GOLDEN_V11_KANA,
            INDEX_V11,
            INDEX_CACHE_VERSION,
        ))))
        .is_none(),
        "廃止した列に中身がある現行版を読んではならない"
    );
}

/// golden の撮り直し用（`--ignored --nocapture` で打ち、出力を `GOLDEN_V13_KANA` へ貼る）。
#[test]
#[ignore = "golden を撮り直すときだけ打つ"]
fn print_golden_v13_kana() {
    let bytes = golden_bytes(golden_kana_fixture(), true);
    for line in bytes.chunks(16) {
        let row: Vec<String> = line.iter().map(|b| format!("0x{b:02x},")).collect();
        println!("    {}", row.join(" "));
    }
}

/// v13 の golden（kana の節あり）。`golden_bytes(golden_kana_fixture(), true)` の出力を凍結した。
const GOLDEN_V13_KANA: &[u8] = &[
    0x49, 0x4e, 0x44, 0x58, 0x0d, 0x00, 0x00, 0x00, 0x80, 0xe2, 0xcf, 0xaa, 0x06, 0x00, 0x00, 0x00,
    0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x40, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x58, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x98, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xa8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xc0, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xc8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xe8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x08, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x10, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x38, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x60, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x68, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x80, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x80, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x37, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x50, 0x72, 0x6f, 0x6a, 0x65, 0x63, 0x74, 0x73, 0x61, 0x70, 0x70, 0x46, 0x69, 0x72, 0x65, 0x66,
    0x6f, 0x78, 0x64, 0x6f, 0x63, 0x73, 0xe3, 0x83, 0xa1, 0xe3, 0x83, 0xa2, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0b, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00,
    0x16, 0x00, 0x00, 0x00, 0x1c, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x03, 0x00, 0x00, 0x00,
    0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0xff, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
    0x05, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x70, 0x72, 0x6f, 0x6a, 0x65, 0x63, 0x74, 0x73,
    0x66, 0x69, 0x72, 0x65, 0x66, 0x6f, 0x78, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00,
    0x08, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00,
    0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x61, 0x70, 0x70, 0x2e, 0x65, 0x78, 0x65, 0x66,
    0x69, 0x72, 0x65, 0x66, 0x6f, 0x78, 0x2e, 0x6c, 0x6e, 0x6b, 0xe3, 0x83, 0xa1, 0xe3, 0x83, 0xa2,
    0x2e, 0x74, 0x78, 0x74, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x07, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x1c, 0x00, 0x00, 0x00,
    0x16, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x14, 0xc2, 0x0e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x41, 0x82, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x40, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x14, 0xc2, 0x0e, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x11, 0x80, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30, 0x6d, 0x82, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x0c, 0x40, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xe3, 0x82, 0x81, 0xe3, 0x82, 0x82, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00,
    0xb9, 0x60, 0x06, 0x00, 0x04, 0x2e, 0x65, 0x78, 0x65, 0x04, 0x2e, 0x74, 0x78, 0x74, 0x0b, 0x43,
    0x3a, 0x5c, 0x50, 0x72, 0x6f, 0x6a, 0x65, 0x63, 0x74, 0x73, 0x13, 0x43, 0x3a, 0x5c, 0x61, 0x70,
    0x70, 0x73, 0x5c, 0x66, 0x69, 0x72, 0x65, 0x66, 0x6f, 0x78, 0x2e, 0x6c, 0x6e, 0x6b, 0x07, 0x43,
    0x3a, 0x5c, 0x64, 0x6f, 0x63, 0x73, 0x05,
];

/// **内訳の計測コードは、製品が読まなくなった v11 も読む**（版上げのチェックリストの「直前の版を受け取る側を数え直す」(a)）。
#[test]
fn breakdown_still_reads_the_frozen_v11() {
    let dir = temp_dir("breakdown_frozen_v11");
    fs::write(dir.join("index.bin"), GOLDEN_V11).expect("write v11");
    let b = cache_byte_breakdown_in(&dir).expect("計測コードは v11 を読めること");
    assert_eq!(b.version, INDEX_V11);
    assert_eq!(b.residual, 0);
    let _ = fs::remove_dir_all(&dir);
}

/// **内訳の計測コードは、直前の版 v12 も読む**（版上げのチェックリストの「直前の版を受け取る側を数え直す」(a)）。
#[test]
fn breakdown_reads_the_frozen_v12() {
    let dir = temp_dir("breakdown_frozen_v12");
    fs::write(dir.join("index.bin"), frozen_v12_kana()).expect("write v12");
    let b = cache_byte_breakdown_in(&dir).expect("計測コードは v12 を読めること");
    assert_eq!(b.version, INDEX_V12);
    assert_eq!(b.residual, 0);
    let _ = fs::remove_dir_all(&dir);
}

/// 凍結した v12（kana あり）。v12 は線上表現が v11 と同じなので、凍結した v11 の版の欄を差し替える。
/// kana は旧い規則（ASCII の名前にも kana を持つ）で書かれ、廃止した kana のマスクの列も持つ。
fn frozen_v12_kana() -> Vec<u8> {
    with_version(GOLDEN_V11_KANA, INDEX_V11, INDEX_V12)
}

/// 解析した 2 つの列ファイルの、kana 以外の列が全件一致することを確かめる。
fn assert_same_columns_except_kana(a: &colfile::Parsed, b: &colfile::Parsed, what: &str) {
    let (a, b) = (&a.columns, &b.columns);
    let n = a.entries.len();
    assert_eq!(b.entries.len(), n, "{what}: 件数");
    assert_eq!(a.table, b.table, "{what}: 拡張子の表");
    assert_eq!(
        a.sorted_prefix_len, b.sorted_prefix_len,
        "{what}: 整列済みの範囲"
    );
    for i in 0..n {
        assert_eq!(a.names.get(i), b.names.get(i), "{what}: 表示名 {i}");
        let (ea, eb) = (&a.entries[i], &b.entries[i]);
        assert_eq!(
            (ea.parent, ea.aux, ea.flags),
            (eb.parent, eb.aux, eb.flags),
            "{what}: ツリー {i}"
        );
        assert_eq!(
            a.lower_names.get(i),
            b.lower_names.get(i),
            "{what}: 照合用の名前 {i}"
        );
        assert_eq!(
            a.lower_file_names.get(i),
            b.lower_file_names.get(i),
            "{what}: 照合用のファイル名 {i}"
        );
        assert_eq!(a.char_masks[i], b.char_masks[i], "{what}: マスク {i}");
        assert_eq!(
            a.file_name_char_masks[i], b.file_name_char_masks[i],
            "{what}: ファイル名のマスク {i}"
        );
    }
}

/// 列ファイルの目次を読み、列ごとのバイト列を返す（形の正本は `colfile` の `//!`）。
fn column_slices(bytes: &[u8]) -> Vec<&[u8]> {
    let (_, rest) = postcard::take_from_bytes::<u64>(&bytes[8..]).expect("built_at");
    let toc_start = (bytes.len() - rest.len()).next_multiple_of(8) + 16;
    let u64_at = |p: usize| u64::from_le_bytes(bytes[p..p + 8].try_into().unwrap()) as usize;
    let count = u64_at(toc_start - 8);
    (0..count)
        .map(|c| {
            let (pos, len) = (u64_at(toc_start + c * 16), u64_at(toc_start + c * 16 + 8));
            &bytes[pos..pos + len]
        })
        .collect()
}

/// 2 つの列ファイルの、kana の列（連結バイト列・オフセット・廃止したマスクの位置）を除く列が、
/// バイト列として一致することを確かめる。メタの節（config_hash など）も比べる。
fn assert_same_column_bytes_except_kana(a: &[u8], b: &[u8], what: &str) {
    let (ca, cb) = (column_slices(a), column_slices(b));
    assert_eq!(ca.len(), cb.len(), "{what}: 列の数");
    let kana = ca.len() - 4..ca.len() - 1;
    for (c, (x, y)) in ca.iter().zip(&cb).enumerate() {
        if !kana.contains(&c) {
            assert_eq!(x, y, "{what}: 列 {c} のバイト列が変わった");
        }
    }
    assert_eq!(cb[ca.len() - 2].len(), 0, "{what}: 廃止した列は長さ 0");
}

/// **v12 は全走査せずに読み、kana だけを新しい規則で建て直す**（#1658。版上げのチェックリストの (c)）。
/// `Write` なら migemo の有無によらず現行版へ書き戻し、`Skip` なら書かない。書き戻した現行版の kana
/// 以外の列は v12 と一致し、もう一度読んでも書き戻さない。
#[test]
fn frozen_v12_is_read_with_its_kana_rebuilt() {
    let _guard = INDEX_LOCK_TEST_GUARD
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let v12 = frozen_v12_kana();
    let v12_parsed = colfile::parse_version(Arc::new(Backing::owned_from(&v12)), INDEX_V12)
        .expect("凍結した v12 を v12 として解析できる");
    let old_kana = v12_parsed
        .columns
        .kana
        .as_ref()
        .expect("前提: v12 は kana を持つ");
    let firefox = (0..old_kana.len())
        .find(|&i| v12_parsed.columns.names.get(i) == "Firefox")
        .expect("前提: Firefox がある");
    assert!(
        !old_kana.get(firefox).is_empty(),
        "前提: v12 は ASCII の名前にも kana を持つ"
    );

    // Skip: 書かずに、新しい規則の kana で組む。
    let dir = temp_dir("frozen_v12_skip");
    fs::write(dir.join("index.bin"), &v12).expect("write v12");
    let skipped = load_cache_in_with(&dir, 12345, LegacyUpgrade::Skip, true).expect("v12 は読める");
    assert_eq!(skipped.version, INDEX_V12);
    assert!(skipped.upgrade_save.is_none(), "Skip は書かない");
    assert_eq!(
        fs::read(dir.join("index.bin")).unwrap(),
        v12,
        "Skip は書かない"
    );
    let engine = SearchEngine::from_material(skipped.material, true);
    let cols = engine.columns_ref();
    let kana = cols.kana.expect("migemo 有効なら kana を持つ");
    assert_eq!(kana.len(), engine.len(), "kana は全件ぶん");
    for i in 0..engine.len() {
        assert!(
            kana.get(i).is_empty(),
            "{}: 旧い kana が残っている",
            cols.names.get(i)
        );
    }
    let _ = fs::remove_dir_all(&dir);

    for migemo in [true, false] {
        let dir = temp_dir("frozen_v12_write");
        fs::write(dir.join("index.bin"), &v12).expect("write v12");
        let written =
            load_cache_in_with(&dir, 12345, LegacyUpgrade::Write, migemo).expect("v12 は読める");
        assert_eq!(
            written.version, INDEX_V12,
            "読めた版を報告する（migemo = {migemo}）"
        );
        assert!(
            written.upgrade_save.is_some(),
            "Write は書き戻す（migemo = {migemo}）"
        );
        let parsed = read_v11_in(&dir);
        assert_eq!(
            parsed.built_at, 1_700_000_000,
            "書き戻しは built_at を持ち越す"
        );
        assert_eq!(parsed.config_hash, 12345);
        assert_same_columns_except_kana(&v12_parsed, &parsed, &format!("migemo = {migemo}"));
        assert_same_column_bytes_except_kana(
            &v12,
            &fs::read(dir.join("index.bin")).unwrap(),
            &format!("migemo = {migemo}"),
        );
        match &parsed.columns.kana {
            Some(kana) => {
                assert!(migemo, "migemo 無効なら kana の節を書かない");
                for i in 0..kana.len() {
                    let name = parsed.columns.names.get(i);
                    assert_eq!(
                        kana.get(i).is_empty(),
                        name.is_ascii(),
                        "{name}: kana は ASCII の名前でだけ空"
                    );
                }
            }
            None => assert!(!migemo, "migemo 有効なら kana の節を書く"),
        }
        let again = load_cache_in_with(&dir, 12345, LegacyUpgrade::Write, migemo).expect("読める");
        assert_eq!(again.version, INDEX_CACHE_VERSION);
        assert!(
            again.upgrade_save.is_none(),
            "書き戻した後は、もう書かない（migemo = {migemo}）"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    // 壊れた v12 は cache-miss で、ファイルを書き換えない。
    let truncated = &v12[..v12.len() - 16];
    for upgrade in [LegacyUpgrade::Write, LegacyUpgrade::Skip] {
        let dir = temp_dir("frozen_v12_truncated");
        fs::write(dir.join("index.bin"), truncated).expect("write v12");
        assert!(load_cache_in_with(&dir, 12345, upgrade, true).is_none());
        assert_eq!(fs::read(dir.join("index.bin")).unwrap(), truncated);
        let _ = fs::remove_dir_all(&dir);
    }

    // 走査対象（config_hash）が違う v12 は cache-miss で、今の hash を付けて書き戻さない。
    for upgrade in [LegacyUpgrade::Write, LegacyUpgrade::Skip] {
        let dir = temp_dir("frozen_v12_other_hash");
        fs::write(dir.join("index.bin"), &v12).expect("write v12");
        assert!(load_cache_in_with(&dir, 54321, upgrade, true).is_none());
        assert_eq!(fs::read(dir.join("index.bin")).unwrap(), v12);
        let _ = fs::remove_dir_all(&dir);
    }
}

/// **全件 ASCII で migemo 有効の索引は、kana の節を持つと読まれる**（#1658）。kana の連結バイト列は
/// 長さ 0 になるが、オフセットの列は長さ 0 でないので「持たない」とは読まれず、起動のたびに kana を
/// 足して書き戻すことはない。
#[test]
fn all_ascii_index_with_kana_is_not_read_as_lacking_kana() {
    let _guard = INDEX_LOCK_TEST_GUARD
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("all_ascii_kana");
    write_v11_in(&dir, golden_fixture(), 7, 0, true);
    let parsed = read_v11_in(&dir);
    let kana = parsed
        .columns
        .kana
        .as_ref()
        .expect("kana の節を持つと読まれる");
    assert!(
        (0..kana.len()).all(|i| kana.get(i).is_empty()),
        "前提: 全件 ASCII"
    );
    let loaded = load_cache_in_with(&dir, 7, LegacyUpgrade::Write, true).expect("読める");
    assert!(loaded.upgrade_save.is_none(), "kana を足して書き戻さない");
    let _ = fs::remove_dir_all(&dir);
}

/// **内訳の計測コードは v11 を目次から数え、残余が 0 になる**（帰属の検算）。
#[test]
fn breakdown_reads_v11_with_zero_residual() {
    for kana in [false, true] {
        let dir = temp_dir("breakdown_v11");
        write_v11_in(&dir, rebuild_fixture_entries(), 7, 0, kana);
        let b = cache_byte_breakdown_in(&dir).expect("計測コードは v11 を読めること");
        assert_eq!(b.version, INDEX_CACHE_VERSION);
        assert_eq!(
            b.residual, 0,
            "列ファイルの帰属が誤っている（kana = {kana}）"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

/// v11 の golden（kana の節なし）。`golden_v11_bytes(false)` の出力を凍結した。
pub(super) const GOLDEN_V11: &[u8] = &[
    0x49, 0x4e, 0x44, 0x58, 0x0b, 0x00, 0x00, 0x00, 0x80, 0xe2, 0xcf, 0xaa, 0x06, 0x00, 0x00, 0x00,
    0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x16, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x38, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x50, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x90, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xa8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xb0, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xc8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xe0, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xe8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xf0, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x10, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x32, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x50, 0x72, 0x6f, 0x6a, 0x65, 0x63, 0x74, 0x73, 0x61, 0x70, 0x70, 0x46, 0x69, 0x72, 0x65, 0x66,
    0x6f, 0x78, 0x64, 0x6f, 0x63, 0x73, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00,
    0x0b, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x16, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0xff, 0x02, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x03, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    0x70, 0x72, 0x6f, 0x6a, 0x65, 0x63, 0x74, 0x73, 0x66, 0x69, 0x72, 0x65, 0x66, 0x6f, 0x78, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00,
    0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x61, 0x70, 0x70, 0x2e, 0x65, 0x78, 0x65, 0x66, 0x69, 0x72, 0x65, 0x66, 0x6f, 0x78, 0x2e, 0x6c,
    0x6e, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x07, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x14, 0xc2, 0x0e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x41, 0x82, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x40, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x14, 0xc2, 0x0e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11, 0x80, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x6d, 0x82, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x40, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xb9, 0x60, 0x05, 0x00, 0x04, 0x2e, 0x65, 0x78, 0x65, 0x0b, 0x43, 0x3a, 0x5c, 0x50, 0x72, 0x6f,
    0x6a, 0x65, 0x63, 0x74, 0x73, 0x13, 0x43, 0x3a, 0x5c, 0x61, 0x70, 0x70, 0x73, 0x5c, 0x66, 0x69,
    0x72, 0x65, 0x66, 0x6f, 0x78, 0x2e, 0x6c, 0x6e, 0x6b, 0x07, 0x43, 0x3a, 0x5c, 0x64, 0x6f, 0x63,
    0x73, 0x04,
];

/// v11 の golden（kana の節あり）。`golden_v11_bytes(true)` の出力を凍結した。
const GOLDEN_V11_KANA: &[u8] = &[
    0x49, 0x4e, 0x44, 0x58, 0x0b, 0x00, 0x00, 0x00, 0x80, 0xe2, 0xcf, 0xaa, 0x06, 0x00, 0x00, 0x00,
    0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x16, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x38, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x50, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x90, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xa8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xb0, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xc8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xe0, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xe8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xf0, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x10, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x27, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x58, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x70, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x90, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x32, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x50, 0x72, 0x6f, 0x6a, 0x65, 0x63, 0x74, 0x73, 0x61, 0x70, 0x70, 0x46, 0x69, 0x72, 0x65, 0x66,
    0x6f, 0x78, 0x64, 0x6f, 0x63, 0x73, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00,
    0x0b, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x16, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0xff, 0x02, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x03, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    0x70, 0x72, 0x6f, 0x6a, 0x65, 0x63, 0x74, 0x73, 0x66, 0x69, 0x72, 0x65, 0x66, 0x6f, 0x78, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00,
    0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x61, 0x70, 0x70, 0x2e, 0x65, 0x78, 0x65, 0x66, 0x69, 0x72, 0x65, 0x66, 0x6f, 0x78, 0x2e, 0x6c,
    0x6e, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x07, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x14, 0xc2, 0x0e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x41, 0x82, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x40, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x14, 0xc2, 0x0e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11, 0x80, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x30, 0x6d, 0x82, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x40, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x70, 0xe3, 0x82, 0x8d, 0xe3, 0x81, 0x98, 0xe3, 0x81, 0x87, 0x63, 0x74, 0x73, 0xe3, 0x81, 0x82,
    0x70, 0x70, 0xe3, 0x81, 0xb5, 0xe3, 0x81, 0x83, 0xe3, 0x82, 0x8c, 0xe3, 0x81, 0xb5, 0xe3, 0x81,
    0x89, 0x78, 0xe3, 0x81, 0xa9, 0x63, 0x73, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00,
    0x12, 0x00, 0x00, 0x00, 0x22, 0x00, 0x00, 0x00, 0x27, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x80, 0x20, 0x00, 0x01, 0x08, 0x00, 0x19, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x08, 0x12, 0x00, 0x00, 0x00, 0x00, 0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x08, 0x02, 0x08, 0x00,
    0xb9, 0x60, 0x05, 0x00, 0x04, 0x2e, 0x65, 0x78, 0x65, 0x0b, 0x43, 0x3a, 0x5c, 0x50, 0x72, 0x6f,
    0x6a, 0x65, 0x63, 0x74, 0x73, 0x13, 0x43, 0x3a, 0x5c, 0x61, 0x70, 0x70, 0x73, 0x5c, 0x66, 0x69,
    0x72, 0x65, 0x66, 0x6f, 0x78, 0x2e, 0x6c, 0x6e, 0x6b, 0x07, 0x43, 0x3a, 0x5c, 0x64, 0x6f, 0x63,
    0x73, 0x04,
];
