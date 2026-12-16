//! 列ファイルの往復と、壊れた列ごとの検証（#1563）。
//!
//! fixture は [`VALIDATE_CHUNK`] を跨ぐ件数にする（並列検証の塊の境界の両側を通すため）。

use super::*;
use crate::index_tree::CHAIN_CAP;
use crate::indexer::AppEntry;
use crate::search::SearchEngine;

/// 塊を 2 つ以上作る件数の fixture。フォルダの入れ子・多バイトの名前・拡張子を混ぜる。
fn fixture_entries() -> Vec<AppEntry> {
    let n = VALIDATE_CHUNK + VALIDATE_CHUNK / 2;
    let mut out = Vec::with_capacity(n);
    out.push(AppEntry {
        name: "Root".into(),
        target_path: "C:\\Root".into(),
        is_folder: true,
    });
    for i in 1..n {
        let (name, path, is_folder) = if i % 3 == 0 {
            let name = format!("フォルダ{i:05}");
            (name.clone(), format!("C:\\Root\\{name}"), true)
        } else {
            let name = format!("App{i:05}");
            (name.clone(), format!("C:\\Root\\{name}.exe"), false)
        };
        out.push(AppEntry {
            name,
            target_path: path,
            is_folder,
        });
    }
    out
}

fn engine(migemo: bool) -> SearchEngine {
    SearchEngine::new_with_migemo(fixture_entries(), migemo)
}

fn write_engine(e: &SearchEngine) -> Vec<u8> {
    write(&e.columns_ref(), 1234, 99).bytes().to_vec()
}

fn parse_bytes(bytes: &[u8]) -> Option<Parsed> {
    parse(Arc::new(Backing::owned_from(bytes)))
}

fn toc(bytes: &[u8]) -> Vec<(usize, usize)> {
    header_layout(bytes).expect("目次が読める").0
}

/// **本体と末尾の両方を持つ列を、本体 → 末尾の順に書く**（#1567）。列ファイルの形の索引へ PATH の末尾を
/// 足した形（ビット列とメタの節を除く列が本体と末尾の 2 片を持つ）を書いて読み直し、要素を添字ごとに
/// 元と比べる。下の fixpoint の入力は本体だけの形なので、2 片の順の取り違えを見ない。
#[test]
fn mixed_body_and_tail_round_trip_keeps_element_order() {
    for migemo in [true, false] {
        let mut mixed = engine(migemo);
        let tail: Vec<AppEntry> = ["zeta.exe", "Eta ツール.cmd"]
            .iter()
            .map(|n| AppEntry {
                name: n.split('.').next().unwrap().to_string(),
                target_path: format!("C:\\PathTail\\{n}"),
                is_folder: false,
            })
            .collect();
        mixed.extend_with_path_entries(&tail, migemo);
        // 入力が本体と末尾の両方を持つことを確かめる（`engine` が列ファイルの形を経なくなると空虚になる）。
        let (body, tail_part) = mixed.columns_ref().entries.parts();
        assert!(
            !body.is_empty() && !tail_part.is_empty(),
            "入力は本体と末尾の両方を持つ（本体 {}・末尾 {}）",
            body.len(),
            tail_part.len()
        );
        let reparsed = SearchEngine::from_columns(
            parse_bytes(&write_engine(&mixed))
                .expect("書いた列ファイルは検証を通る")
                .columns,
        );
        let flat = |e: &SearchEngine| {
            e.materialize()
                .into_iter()
                .map(|a| (a.name, a.target_path, a.is_folder))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            flat(&reparsed),
            flat(&mixed),
            "名前・パス・フォルダの別が添字ごとに元と一致する（migemo = {migemo}）"
        );
        let (a, b) = (mixed.columns_ref(), reparsed.columns_ref());
        let n = a.entries.len();
        for i in 0..n {
            assert_eq!(a.char_masks[i], b.char_masks[i], "char_masks[{i}]");
            assert_eq!(
                a.file_name_char_masks[i], b.file_name_char_masks[i],
                "file_name_char_masks[{i}]"
            );
            assert_eq!(
                a.lower_names.get(i),
                b.lower_names.get(i),
                "lower_names[{i}]"
            );
        }
    }
}

#[test]
fn round_trip_is_a_fixpoint_with_and_without_kana() {
    for migemo in [true, false] {
        let original = engine(migemo);
        let bytes = write_engine(&original);
        let parsed = parse_bytes(&bytes).expect("書いた列ファイルは検証を通る");
        assert_eq!(parsed.config_hash, 99);
        assert_eq!(
            parsed.columns.kana.is_some(),
            migemo,
            "kana の節は migemo のときだけ"
        );
        let reparsed = SearchEngine::from_columns(parsed.columns);
        assert_eq!(
            write_engine(&reparsed),
            bytes,
            "解析して書き直すと同じバイト列になる（migemo = {migemo}）"
        );
    }
}

#[test]
fn round_trip_keeps_every_element() {
    let original = engine(true);
    let reparsed =
        SearchEngine::from_columns(parse_bytes(&write_engine(&original)).unwrap().columns);
    let (a, b) = (original.columns_ref(), reparsed.columns_ref());
    let n = a.entries.len();
    assert_eq!(b.entries.len(), n);
    for i in 0..n {
        assert_eq!(a.names.get(i), b.names.get(i));
        assert_eq!(a.entries[i].parent, b.entries[i].parent);
        assert_eq!(a.entries[i].aux, b.entries[i].aux);
        assert_eq!(a.entries[i].flags, b.entries[i].flags);
        assert_eq!(a.lower_names.get(i), b.lower_names.get(i));
        assert_eq!(a.lower_file_names.get(i), b.lower_file_names.get(i));
        assert_eq!(a.char_masks[i], b.char_masks[i]);
        assert_eq!(a.file_name_char_masks[i], b.file_name_char_masks[i]);
        let (ka, kb) = (a.kana.unwrap(), b.kana.unwrap());
        assert_eq!(ka.get(i), kb.get(i));
    }
    assert_eq!(a.table, b.table);
    assert_eq!(a.sorted_prefix_len, b.sorted_prefix_len);
}

#[test]
fn built_at_sits_right_after_the_header_as_a_varint() {
    // `index_built_at_in`（設定画面の最終構築日時）は版を問わずここを読む。
    let bytes = write_engine(&engine(false));
    let (built_at, _) = postcard::take_from_bytes::<u64>(&bytes[8..]).unwrap();
    assert_eq!(built_at, 1234);
}

#[test]
fn empty_index_round_trips() {
    let e = SearchEngine::new_with_migemo(Vec::new(), false);
    let bytes = write_engine(&e);
    let parsed = parse_bytes(&bytes).expect("空の索引も検証を通る");
    assert_eq!(parsed.columns.entries.len(), 0);
}

#[test]
fn path_separator_in_a_name_is_measured_not_read_from_the_file() {
    let mut entries = fixture_entries();
    assert!(
        !parse_bytes(&write_engine(&SearchEngine::new_with_migemo(
            entries.clone(),
            false
        )))
        .unwrap()
        .columns
        .any_name_has_path_sep
    );
    entries[1].name = "a\\b".into();
    assert!(
        parse_bytes(&write_engine(&SearchEngine::new_with_migemo(
            entries, false
        )))
        .unwrap()
        .columns
        .any_name_has_path_sep
    );
}

/// かなの列だけに区切りがあるファイルでも、フラグを測り直して立てる（#1634）。列ファイルのかなは、
/// 名前から導出し直して照合されないまま読まれる。かなの照合を飛ばす条件はフラグに拠るので、
/// ファイルの中身を信じずに測る。名前から作るかなは区切りを含まないので、バイトを書き換えて作る。
#[test]
fn path_separator_in_the_kana_column_is_measured() {
    let mut bytes = write_engine(&SearchEngine::new_with_migemo(fixture_entries(), true));
    assert!(!parse_bytes(&bytes).unwrap().columns.any_name_has_path_sep);
    let (off, len) = toc(&bytes)[col::KANA_BLOB];
    let digit = bytes[off..off + len]
        .iter()
        .position(u8::is_ascii_digit)
        .expect("fixture のかなは数字を含む");
    bytes[off + digit] = b'\\';
    let parsed = parse_bytes(&bytes).expect("1 バイトの置き換えは UTF-8 と境界を保つ");
    assert!(
        parsed.columns.any_name_has_path_sep,
        "かなの列の区切りを測っていない（ファイルの中身を信じた）"
    );
}

// ---------------------------------------------------------------------------
// 壊れた列（各 1 件ずつ・すべて `None` で、panic しない）
// ---------------------------------------------------------------------------

fn put_u32(bytes: &mut [u8], pos: usize, v: u32) {
    bytes[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
}

fn get_u32(bytes: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap())
}

fn toc_pos(bytes: &[u8], c: usize) -> usize {
    count_pos(bytes).unwrap() + 16 + c * 16
}

fn set_toc(bytes: &mut [u8], c: usize, off: u64, len: u64) {
    let p = toc_pos(bytes, c);
    bytes[p..p + 8].copy_from_slice(&off.to_le_bytes());
    bytes[p + 8..p + 16].copy_from_slice(&len.to_le_bytes());
}

/// メタの節を差し替える（最後の列なので末尾を置き換える）。
fn replace_meta(bytes: &mut Vec<u8>, meta: &Meta) {
    let (off, _) = toc(bytes)[col::META];
    bytes.truncate(off);
    let m = postcard::to_allocvec(meta).unwrap();
    bytes.extend_from_slice(&m);
    set_toc(bytes, col::META, off as u64, m.len() as u64);
}

fn meta_of(bytes: &[u8]) -> Meta {
    let (off, len) = toc(bytes)[col::META];
    postcard::from_bytes(&bytes[off..off + len]).unwrap()
}

fn assert_rejected(bytes: &[u8], what: &str) {
    assert!(parse_bytes(bytes).is_none(), "{what} を検出できなかった");
}

fn base_bytes() -> Vec<u8> {
    write_engine(&engine(true))
}

#[test]
fn rejects_non_monotonic_offsets_on_both_sides_of_a_chunk_boundary() {
    for k in [VALIDATE_CHUNK - 1, VALIDATE_CHUNK, VALIDATE_CHUNK + 1] {
        let mut b = base_bytes();
        let (off, _) = toc(&b)[col::NAMES_OFF];
        let prev = get_u32(&b, off + 4 * (k - 1));
        put_u32(&mut b, off + 4 * k, prev.saturating_sub(1));
        assert_rejected(&b, &format!("オフセットの逆行（{k} 番）"));
    }
}

#[test]
fn rejects_invalid_utf8_in_each_arena() {
    for c in [col::NAMES_BLOB, col::LOWER_BLOB, col::KANA_BLOB] {
        let mut b = base_bytes();
        let (off, len) = toc(&b)[c];
        assert!(len > 0);
        b[off + len - 1] = 0xff;
        assert_rejected(&b, &format!("UTF-8 でないバイト（列 {c}）"));
    }
}

#[test]
fn rejects_an_offset_inside_a_multibyte_char() {
    let mut b = base_bytes();
    // 3 番は「フォルダ00003」（先頭が 3 バイトの文字）。その始点を 1 バイト後ろへずらし、
    // 先頭の文字の途中を指させる（単調性は保たれる）。
    let (off, _) = toc(&b)[col::NAMES_OFF];
    let start = get_u32(&b, off + 4 * 3);
    put_u32(&mut b, off + 4 * 3, start + 1);
    assert_rejected(&b, "文字境界でないオフセット");
}

fn entry_pos(b: &[u8], i: usize) -> usize {
    toc(b)[col::ENTRIES].0 + std::mem::size_of::<crate::search::CompactEntry>() * i
}

#[test]
fn rejects_a_parent_that_is_not_earlier() {
    let mut b = base_bytes();
    let p = entry_pos(&b, 5);
    put_u32(&mut b, p, 5);
    assert_rejected(&b, "parent >= i");
}

#[test]
fn rejects_aux_out_of_the_table() {
    let mut b = base_bytes();
    let table_len = meta_of(&b).table.len() as u32;
    let p = entry_pos(&b, 5);
    put_u32(&mut b, p + 4, table_len);
    assert_rejected(&b, "aux が table の外");
}

#[test]
fn rejects_unknown_flag_bits() {
    let mut b = base_bytes();
    let p = entry_pos(&b, 5);
    b[p + 8] = 4;
    assert_rejected(&b, "未知のフラグのビット");
}

#[test]
fn rejects_a_chain_as_deep_as_the_cap() {
    let mut b = base_bytes();
    // 1..=CHAIN_CAP を 1 本の鎖にする（i の親を i - 1 に）。深さ CHAIN_CAP に届く。
    for i in 1..=CHAIN_CAP {
        let p = entry_pos(&b, i);
        put_u32(&mut b, p, (i - 1) as u32);
    }
    assert_rejected(&b, "深さ CHAIN_CAP の鎖");
}

#[test]
fn rejects_an_empty_table() {
    let mut b = write_engine(&SearchEngine::new_with_migemo(Vec::new(), false));
    let mut meta = meta_of(&b);
    meta.table.clear();
    replace_meta(&mut b, &meta);
    assert_rejected(&b, "空の table");
}

#[test]
fn rejects_sorted_prefix_longer_than_the_index() {
    let mut b = base_bytes();
    let mut meta = meta_of(&b);
    meta.sorted_prefix_len = u64::MAX;
    replace_meta(&mut b, &meta);
    assert_rejected(&b, "sorted_prefix_len > n");
}

#[test]
fn rejects_short_columns() {
    for c in [
        col::ENTRIES,
        col::NAMES_OFF,
        col::LOWER_PRESENT,
        col::LF_SAME,
        col::MASKS,
        col::FN_MASKS,
        col::KANA_OFF,
    ] {
        let mut b = base_bytes();
        let (off, len) = toc(&b)[c];
        set_toc(&mut b, c, off as u64, (len - 8) as u64);
        assert_rejected(&b, &format!("短い列 {c}"));
    }
}

/// 廃止した列の位置（`col::RETIRED_KANA_MASKS`）に中身がある現行版は、壊れたファイルとして落とす
/// （#1658）。その列を廃止した版より前（v11・v12）では同じ位置が kana のマスクの列なので、長さ 0 か
/// 8 × 件数を受け付ける。列ファイルの最初の版より前と、現行版より後の版は受け付けない（#1640）。
#[test]
fn retired_column_length_is_checked_by_version() {
    let base = base_bytes();
    let n = engine(true).len();
    let (off, _) = toc(&base)[col::MASKS];
    let with = |version: u32, len: usize| {
        let mut b = base.clone();
        b[4..8].copy_from_slice(&version.to_le_bytes());
        if len > 0 {
            set_toc(&mut b, col::RETIRED_KANA_MASKS, off as u64, len as u64);
        }
        parse_version(Arc::new(Backing::owned_from(&b)), version).is_some()
    };
    assert_rejected(
        &{
            let mut b = base.clone();
            set_toc(&mut b, col::RETIRED_KANA_MASKS, off as u64, (8 * n) as u64);
            b
        },
        "廃止した列に中身がある現行版",
    );
    for version in INDEX_V11..=INDEX_CACHE_VERSION {
        let before = version < RETIRED_KANA_MASKS_SINCE;
        assert!(with(version, 0), "v{version}: 廃止した列が長さ 0");
        assert_eq!(
            with(version, 8 * n),
            before,
            "v{version}: 廃止した列が 8 × 件数"
        );
        assert!(!with(version, 8), "v{version}: 件数と合わない長さ");
    }
    for version in [INDEX_V11 - 1, INDEX_CACHE_VERSION + 1] {
        assert!(
            !with(version, 0),
            "v{version} は列ファイルとして受け付けない"
        );
    }
}

#[test]
fn rejects_out_of_range_and_misaligned_columns() {
    let mut b = base_bytes();
    set_toc(&mut b, col::MASKS, u64::MAX - 4, 8);
    assert_rejected(&b, "範囲外の位置");

    let mut b = base_bytes();
    let (off, len) = toc(&b)[col::MASKS];
    set_toc(&mut b, col::MASKS, (off + 4) as u64, len as u64);
    assert_rejected(&b, "8 バイト境界でない位置");
}

#[test]
fn rejects_a_wrong_version_or_magic_or_column_count() {
    let mut b = base_bytes();
    b[4] ^= 1;
    assert_rejected(&b, "版の違い");

    let mut b = base_bytes();
    b[0] = b'X';
    assert_rejected(&b, "magic の違い");

    let mut b = base_bytes();
    let p = count_pos(&b).unwrap() + 8;
    b[p..p + 8].copy_from_slice(&(col::COUNT as u64 + 1).to_le_bytes());
    assert_rejected(&b, "列の数の違い");
}

#[test]
fn rejects_truncated_files() {
    let b = base_bytes();
    for cut in [0, 7, 8, 30, b.len() / 2, b.len() - 1] {
        assert_rejected(&b[..cut], &format!("{cut} バイトで切れたファイル"));
    }
}

/// **オフセットは連結バイト列の全体を端から端まで覆う**（`off[0] == 0` と `off[n] == blob.len()`）。
/// 覆わないと、先頭か末尾にある未検証のバイトが `&str` として読まれる（`ColStr::from_validated` の前提）。
#[test]
fn rejects_offsets_that_do_not_cover_the_whole_blob() {
    let mut b = base_bytes();
    let (off, _) = toc(&b)[col::NAMES_OFF];
    put_u32(&mut b, off, 1);
    assert_rejected(&b, "先頭のオフセットが 0 でない");

    let mut b = base_bytes();
    let (off, len) = toc(&b)[col::NAMES_OFF];
    let last = off + len - 4;
    let v = get_u32(&b, last);
    put_u32(&mut b, last, v - 1);
    assert_rejected(&b, "末尾のオフセットが連結バイト列の長さと違う");
}

/// `entries` の列が件数と合わない（要素 1 つぶん短く、長さは要素の大きさの倍数のまま）。
#[test]
fn rejects_an_entries_column_short_by_one_entry() {
    let mut b = base_bytes();
    let (off, len) = toc(&b)[col::ENTRIES];
    set_toc(
        &mut b,
        col::ENTRIES,
        off as u64,
        (len - std::mem::size_of::<crate::search::CompactEntry>()) as u64,
    );
    assert_rejected(&b, "entries が 1 件短い");
}

/// 区切りがファイル名（`lower_file_names`）の側にだけ在っても測る（表示名には区切りが無い入力）。
#[test]
fn path_separator_only_in_a_file_name_is_measured() {
    let mut entries = fixture_entries();
    entries[1].target_path = r"C:\Root\App¥1.exe".into();
    assert!(
        parse_bytes(&write_engine(&SearchEngine::new_with_migemo(
            entries, false
        )))
        .unwrap()
        .columns
        .any_name_has_path_sep
    );
}
