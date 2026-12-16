//! `index.bin` の列ファイル（列ごとに固定幅で並べたファイル・v11 から）の書き出し・解析・全件検証（#1563）。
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
//! そこを読み、設定画面はその値を最終構築日時に使う。
//!
//! kana の 2 列（連結バイト列・オフセット）は省略できる（migemo を有効にして建てたときだけ持つ）。
//! 持たないときは 2 列とも長さ 0。
//!
//! **廃止した列の位置は目次に残し、長さ 0 で書く**（[`col::RETIRED_KANA_MASKS`]・v13 から）。目次の形を
//! v11・v12 と同じに保つので、旧版の解析は版の欄と廃止した列の長さを除いて同じ道を通る（[`parse_version`]）。
//!
//! # 検証
//!
//! [`parse`] は列を使う前に全件を検証する（`crate::index_tree::tree_shape_valid` のツリーの形の条件に、
//! オフセット・UTF-8・ビット列・kana を足したもの）。**落ちたら `None` を返し**、呼び出し側は
//! cache-miss として扱う。`any_name_has_path_sep` はファイルに持たず、検証のついでに測り直す（ファイルの
//! 値を信じると、壊れたファイルに偽が書かれていたときに照合を飛ばし、結果が黙って欠ける）。kana の列も
//! 測る（kana は名前から導出し直して照合しないので、中身を信じない・#1634）。
//!
//! **ただし、整列済みの範囲（`sorted_prefix_len`）は長さの上限だけを確かめ、本当にパス順かは
//! 確かめない**（理由と帰結は [`parse`] の該当行のコメント）。

use std::sync::Arc;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::{INDEX_CACHE_VERSION, INDEX_MAGIC, INDEX_V11};
use crate::columns::{Backing, Col, ColStr, Pod, SegVec};
use crate::index_tree::{NameArena, TreeNodes, tree_shape_valid};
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
    /// v12 までの kana のマスクの列。v13 で廃止し（#1658）、位置だけ残して長さ 0 で書く。
    /// v12 を読むときは長さだけ確かめ、中身は読まない。
    pub(super) const RETIRED_KANA_MASKS: usize = 14;
    pub(super) const META: usize = 15;
    pub(super) const COUNT: usize = 16;
}

/// kana のマスクの列（[`col::RETIRED_KANA_MASKS`]）を廃止した版（#1658）。これより前の版はその列を
/// 長さ 0 か 8 × 件数で持つ。
const RETIRED_KANA_MASKS_SINCE: u32 = 13;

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
    /// kana の列。ファイルが持たなければ `None`。
    pub(crate) kana: Option<NameArena>,
    /// 検証のついでに測った値（ファイルには持たない）。
    pub(crate) any_name_has_path_sep: bool,
}

/// 解析した列を [`crate::index_tree::raw_path_into`] へ差し出す（旧版から派生の列を導き直すとき・
/// `super::columns` の `rederive_derived_columns`）。辿る規則は `raw_path_into` の 1 つだけで、ここは列を
/// 読むだけである。添字と `aux` の範囲は [`parse`] の全件検証が確かめてある。
impl TreeNodes for EngineColumns {
    fn parent_of(&self, i: usize) -> u32 {
        self.entries[i].parent
    }
    fn aux_of(&self, i: usize) -> u32 {
        self.entries[i].aux
    }
    fn name_of(&self, i: usize) -> &str {
        self.names.get(i)
    }
    fn table_str(&self, id: u32) -> &str {
        &self.table[id as usize]
    }
    fn node_count(&self) -> usize {
        self.entries.len()
    }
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
    /// kana を書くか（`None` なら kana の 2 列を長さ 0 で書く）。
    pub(crate) kana: Option<&'a NameArena>,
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

/// 列 1 本のバイト列。本体と末尾の 2 片で、連結したものが列ファイルの列になる。
type Pieces<'a> = [&'a [u8]; 2];

fn pieces<'a, T: Pod>((a, b): (&'a [T], &'a [T])) -> Pieces<'a> {
    [bytes_of(a), bytes_of(b)]
}

fn str_pieces([a, b]: [&str; 2]) -> Pieces<'_> {
    [a.as_bytes(), b.as_bytes()]
}

/// 列を列ファイルへ書き、8 バイト境界の所有バッファ（[`Backing::Owned`]）で返す。
///
/// **バッファは 1 本だけ、書く前に求めた総量ちょうどで確保する**（#1567）。列ごとに一時の
/// バイト列を作って連結すると、書き出しの間に索引の大きさの 2〜3 倍が一時に乗り、走査して
/// 保存する経路のピークになっていた（額は `PERFORMANCE.md`）。大きさの計算と書き込みは同じ
/// 列の記述（`columns`）を使う。詰め物は、0 で初期化した確保がそのまま担う。
pub(crate) fn write(cols: &ColumnsRef<'_>, built_at: u64, config_hash: u64) -> Backing {
    // **`..` を書かない。** `ColumnsRef` に列を足すと、ここで書き出すまでコンパイルが通らない
    // ——この網羅パターンが書き出し漏れのガードである。
    let ColumnsRef {
        entries,
        names,
        table,
        sorted_prefix_len,
        lower_names,
        lower_file_names,
        char_masks,
        file_name_char_masks,
        kana,
    } = *cols;
    let n = entries.len();
    let (names_blob, names_off) = names.raw_parts();
    let (lower_blob, lower_off, lower_present) = lower_names.arena().raw_parts();
    let lower_present = lower_present.to_words();
    let (lf_strings, lf_same) = lower_file_names.parts();
    let (lf_blob, lf_off, lf_present) = lf_strings.raw_parts();
    let lf_present = lf_present.to_words();
    let lf_same = lf_same.to_words();
    let meta = postcard::to_allocvec(&Meta {
        config_hash,
        table: table.iter().map(|s| s.to_string()).collect(),
        sorted_prefix_len: sorted_prefix_len as u64,
    })
    .expect("メタの節は書ける");
    let none: Pieces<'_> = [&[], &[]];
    let (kana_blob, kana_off) = match kana {
        Some(arena) => {
            let (blob, off) = arena.raw_parts();
            (str_pieces(blob), pieces(off))
        }
        None => (none, none),
    };

    let columns: [Pieces<'_>; col::COUNT] = [
        str_pieces(names_blob),
        pieces(names_off),
        pieces(entries.parts()),
        str_pieces(lower_blob),
        pieces(lower_off),
        [bytes_of(&lower_present), &[]],
        str_pieces(lf_blob),
        pieces(lf_off),
        [bytes_of(&lf_present), &[]],
        [bytes_of(&lf_same), &[]],
        pieces(char_masks.parts()),
        pieces(file_name_char_masks.parts()),
        kana_blob,
        kana_off,
        // 廃止した列（`col::RETIRED_KANA_MASKS`）。
        none,
        [&meta, &[]],
    ];

    // 配置を先に決める: ヘッダ（magic・版・`built_at` の varint・詰め物・件数・列の数・目次）の後に、
    // 各列を 8 バイト境界へ置く。
    let built_at = postcard::to_allocvec(&built_at).expect("varint は書ける");
    let header_len = (8 + built_at.len()).next_multiple_of(8) + 16 + col::COUNT * 16;
    let mut toc = [(0usize, 0usize); col::COUNT];
    let mut end = header_len;
    for (slot, [a, b]) in toc.iter_mut().zip(&columns) {
        let pos = end.next_multiple_of(8);
        *slot = (pos, a.len() + b.len());
        end = pos + a.len() + b.len();
    }

    let mut out = Backing::zeroed(end);
    let buf = out.bytes_mut().expect("zeroed は所有バッファを返す");
    let mut at = 0;
    let mut put = |at: &mut usize, bytes: &[u8]| {
        buf[*at..*at + bytes.len()].copy_from_slice(bytes);
        *at += bytes.len();
    };
    put(&mut at, &INDEX_MAGIC);
    put(&mut at, &INDEX_CACHE_VERSION.to_le_bytes());
    put(&mut at, &built_at);
    at = at.next_multiple_of(8);
    put(&mut at, &(n as u64).to_le_bytes());
    put(&mut at, &(col::COUNT as u64).to_le_bytes());
    for &(pos, len) in &toc {
        put(&mut at, &(pos as u64).to_le_bytes());
        put(&mut at, &(len as u64).to_le_bytes());
    }
    assert_eq!(at, header_len, "ヘッダの大きさが見込みと食い違う");
    for (&(pos, _), [a, b]) in toc.iter().zip(&columns) {
        at = pos;
        put(&mut at, a);
        put(&mut at, b);
    }
    assert_eq!(at, end, "書き終えた位置が見込みの総量と食い違う");
    out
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
    "廃止した列（v12 までの kana_char_masks）",
    "メタ（config_hash・table・sorted_prefix_len）",
];

/// 内訳の 1 行（ラベル・バイト数・要素数）。
pub(crate) type ByteRow = (&'static str, usize, usize);

/// 列ファイルのバイト内訳。行は「ヘッダ（built_at・件数・目次）」「8 バイト境界の詰め物」と各列である。
/// **行のバイト数の和は、ファイル長からヘッダの 8 バイト（magic・版）を除いた長さと一致する**
/// （一致しなければ帰属が誤っている。差は呼び出し側が残余として出す）。
pub(crate) fn byte_rows(bytes: &[u8]) -> Option<Vec<ByteRow>> {
    let (toc, n) = header_layout(bytes)?;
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
    Some(rows)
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

/// 連結バイト列とオフセットを検証して、アリーナの本体を作る。要素は `n` 個（オフセットは `n + 1` 個）。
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
    // [0, blob.len()) を隙間なく覆うので、すべての塊が通れば全体が UTF-8 である。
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

/// フラグとツリーの形（[`tree_shape_valid`]）を確かめる。
fn entries_valid(entries: &[CompactEntry], table_len: usize) -> bool {
    entries.iter().all(|e| e.flags & !3 == 0)
        && tree_shape_valid(entries.len(), table_len, |i| {
            (entries[i].parent, entries[i].aux)
        })
}

/// 現行版の列ファイルを解析し、全件を検証する。落ちたら `None`。
pub(crate) fn parse(backing: Arc<Backing>) -> Option<Parsed> {
    parse_version(backing, INDEX_CACHE_VERSION)
}

/// 版 `version` の列ファイルを解析し、全件を検証する。落ちたら `None`（版の欄が `version` と違うときも）。
///
/// 受け付けるのは、列ファイルの最初の版（v11）から現行版までである（目次の形はどれも同じ）。版で違うのは
/// 廃止した列の扱いだけで、その列を廃止した版（[`RETIRED_KANA_MASKS_SINCE`]）以後はその位置が長さ 0 で
/// なければ壊れたファイルとし、それより前は長さ（0 か 8 × 件数）だけを確かめる。**版を列挙しない**——
/// 列挙すると、版を上げたときに直前の版がここだけで落ち、導き直して読む宣言（`indexer/cache.rs` の
/// `rederive_plan`）があっても静かに cache-miss になる。旧版の派生の列は旧い規則で書かれているので、
/// 呼び出し側が導き直す（`load_cache_in_with` の旧版の列ファイルの分岐）。
pub(crate) fn parse_version(backing: Arc<Backing>, version: u32) -> Option<Parsed> {
    let bytes = backing.bytes();
    if bytes.get(0..4)? != INDEX_MAGIC
        || u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?) != version
    {
        return None;
    }
    let (toc, n) = header_layout(bytes)?;
    let retired = toc[col::RETIRED_KANA_MASKS].1;
    let retired_ok = match version {
        v if !(INDEX_V11..=INDEX_CACHE_VERSION).contains(&v) => false,
        v if v >= RETIRED_KANA_MASKS_SINCE => retired == 0,
        _ => retired == 0 || Some(retired) == n.checked_mul(8),
    };
    if !retired_ok {
        return None;
    }
    let meta: Meta =
        postcard::from_bytes(bytes.get(toc[col::META].0..)?.get(..toc[col::META].1)?).ok()?;
    // **整列済みの範囲は、長さの上限だけを確かめ、中身（本当にパス順か）は検証しない。** 意図的な
    // 非対称である。確かめるにはフルパスを全件組み直して比べるしかなく（v10 当時の実測 並列 4.9 ms /
    // 逐次 24.9 ms）、それはこの値が存在する理由——組み立てずに済ませること——を打ち消す。偽の値が
    // 入ったときの帰結は局所的である: 同スコアのエントリどうしの tie-break だけがパス順でなく格納順に
    // なる。エントリは消えず、panic も起きず、順序は安定している。壊れた形（`tree_shape_valid` の
    // 帰結）とは桁が違うので、全件の組み直しを毎起動払う側は選ばない。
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

    let any_name_has_path_sep = crate::search::names_have_path_sep(
        [names_blob.as_str(), ""],
        &lower,
        &lf,
        kana.as_ref().map_or(["", ""], NameArena::blobs),
    );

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

/// kana の 2 列。2 列とも長さ 0 なら「持たない」（`Some(None)`）、壊れていれば `None`。
fn kana_of(backing: &Arc<Backing>, toc: &[(usize, usize)], n: usize) -> Option<Option<NameArena>> {
    let (b, o) = (toc[col::KANA_BLOB], toc[col::KANA_OFF]);
    if b.1 == 0 && o.1 == 0 {
        return Some(None);
    }
    let (blob, off) = arena_of(backing, b, o, n)?;
    Some(Some(NameArena::from_base(blob, off)))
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
