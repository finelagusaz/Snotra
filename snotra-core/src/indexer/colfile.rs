//! `index.bin` v11 の列ファイル（列ごとに固定幅で並べたファイル）の書き出し・解析・全件検証（#1563）。
//!
//! 列は `SearchEngine` のメモリ上の表現そのままである。解析した列は [`crate::columns`] の本体として
//! ファイルのメモリマップ（または所有バッファ）を指し、ヒープへ写さない。
//!
//! # 形
//!
//! ```text
//! [magic 4][版 u32 LE][built_at: postcard varint][0 埋めで 8 バイト境界まで]
//! [件数 u64][列の数 u64][目次: 列ごとに (位置 u64, バイト数 u64)]
//! [各列: 8 バイト境界に置く]
//! ```
//!
//! **`built_at` をヘッダの直後に varint で置く**——`crate::indexer::index_built_at_in` は版を問わず
//! そこを読み、設定画面が最終構築日時に使う。
//!
//! kana の 3 列は任意である（migemo を有効にして建てたときだけ持つ）。持たないときは 3 列とも長さ 0。
//!
//! # 検証
//!
//! [`parse`] は列を使う前に全件を検証する（`crate::index_tree::IndexTree::from_parts` と同じ条件に、
//! オフセット・UTF-8・ビット列・kana を足したもの）。**落ちたら `None`**＝呼び出し側は cache-miss として
//! 扱う。`any_name_has_path_sep` はファイルに持たず、検証のついでに測り直す（ファイルの値を信じると、
//! 偽が書かれた壊れたファイルで照合を飛ばし、結果が黙って欠ける）。

use std::sync::Arc;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::columns::{Backing, Col, ColStr, Pod, SegVec};
use crate::index_tree::{CHAIN_CAP, NO_PARENT, NameArena};
use crate::query::contains_path_sep;
use crate::search::CompactEntry;
use crate::str_arena::{Bits, LowerFileColumn, LowerNameColumn, OptionalStrArena};

/// 目次の列の並び。**並べ替えると線上表現が変わる**（版を上げる）。
mod col {
    pub(super) const NAMES_BLOB: usize = 0;
    pub(super) const NAMES_OFF: usize = 1;
    pub(super) const ENTRIES: usize = 2;
    pub(super) const LOWER_BLOB: usize = 3;
    pub(super) const LOWER_OFF: usize = 4;
    pub(super) const LOWER_PRESENT: usize = 5;
    pub(super) const LF_BLOB: usize = 6;
    pub(super) const LF_OFF: usize = 7;
    pub(super) const LF_PRESENT: usize = 8;
    pub(super) const LF_SAME: usize = 9;
    pub(super) const MASKS: usize = 10;
    pub(super) const FN_MASKS: usize = 11;
    pub(super) const KANA_BLOB: usize = 12;
    pub(super) const KANA_OFF: usize = 13;
    pub(super) const KANA_MASKS: usize = 14;
    pub(super) const META: usize = 15;
    pub(super) const COUNT: usize = 16;
}

/// 並列検証の塊の大きさ（要素数）。テストはこの定数を跨ぐ fixture を使う。
pub(crate) const VALIDATE_CHUNK: usize = 4096;

/// postcard で書くメタの節（小さい・所有で読む）。
#[derive(Serialize, Deserialize)]
struct Meta {
    config_hash: u64,
    table: Vec<String>,
    sorted_prefix_len: u64,
}

/// 索引の列（[`parse`] の出力・`SearchEngine` の組み立ての入力）。
pub(crate) struct EngineColumns {
    pub(crate) entries: SegVec<CompactEntry>,
    pub(crate) names: NameArena,
    pub(crate) table: Vec<Box<str>>,
    pub(crate) sorted_prefix_len: usize,
    pub(crate) lower_names: LowerNameColumn,
    pub(crate) lower_file_names: LowerFileColumn,
    pub(crate) char_masks: SegVec<u64>,
    pub(crate) file_name_char_masks: SegVec<u64>,
    /// kana の 2 列。ファイルが持たなければ `None`。
    pub(crate) kana: Option<(NameArena, SegVec<u64>)>,
    /// 検証のついでに測った値（ファイルには持たない）。
    pub(crate) any_name_has_path_sep: bool,
}

/// 書き出す列を借りる形（`SearchEngine::columns_ref` が組む）。
pub(crate) struct ColumnsRef<'a> {
    pub(crate) entries: &'a SegVec<CompactEntry>,
    pub(crate) names: &'a NameArena,
    pub(crate) table: &'a [Box<str>],
    pub(crate) sorted_prefix_len: usize,
    pub(crate) lower_names: &'a LowerNameColumn,
    pub(crate) lower_file_names: &'a LowerFileColumn,
    pub(crate) char_masks: &'a SegVec<u64>,
    pub(crate) file_name_char_masks: &'a SegVec<u64>,
    /// kana を書くか（`None` なら kana の 3 列を長さ 0 で書く）。
    pub(crate) kana: Option<(&'a NameArena, &'a SegVec<u64>)>,
}

/// [`parse`] の出力。
pub(crate) struct Parsed {
    pub(crate) built_at: u64,
    pub(crate) config_hash: u64,
    pub(crate) columns: EngineColumns,
}

// ---------------------------------------------------------------------------
// 書き出し
// ---------------------------------------------------------------------------

fn bytes_of<T: Pod>(v: &[T]) -> &[u8] {
    // SAFETY: `T: Pod` はパディングを持たず、どの値もバイト列として読める。
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), std::mem::size_of_val(v)) }
}

fn seg_bytes<T: Pod>(v: &SegVec<T>) -> Vec<u8> {
    let (a, b) = v.parts();
    let mut out = Vec::with_capacity(std::mem::size_of_val(a) + std::mem::size_of_val(b));
    out.extend_from_slice(bytes_of(a));
    out.extend_from_slice(bytes_of(b));
    out
}

fn str_parts_bytes(parts: [&str; 2]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts[0].len() + parts[1].len());
    out.extend_from_slice(parts[0].as_bytes());
    out.extend_from_slice(parts[1].as_bytes());
    out
}

fn offsets_bytes((a, b): (&[u32], &[u32])) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 * (a.len() + b.len()));
    out.extend_from_slice(bytes_of(a));
    out.extend_from_slice(bytes_of(b));
    out
}

fn optional_arena_bytes(arena: &OptionalStrArena) -> [Vec<u8>; 3] {
    let (blob, offsets, present) = arena.raw_parts();
    [
        str_parts_bytes(blob),
        offsets_bytes(offsets),
        bytes_of(&present.to_words()).to_vec(),
    ]
}

/// 列を列ファイルのバイト列へ書く。
pub(crate) fn write(
    cols: &ColumnsRef<'_>,
    magic: [u8; 4],
    version: u32,
    built_at: u64,
    config_hash: u64,
) -> Vec<u8> {
    let n = cols.entries.len();
    let (names_blob, names_off) = cols.names.raw_parts();
    let [lower_blob, lower_off, lower_present] = optional_arena_bytes(cols.lower_names.arena());
    let (lf_strings, lf_same) = cols.lower_file_names.parts();
    let [lf_blob, lf_off, lf_present] = optional_arena_bytes(lf_strings);
    let (kana_blob, kana_off, kana_masks) = match cols.kana {
        Some((arena, masks)) => {
            let (blob, off) = arena.raw_parts();
            (str_parts_bytes(blob), offsets_bytes(off), seg_bytes(masks))
        }
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    let meta = postcard::to_allocvec(&Meta {
        config_hash,
        table: cols.table.iter().map(|s| s.to_string()).collect(),
        sorted_prefix_len: cols.sorted_prefix_len as u64,
    })
    .expect("メタの節は書ける");

    let columns: [Vec<u8>; col::COUNT] = [
        str_parts_bytes(names_blob),
        offsets_bytes(names_off),
        seg_bytes(cols.entries),
        lower_blob,
        lower_off,
        lower_present,
        lf_blob,
        lf_off,
        lf_present,
        bytes_of(&lf_same.to_words()).to_vec(),
        seg_bytes(cols.char_masks),
        seg_bytes(cols.file_name_char_masks),
        kana_blob,
        kana_off,
        kana_masks,
        meta,
    ];
    assemble(&columns, magic, version, built_at, n)
}

fn assemble(columns: &[Vec<u8>], magic: [u8; 4], version: u32, built_at: u64, n: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&magic);
    buf.extend_from_slice(&version.to_le_bytes());
    buf.extend_from_slice(&postcard::to_allocvec(&built_at).expect("varint は書ける"));
    pad8(&mut buf);
    buf.extend_from_slice(&(n as u64).to_le_bytes());
    buf.extend_from_slice(&(columns.len() as u64).to_le_bytes());
    let toc_pos = buf.len();
    buf.resize(toc_pos + columns.len() * 16, 0);
    for (c, bytes) in columns.iter().enumerate() {
        pad8(&mut buf);
        let off = buf.len() as u64;
        buf.extend_from_slice(bytes);
        let p = toc_pos + c * 16;
        buf[p..p + 8].copy_from_slice(&off.to_le_bytes());
        buf[p + 8..p + 16].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
    }
    buf
}

fn pad8(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(8) {
        buf.push(0);
    }
}

// ---------------------------------------------------------------------------
// 内訳（計測コード `crate::indexer::cache_byte_breakdown_in` 用）
// ---------------------------------------------------------------------------

/// 列ごとのラベル（`col` の並び）。
const LABELS: [&str; col::COUNT] = [
    "names（連結バイト列）",
    "names（オフセット）",
    "entries（parent・aux・フラグ）",
    "lower_names（連結バイト列）",
    "lower_names（オフセット）",
    "lower_names（present ビット）",
    "lower_file_names（連結バイト列）",
    "lower_file_names（オフセット）",
    "lower_file_names（present ビット）",
    "lower_file_names（same_as_lower ビット）",
    "char_masks",
    "file_name_char_masks",
    "kana_lower_names（連結バイト列）",
    "kana_lower_names（オフセット）",
    "kana_char_masks",
    "メタ（config_hash・table・sorted_prefix_len）",
];

/// 内訳の 1 行（ラベル・バイト数・要素数）。
pub(crate) type ByteRow = (&'static str, usize, usize);

/// 列ファイルのバイト内訳。`(行, built_at, config_hash)`。行は「ヘッダ（built_at・件数・目次）」
/// 「8 バイト境界の詰め物」と各列で、**ヘッダの 8 バイト（magic・版）を除いた長さの和と一致する**
/// （一致しなければ帰属が誤っている——呼び出し側が残余として出す）。
pub(crate) fn byte_rows(bytes: &[u8]) -> Option<(Vec<ByteRow>, u64, u64)> {
    let (toc, n) = header_layout(bytes)?;
    let (built_at, _) = postcard::take_from_bytes::<u64>(bytes.get(8..)?).ok()?;
    let meta: Meta =
        postcard::from_bytes(bytes.get(toc[col::META].0..)?.get(..toc[col::META].1)?).ok()?;
    let header_end = count_pos(bytes)? + 16 + col::COUNT * 16;
    let mut rows = vec![("ヘッダ（built_at・件数・目次）", header_end - 8, 1)];
    let mut padding = 0;
    let mut prev_end = header_end;
    for (c, &(off, len)) in toc.iter().enumerate() {
        padding += off.checked_sub(prev_end)?;
        prev_end = off + len;
        let items = match c {
            col::NAMES_OFF | col::LOWER_OFF | col::LF_OFF | col::KANA_OFF => len / 4,
            col::ENTRIES => len / std::mem::size_of::<CompactEntry>(),
            col::META => 1,
            col::NAMES_BLOB | col::LOWER_BLOB | col::LF_BLOB | col::KANA_BLOB => n,
            _ => len / 8,
        };
        rows.push((LABELS[c], len, items));
    }
    rows.insert(1, ("8 バイト境界の詰め物", padding, toc.len()));
    Some((rows, built_at, meta.config_hash))
}

// ---------------------------------------------------------------------------
// 解析
// ---------------------------------------------------------------------------

fn read_u64(bytes: &[u8], pos: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(pos..pos + 8)?.try_into().ok()?,
    ))
}

/// 件数の位置（ヘッダ・`built_at` の varint・詰め物の後）。
fn count_pos(bytes: &[u8]) -> Option<usize> {
    let rest = bytes.get(8..)?;
    let (_, after) = postcard::take_from_bytes::<u64>(rest).ok()?;
    let pos = bytes.len() - after.len();
    Some(pos.next_multiple_of(8))
}

/// 目次を読む（`(位置, バイト数)` の列と件数）。
fn header_layout(bytes: &[u8]) -> Option<(Vec<(usize, usize)>, usize)> {
    let pos = count_pos(bytes)?;
    let n = usize::try_from(read_u64(bytes, pos)?).ok()?;
    let ncol = usize::try_from(read_u64(bytes, pos + 8)?).ok()?;
    if ncol != col::COUNT {
        return None;
    }
    let mut toc = Vec::with_capacity(ncol);
    for c in 0..ncol {
        let p = pos + 16 + c * 16;
        let off = usize::try_from(read_u64(bytes, p)?).ok()?;
        let len = usize::try_from(read_u64(bytes, p + 8)?).ok()?;
        if off.checked_add(len)? > bytes.len() {
            return None;
        }
        toc.push((off, len));
    }
    Some((toc, n))
}

fn col_of<T: Pod>(backing: &Arc<Backing>, (off, len): (usize, usize)) -> Option<Col<T>> {
    let size = std::mem::size_of::<T>();
    if !len.is_multiple_of(size) {
        return None;
    }
    Col::new(backing, off, len / size)
}

/// 連結バイト列とオフセットを検証して、アリーナの本体を作る。`n` 要素（オフセットは `n + 1`）。
fn arena_of(
    backing: &Arc<Backing>,
    blob: (usize, usize),
    offsets: (usize, usize),
    n: usize,
) -> Option<(ColStr, Col<u32>)> {
    let blob: Col<u8> = col_of(backing, blob)?;
    let off: Col<u32> = col_of(backing, offsets)?;
    if off.len() != n + 1 || off[0] != 0 || off[n] as usize != blob.len() {
        return None;
    }
    // 単調性・UTF-8・文字境界を、要素の境界で切った塊ごとに並列で確かめる。塊は隣と端を共有して
    // [0, blob.len()) を隙間なく覆うので、全塊が通れば全体が UTF-8 である。
    let ok = off.par_chunks(VALIDATE_CHUNK).enumerate().all(|(k, ch)| {
        let start = k * VALIDATE_CHUNK;
        // 塊の最後の要素の終端（次の塊の先頭）まで含める。
        let end_idx = (start + ch.len()).min(n);
        if !ch.windows(2).all(|w| w[0] <= w[1]) || off[end_idx] < *ch.last().unwrap() {
            return false;
        }
        let (a, b) = (ch[0] as usize, off[end_idx] as usize);
        let Some(seg) = blob.get(a..b) else {
            return false;
        };
        let Ok(s) = std::str::from_utf8(seg) else {
            return false;
        };
        ch.iter().all(|&o| s.is_char_boundary(o as usize - a))
    });
    if !ok {
        return None;
    }
    // SAFETY: 上で [0, blob.len()) を隙間なく覆う塊がすべて UTF-8 であると確かめた。
    Some((unsafe { ColStr::from_validated(blob) }, off))
}

fn bits_of(backing: &Arc<Backing>, words: (usize, usize), n: usize) -> Option<Bits> {
    let words: Col<u64> = col_of(backing, words)?;
    (words.len() == n.div_ceil(64)).then(|| Bits::from_base(words, n))
}

fn masks_of(backing: &Arc<Backing>, loc: (usize, usize), n: usize) -> Option<SegVec<u64>> {
    let c: Col<u64> = col_of(backing, loc)?;
    (c.len() == n).then(|| SegVec::from_base(c))
}

/// ツリーの不変条件（`IndexTree::from_parts` と同じ）とフラグを確かめる。
fn entries_valid(entries: &[CompactEntry], table_len: usize) -> bool {
    if table_len == 0 {
        return false;
    }
    let mut depths: Vec<u8> = Vec::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        if e.aux as usize >= table_len || e.flags & !3 != 0 {
            return false;
        }
        let depth = if e.parent == NO_PARENT {
            0
        } else {
            let pi = e.parent as usize;
            if pi >= i {
                return false;
            }
            depths[pi] + 1
        };
        if depth as usize >= CHAIN_CAP {
            return false;
        }
        depths.push(depth);
    }
    true
}

/// 列ファイルを解析し、全件を検証する。落ちたら `None`。
pub(crate) fn parse(backing: Arc<Backing>, magic: [u8; 4], version: u32) -> Option<Parsed> {
    let bytes = backing.bytes();
    if bytes.get(0..4)? != magic || u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?) != version
    {
        return None;
    }
    let (toc, n) = header_layout(bytes)?;
    let meta: Meta =
        postcard::from_bytes(bytes.get(toc[col::META].0..)?.get(..toc[col::META].1)?).ok()?;
    if usize::try_from(meta.sorted_prefix_len).ok()? > n {
        return None;
    }

    let entries: Col<CompactEntry> = col_of(&backing, toc[col::ENTRIES])?;
    if entries.len() != n {
        return None;
    }
    let b = &backing;
    // 列ごとの検証は互いに独立なので並列に走らせる（各アリーナの中もさらに塊で並列）。
    let ((names, lower), ((lf, kana), entries_ok)) = rayon::join(
        || {
            rayon::join(
                || arena_of(b, toc[col::NAMES_BLOB], toc[col::NAMES_OFF], n),
                || {
                    optional_arena_of(
                        b,
                        &toc,
                        [col::LOWER_BLOB, col::LOWER_OFF, col::LOWER_PRESENT],
                        n,
                    )
                },
            )
        },
        || {
            rayon::join(
                || {
                    rayon::join(
                        || {
                            optional_arena_of(
                                b,
                                &toc,
                                [col::LF_BLOB, col::LF_OFF, col::LF_PRESENT],
                                n,
                            )
                        },
                        || kana_of(b, &toc, n),
                    )
                },
                || entries_valid(&entries, meta.table.len()),
            )
        },
    );
    if !entries_ok {
        return None;
    }
    let (names_blob, names_off) = names?;
    let lower = LowerNameColumn::from_arena(lower?);
    let lf = LowerFileColumn::from_parts(lf?, bits_of(b, toc[col::LF_SAME], n)?);
    let kana = kana?;
    let masks = masks_of(b, toc[col::MASKS], n);
    let fn_masks = masks_of(b, toc[col::FN_MASKS], n);

    let any_name_has_path_sep = contains_path_sep(names_blob.as_str())
        || lower.blobs().iter().any(|s| contains_path_sep(s))
        || lf.blobs().iter().any(|s| contains_path_sep(s));

    let (built_at, _) = postcard::take_from_bytes::<u64>(bytes.get(8..)?).ok()?;
    Some(Parsed {
        built_at,
        config_hash: meta.config_hash,
        columns: EngineColumns {
            entries: SegVec::from_base(entries),
            names: NameArena::from_base(names_blob, names_off),
            table: meta.table.into_iter().map(String::into_boxed_str).collect(),
            sorted_prefix_len: meta.sorted_prefix_len as usize,
            lower_names: lower,
            lower_file_names: lf,
            char_masks: masks?,
            file_name_char_masks: fn_masks?,
            kana,
            any_name_has_path_sep,
        },
    })
}

/// kana の 3 列。3 列とも長さ 0 なら「持たない」（`Some(None)`）、壊れていれば `None`。
fn kana_of(
    backing: &Arc<Backing>,
    toc: &[(usize, usize)],
    n: usize,
) -> Option<Option<(NameArena, SegVec<u64>)>> {
    let (b, o, m) = (
        toc[col::KANA_BLOB],
        toc[col::KANA_OFF],
        toc[col::KANA_MASKS],
    );
    if b.1 == 0 && o.1 == 0 && m.1 == 0 {
        return Some(None);
    }
    let (blob, off) = arena_of(backing, b, o, n)?;
    let masks = masks_of(backing, m, n)?;
    Some(Some((NameArena::from_base(blob, off), masks)))
}

/// 疎なアリーナ。`[連結バイト列, オフセット, present ビット]` の列の番号を受け取る。
fn optional_arena_of(
    backing: &Arc<Backing>,
    toc: &[(usize, usize)],
    [blob, off, present]: [usize; 3],
    n: usize,
) -> Option<OptionalStrArena> {
    let (blob, off) = arena_of(backing, toc[blob], toc[off], n)?;
    Some(OptionalStrArena::from_base(
        blob,
        off,
        bits_of(backing, toc[present], n)?,
    ))
}

#[cfg(test)]
mod tests;
