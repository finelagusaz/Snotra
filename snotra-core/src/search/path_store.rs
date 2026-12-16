//! `target_path` をフォルダツリーの接頭辞共有で保持する索引側の表現（#961/#962 に続く反復 3）。
//!
//! **ツリーそのもの（何を持ち、どう辿るか）の正本は [`crate::index_tree`] である。** ここが持つ
//! のは索引側の並べ方（1 件 12 B の構造体の列）と、全件走査に効く 2 つの最適化——[`PathCursor`]
//! と [`PathStore::cmp_paths`] の高速路——だけである。
//!
//! **表示名は並べ方を持たない。** [`crate::index_tree::NameArena`] をディスク側からそのまま
//! move で受け取る（[`PathStore::adopt`]）ので、索引とディスクで表現が分かれるのは
//! [`CompactEntry`] の 3 列だけである。
//!
//! この組み替え自体の実測（実 `index.bin` 312,377 エントリ・`PERFORMANCE.md`「`target_path` のフォルダツリー接頭辞共有」）: 文字列 35.56 → 0.22 MiB、`entries` の 1 要素
//! 56 → 32 B、1 エントリあたりの確保ブロック 1 → 0。常駐は 97.51 → 54.92 MiB になり、
//! 対価は構築の 2〜3 → 66〜78 ms だった。検索経路はどれも遅くなっていない
//! ——`recent_history` は 9.9 → 6.4 ms、パスクエリのフレームコストは全件で改善した。
//!
//! **上の数値はこの組み替え時点のものであり、索引の現在値ではない。** [`CompactEntry`] は
//! その後 `file_name_is_lower_name` を得て `lower_file_names` の共有を担っており、常駐は
//! 45.21 MiB へ下がっている。**現在値は `PERFORMANCE.md` を正本とする**——ここに絶対値を
//! 書き足すと、次の反復のたびに 2 か所を直すことになる。
//!
//! # 組み立ての 2 系統
//!
//! 読み手は 2 種類あり、**流用してはならない**:
//!
//! - [`PathStore::raw_into`] — 原文のまま。表示パス（`SearchResult.path`）と tie-break が使う
//! - [`PathCursor::normalized`] — 小文字化 + `/` → `\`。履歴照合とパスマッチが使う（パスマッチは
//!   照合の直前に合成〈NFC〉を当てる。ここの出力は識別用のキーのまま変えない）
//!
//! パスマッチの大半は、キーを組み立てずに [`with_parent_match`] が親の照合状態から決める（親の照合状態は、
//! 照合オートマトン [`PathAutomaton`] に親の各段を流して求め、親のキーも組み立てない）。
//! [`PathCursor::normalized`] を使うのは、そこで決まらない候補だけである。
//!
//! 正規化側は「組み立ててから正規化する」二段払いにせず、正規化バッファへ直接書き出す。
//!
//! # 全件走査は 1 件ずつ独立に組み立てない
//!
//! **素直に「1 件ごとに根まで辿って書き直す」と全経路が 1.6〜1.9 倍遅くなる**（実測）。
//! 速さは走査の形から来る:
//!
//! - 索引はソート順ゆえ**隣り合うエントリは祖先を共有する** → [`PathCursor`] がチェーンを持ち回り、
//!   バッファを巻き戻して 1 段だけ書き足す
//! - 整列している範囲の中なら**index の順序がフルパスのバイト順と一致する** →
//!   [`PathStore::cmp_paths`] は組み立てずに index を比べる（tie-break は `c:\` のような
//!   クエリで総当たりに発火する）
//!
//! どちらも**仮定ではなく構築時の実測**に載っている（`sorted_prefix_len`。列ファイルから
//! 組むときは書いた時点の実測を読む）。外れた入力は遅い経路を通るだけで、結果は変わらない。
//!
//! **範囲を真偽で持たない理由は PATH マージにある。** 末尾へ 100 件足すだけで全体の整列は
//! 崩れるが、**マージ前の 312,108 件は 1 件も動かない**——真偽で持つとその範囲ごと高速路を
//! 捨てることになり、実運用点で `c:\` の p50 に 7,700〜8,900 µs 乗る（#1067・`PERFORMANCE.md`）。

use std::cmp::Ordering;
use std::sync::atomic::AtomicU64;

use super::footprint::{FootprintRow, boxed_strs, vec_body};
use crate::columns::SegVec;
use crate::index_tree::{
    IndexTree, NO_PARENT, NameArena, OwnedTreeColumns, TreeNodes, push_separator, raw_path_into,
    walk_to_root,
};
use crate::indexer::AppEntry;
use crate::str_arena::Bits;

use super::scoring::{ParentMatch, child_match};

/// 索引 1 件ぶんの圧縮表現（12 B）。`AppEntry`（56 B）から `target_path` の `String` を
/// 落として親の index と `table` の id に置き換え、表示名は [`PathStore::names`] のアリーナ
/// へ出したもの。
///
/// `parent` と `aux` を別の並列 Vec へ出さずここに置くのは意図的である——ツリーを辿る段で
/// `entries[cur].parent` と `entries[cur].aux` を同じ段で読むため、**同じキャッシュラインに
/// 載るほうがミスが少ない**（別配列にすると 1 段あたり 2 回になる）。
/// ビットマスク（`char_masks`）は従来どおり独立した `Vec<u64>` のままであり、
/// ここへ巻き込んではならない（#110 の 35〜120% 遅化）。
///
/// **`name: Box<str>` はここに在った（1 件 16 B・全件で 31 万ブロック）。** アリーナへ出した
/// ことで 1 要素が 32 → 12 B になり、`entries` の Vec 本体そのものが 9.52 → 3.57 MiB へ縮む
/// ——**確保回数だけでなく、載る密度でも効いている**（実測は `PERFORMANCE.md`）。
///
/// **`#[repr(C)]` で 12 B に固定する**——列ファイル（`crate::indexer::colfile`）がこの並びの
/// まま書き、マップした本体をこの型として読む。フラグを `bool` にしないのは、ファイルのバイトを
/// `bool` として読むと 0/1 以外で未定義動作になるからである（`u8` ならどの値も正当）。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct CompactEntry {
    /// 親エントリの index。[`NO_PARENT`] なら親を持たない。
    ///
    /// **必ず自分より小さい**——構築時に `pi < i` で弾いており、循環は表現できない。
    /// 深さが有限であることがこの不変条件だけで従うので、組み立ては必ず停止する。
    pub(crate) parent: u32,
    /// `table` の添字。親を持つときは拡張子（folder と拡張子なし file は 0 = 空文字）、
    /// 親を持たないときはフルパス。**どちらを指すかは `parent` が決める。**
    pub(crate) aux: u32,
    /// bit0 = フォルダか（[`Self::is_folder`]）、bit1 = [`Self::file_name_is_lower_name`]。
    /// 他のビットは 0（列ファイルの検証が確かめる）。
    pub(crate) flags: u8,
    pub(crate) pad: [u8; 3],
}

// SAFETY: `#[repr(C)]` の `u32` 2 つ・`u8`・`[u8; 3]` から成る。パディングを持たず（12 B）、
// どのビットパターンも正当な値である。
unsafe impl crate::columns::Pod for CompactEntry {}

// パディングが無いこと（`Pod` の要件）を大きさで固定する。フィールドを足して 12 B を外れたら、ここで
// コンパイルが止まる（列ファイルの版も上げる）。
const _: () = assert!(std::mem::size_of::<CompactEntry>() == 12);

/// [`CompactEntry::flags`] の bit0。
pub(crate) const FLAG_IS_FOLDER: u8 = 1;
/// [`CompactEntry::flags`] の bit1。
pub(crate) const FLAG_FILE_NAME_IS_LOWER_NAME: u8 = 2;

impl CompactEntry {
    pub(crate) fn new(parent: u32, aux: u32, is_folder: bool) -> Self {
        Self {
            parent,
            aux,
            flags: if is_folder { FLAG_IS_FOLDER } else { 0 },
            pad: [0; 3],
        }
    }

    #[inline]
    pub(crate) fn is_folder(&self) -> bool {
        self.flags & FLAG_IS_FOLDER != 0
    }

    /// 真なら `lower_file_names[i]` の内容が `lower_names[i]` と同一であり、索引は前者の
    /// `Box<str>` を持たない（`None` に潰してある）。読み替えは `SearchEngine::entry_view`
    /// の 1 点だけで行う。
    ///
    /// **読み手はもう 1 つある**——`SearchEngine::score_one_entry` が、`.` を含むクエリで
    /// 同じ文字列を 2 度照合しないためにこれを見る（#1281）。この読み手は結果を変えない——
    /// 立っていれば `entry_view` が既に file name を `lower_name` へ読み替えており、照合を
    /// 飛ばしても同じ値を捨てるだけである（同一なのに偽なら、照合が 1 回多いだけ）。
    ///
    /// **`is_folder` から推論してはならない。** 実データでは folder の 100% がこれに当たるが、
    /// それは indexer の名前導出規則の帰結であって `SearchEngine::new` が受け取る
    /// `AppEntry` の性質ではない。フラグは構築時に**測った**結果であり（`build.rs` の `assemble`）、
    /// 外れた入力は文字列を持ち続けるだけで結果は変わらない（[`PathStore::sorted_by_path`]
    /// と同じ形である）。
    ///
    /// **このビットは場所を取らない**——`u32`×2 の後ろの 4 バイトに収まり、`CompactEntry` は 12 B の
    /// ままである。3 つの variant を持つ `enum` で `lower_file_names` 側に持たせる案は採らない（列が
    /// 1 本増える）。
    #[inline]
    pub(crate) fn file_name_is_lower_name(&self) -> bool {
        self.flags & FLAG_FILE_NAME_IS_LOWER_NAME != 0
    }

    /// [`Self::file_name_is_lower_name`] を `same` にした値を返す（ほかのビットは変えない）。
    /// 旧版の列ファイルから派生の列を導き直す経路（`crate::indexer` の `rederive_derived_columns`）が、
    /// 所有へ写した列で立て直すのに使う。立てる向きも落とす向きもある。
    pub(crate) fn with_file_name_is_lower_name(mut self, same: bool) -> Self {
        if same {
            self.flags |= FLAG_FILE_NAME_IS_LOWER_NAME;
        } else {
            self.flags &= !FLAG_FILE_NAME_IS_LOWER_NAME;
        }
        self
    }
}

/// 索引全体のパス表現。`SearchEngine` が `Vec<AppEntry>` の代わりに持つ。
pub(super) struct PathStore {
    /// 本体は列ファイルを指し、PATH エントリは末尾に足す（`crate::columns`）。
    entries: SegVec<CompactEntry>,
    /// 表示名。**[`IndexTree`] のアリーナをそのまま受け取る**（`adopt` は move であり、
    /// 1 バイトも写さない）。要素ごとの `Box<str>` を持たないのが要点で、詳細は
    /// [`NameArena`] の doc。
    names: NameArena,
    /// 拡張子とフルパスを同居させた intern 表（0 番は空文字で固定）。
    ///
    /// 同居させるのは、組み立ての最後の 1 段（根）が必ずここを引くためである。
    /// 別テーブルにして二分探索させると、**全エントリの組み立てにその探索が乗る**。
    table: Vec<Box<str>>,
    /// **先頭から何件まで**が `target_path` のバイト順に並んでいるか。
    /// **仮定ではなく構築時の実測である**（正本は [`crate::index_tree::IndexTree`] の同名フィールド）。
    ///
    /// この範囲の中では index の順序がフルパスのバイト順と**厳密に**一致するので、
    /// [`Self::cmp_paths`] は組み立てずに index を比べるだけでよい（`sort_entries_canonical` は
    /// 第 1 キーが `target_path` であり、dedup により `target_path` は一意ゆえ第 1 キーだけで
    /// 全順序が決まる）。範囲の外を含む比較は組み立てて比べる経路へ落ち、結果は変わらない。
    ///
    /// **狭義の単調増加でなければならない**——重複を許すと同じパスの 2 件へ index 比較が
    /// `Less`/`Greater` を返し、`Equal` が返らなくなる（判定は `build` のコメント）。
    ///
    /// **「本番は必ず整列している」という文書上の契約に寄りかからない**のが要点である
    /// ——`SearchEngine::new` は任意順を受け取れるので、契約にすると破れたとき静かに
    /// 順序が変わる。測って持てば、破れた入力は遅い経路を通るだけになる。
    ///
    /// **列ファイルから組むときは、書いた時点の実測をファイルから読む**（#1563）。
    /// 検証するのは件数以下であることだけで、整列は測り直さない（全件のパスを組み立てる費用が
    /// 起動に乗る）。ファイルが偽の値を持つと、変わるのは同じスコアのエントリの並びだけである。
    sorted_prefix_len: usize,
    /// 構築ごとに一意な世代（[`NEXT_GENERATION`] から振る）。[`PathCursor`] が索引の
    /// 切り替わりを見分けるのに使う（理由は [`PathCursor`] の doc）。
    ///
    /// **アドレスで代用しない**——`SearchEngine` は move され、旧索引を解放した跡に新索引が
    /// 置かれうる（ABA）。**構築後に親子関係・名前・`table` を書き換える口を足すなら、そこで
    /// 世代も進める**（機械的な検知は無い）。
    generation: u64,
    /// `i` のビットは、`i` が根でなく、自分の 1 段（名前と拡張子）がどちらも ASCII で `\` も `/` も含まないこと
    /// （[`segment_is_plain`]）。パスクエリの近道（[`PathCursor::boundary_match`]）が、葉ごとにバイトを走査する代わりに読む（#1647）。
    ///
    /// **ディスクに持たず、組むたびに求める**（[`plain_segment_bits`]）。列ファイルの版を上げずに済ませるためで、
    /// 費用はロードに乗る（`PERFORMANCE.md` の #1647 の節）。**長さは `entries` と常に等しい**——[`Bits::get`] は
    /// 範囲外で黙って `false` を返しうる。
    plain_segments: Bits,
}

/// 1 段（名前か拡張子）が ASCII で、`\` も `/` も含まないか。含めば正規化キーでの区切りの位置が変わり、
/// 非 ASCII なら合成（NFC）が当たりうるので、どちらも近道を使わない（[`with_parent_match`]）。
fn segment_is_plain(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii() && b != b'\\' && b != b'/')
}

/// [`PathStore::plain_segments`] を全件ぶん求める。
///
/// 拡張子は `table` の添字ごとに 1 度だけ判定する。名前は 64 件（ビット列の 1 語）ずつ並列に舐める——起動のたびに
/// 全件の名前を 1 パス舐めるので、費用はロードの壁時計に乗る。
fn plain_segment_bits(
    entries: &SegVec<CompactEntry>,
    names: &NameArena,
    table: &[Box<str>],
) -> Bits {
    use rayon::prelude::*;

    let table_plain: Vec<bool> = table.iter().map(|s| segment_is_plain(s)).collect();
    let n = entries.len();
    let words = (0..n.div_ceil(64))
        .into_par_iter()
        .map(|w| {
            let mut word = 0u64;
            for i in w * 64..n.min(w * 64 + 64) {
                let e = &entries[i];
                if e.parent != NO_PARENT
                    && table_plain[e.aux as usize]
                    && segment_is_plain(names.get(i))
                {
                    word |= 1u64 << (i % 64);
                }
            }
            word
        })
        .collect();
    Bits::from_words(words, n)
}

/// [`PathStore::generation`] の採番元。1 から振る（0 は [`PathCursor::new`] の初期値）。
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

impl PathStore {
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn get(&self, i: usize) -> &CompactEntry {
        &self.entries[i]
    }

    /// `i` の [`CompactEntry::file_name_is_lower_name`] を立てる。
    ///
    /// **判定はここでしない**——フラグの意味は派生文字列（`lower_names` / `lower_file_names`）に
    /// あり、`PathStore` はそれらを知らない。記憶域だけをここが持ち、何を立てるかは
    /// `build.rs` の `assemble` が決める。
    pub(super) fn mark_file_name_is_lower_name(&mut self, i: usize) {
        self.entries.tail_mut(i).flags |= FLAG_FILE_NAME_IS_LOWER_NAME;
    }

    /// `i` の表示名。**アリーナの切り出しである**（[`NameArena::get`]）。
    #[inline]
    pub(super) fn name_at(&self, i: usize) -> &str {
        self.names.get(i)
    }

    /// 表示名の連結バイト列（存在判定専用・[`crate::index_tree::NameArena::blob`] の doc が正本）。
    pub(super) fn names_blobs(&self) -> [&str; 2] {
        self.names.blobs()
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.entries.shrink_to_fit();
        self.names.shrink_to_fit();
        self.table.shrink_to_fit();
        self.plain_segments.shrink_to_fit();
    }

    /// `i` の [`Self::plain_segments`] のビット（**テスト専用**）。根のビットは近道の返り値に現れないので、
    /// ビットそのものを読む口が要る（`search/tests/path.rs` の `plain_segment_bits_match_byte_scan`）。
    #[cfg(test)]
    pub(super) fn plain_segment_at(&self, i: usize) -> bool {
        assert_eq!(self.plain_segments.len(), self.entries.len());
        self.plain_segments.get(i)
    }

    /// 整列している範囲を 0 へ潰す（**A/B 検知器専用**）。
    ///
    /// [`Self::cmp_paths`] の高速路を殺した「同じ索引」を作るための口である——
    /// 結果が集合・順序とも変わらないことを実 index 全件で突き合わせるのに要る
    /// （`search/tests/path.rs` の `sorted_prefix_fast_path_changes_nothing_over_real_index`）。
    /// **製品から呼べてはならない**ので `#[cfg(test)]` で締める。
    #[cfg(test)]
    pub(super) fn force_unsorted_for_test(&mut self) {
        self.sorted_prefix_len = 0;
    }

    /// 余剰容量の検知器（`search/tests/build.rs`）が読む確保量。
    /// 余剰は検索結果を変えないため、挙動テストでは検出されない。
    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.entries.tail_capacity()
    }

    /// 常駐ヒープの内訳を数えて `rows` へ積む（計測専用・勘定の規約は `search/footprint.rs`
    /// の `//!`）。**自分の内側は自分で数える**——フィールドは private ゆえ、外から数えると
    /// 表現を変えるたびに数え方も外で直すことになる。
    pub(super) fn footprint_rows(&self, rows: &mut Vec<FootprintRow>) {
        // **`..` を書かない**（理由は `SearchEngine::footprint_rows`）。`sorted_prefix_len` は
        // `usize` ゆえヒープを持たないが、束縛して捨てる形にすることで網羅性は保たれる。
        let Self {
            entries,
            names,
            table,
            sorted_prefix_len: _,
            generation: _,
            plain_segments,
        } = self;
        // **アリーナは 2 行に割る。** 連結バイト列と切り出しのオフセットは削減の効き方が違う
        // ——前者は表現を変えても減らず（同じ文字が居る）、後者はアリーナ化で新しく足した額
        // である。1 行にまとめると「何を払って何を得たか」が読めなくなる。
        let (blob_bytes, offsets_bytes) = names.footprint_bytes();
        rows.push(FootprintRow {
            label: "PathStore: names（アリーナの連結バイト列）",
            bytes: blob_bytes,
            blocks: usize::from(blob_bytes > 0),
            count: names.len(),
        });
        rows.push(FootprintRow {
            label: "PathStore: names（アリーナのオフセット）",
            bytes: offsets_bytes,
            blocks: usize::from(offsets_bytes > 0),
            count: names.len() + 1,
        });
        rows.push(vec_body::<CompactEntry>(
            "PathStore: entries（Vec 本体）",
            entries.tail_capacity(),
        ));
        rows.push(boxed_strs(
            "PathStore: table（親不在のフルパス + 拡張子）",
            table.iter().map(|s| &**s),
        ));
        rows.push(vec_body::<Box<str>>(
            "PathStore: table（Vec 本体）",
            table.capacity(),
        ));
        let plain_bytes = plain_segments.footprint_bytes();
        rows.push(FootprintRow {
            label: "PathStore: plain_segments（ビット列）",
            bytes: plain_bytes,
            blocks: usize::from(plain_bytes > 0),
            count: plain_segments.len(),
        });
    }

    /// `i` のフルパスを**原文のまま**組み立てる（小文字化も `/` → `\` 変換も trim もしない）。
    ///
    /// 結果は元の `AppEntry.target_path` とバイト一致する。合成 fixture での保証は
    /// `search/tests/path.rs` の `path_store_cursor_matches_full_rebuild` が常に持ち、実データの
    /// 全件での照合は同ファイルの `path_store_raw_matches_target_path_over_real_index` が
    /// 受け持つ——**後者は `#[ignore]` で、原文をファイルシステムの走査から取る**（理由は
    /// [`raw_path_into`] の doc）。開発機で明示的に走らせる corpus であって保証ではない。
    ///
    /// **規則は [`raw_path_into`] が唯一持つ。** ディスク側の並べ方（[`IndexTree`]）も同じ
    /// 実装を通るので、両者がずれることは表現できない。
    pub(super) fn raw_into(&self, buf: &mut String, i: usize) {
        raw_path_into(self, buf, i);
    }

    /// `i` の正規化キー（`normalize_entry_key` と同じ規則）を組み立てる。
    ///
    /// **組み立ててから正規化する二段払いにはしない**——正規化バッファへ直接書き出す 1 パスで
    /// あり、増分は段数ぶんの読みだけである。規則の正本は
    /// [`crate::indexer::normalize_entry_key_into`] である。
    ///
    /// **製品はこれを呼ばない**——全件走査は [`PathCursor`] が祖先のチェーンを持ち回る形で組み立てる。
    /// ここに残すのは**カーソルの正しさを固定する参照実装**としてであり、チェーンの状態に依らない
    /// この素直な形と 1 バイトも違わないことを `path_store_cursor_matches_full_rebuild` が
    /// 順・逆順・乱順の 3 通りで検証する（カーソルは最適化であって意味の変更ではない）。
    #[cfg(test)]
    pub(super) fn normalized_into(&self, buf: &mut String, i: usize) {
        let (root, chain, depth) = walk_to_root(self, i);
        buf.clear();
        self.push_own_segment(buf, root);
        for d in (0..depth).rev() {
            push_separator(buf);
            self.push_own_segment(buf, chain[d] as usize);
        }
        // ASCII の小文字化はここで 1 回だけ当てる。
        buf.make_ascii_lowercase();
    }

    /// `i` 自身のセグメントを正規化キーの規則で**追記**する（ASCII の小文字化は呼び出し側）。
    ///
    /// 正規化キーの 1 段の書き方。[`Self::key_tail_into`]・参照実装の `normalized_into`・[`PathCursor`] の根が
    /// ここを通る（カーソルの `materialize` だけは根でない段を直に書く。理由は同メソッド）。根だけ `trim` する
    /// （現物の `normalize_entry_key` は全体へ当てるが、末尾側は最終セグメントが担う）。
    #[inline]
    fn push_own_segment(&self, buf: &mut String, i: usize) {
        for part in self.own_segment_parts(i) {
            push_segment(buf, part);
        }
    }

    /// `i` 自身のセグメントを作る 2 片（`/` → `\` と小文字化の前）。根は前後の空白を落とした 1 片、
    /// それ以外は名前と拡張子。キーを書く [`Self::push_own_segment`] と、キーを書かずにオートマトンへ
    /// 流す `PathCursor::parent_match` が共有する。
    #[inline]
    fn own_segment_parts(&self, i: usize) -> [&str; 2] {
        let entry = &self.entries[i];
        let aux = &self.table[entry.aux as usize];
        if entry.parent == NO_PARENT {
            [aux.trim(), ""]
        } else {
            [self.names.get(i), aux]
        }
    }

    /// `i` の正規化キーの末尾セグメント（[`key_tail`]）を、フルパスを組み立てずに `buf` へ書いて返す。
    ///
    /// キーは「祖先の部分 + 区切り + 自分のセグメント」なので、末尾セグメントは自分のセグメントの
    /// 最後の `\` より後（無ければ全体）である。セグメントが空なら、キーは `\` で終わるので
    /// 末尾セグメントも空になり、ここも空を返す。
    pub(super) fn key_tail_into<'b>(&self, buf: &'b mut String, i: usize) -> &'b str {
        buf.clear();
        self.push_own_segment(buf, i);
        buf.make_ascii_lowercase();
        key_tail(buf)
    }

    /// 2 件のフルパスを**原文のバイト列として**比べる（`ScoredEntry` の最終 tie-break）。
    ///
    /// **セグメント単位で比べてはならない。** 区切り `\`(0x5C) は `-`(0x2D) や `.`(0x2E) より
    /// 大きいため、`C:\a-x\bin` はバイト順では `C:\a\bin` より前に来る。セグメント単位だと
    /// 逆になり、結果の並びが静かに変わる（検知器は `search/tests/ranking.rs` の
    /// `search_result_order_is_stable_across_target_path_representations`）。
    ///
    /// 組み立ては tie が `path` まで落ちたときだけ走る（score / last_launched / lower_name が
    /// すべて等しい場合）。バッファはスレッドローカルで、`Ord` の全順序契約は組み立てが
    /// 決定的であることから保たれる。
    pub(super) fn cmp_paths(&self, a: usize, b: usize) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        // 整列している範囲の中なら、index の順序がフルパスのバイト順と一致する
        // （[`Self::sorted_prefix_len`]）。**これは効き所である**——`c:\` のような全件が同スコアに
        // なるクエリでは tie-break が総当たりで発火し、1 回ごとに両辺を組み立て直すと走査全体を
        // 支配する（実運用点で p50 の 34%・`PERFORMANCE.md`）。
        //
        // **`sorted_prefix_len == len()` を要求してはならない。** PATH マージは末尾へ 100 件
        // 足すだけなので全体の整列は崩れるが、**312,108 件ぶんの範囲は残っている**——そこを
        // 捨てると比較の 99.97% が組み立てへ落ちる。
        if a < self.sorted_prefix_len && b < self.sorted_prefix_len {
            return a.cmp(&b);
        }
        CMP_BUFS.with(|cell| {
            let (lhs, rhs) = &mut *cell.borrow_mut();
            self.raw_into(lhs, a);
            self.raw_into(rhs, b);
            lhs.as_str().cmp(rhs.as_str())
        })
    }

    /// [`Self::sorted_by_path`] の実効値（**計測ハーネス専用の観測口**）。
    ///
    /// 製品はこれを読んで分岐しない——分岐は [`Self::cmp_paths`] の内側に閉じている。
    /// 在るのは、**計測コードが「速い経路と遅い経路のどちらを測ったか」を出力に添えられるようにする
    /// ため**である。フラグは構築時の実測であって契約ではないので、添えなければその計測値は読めない。
    pub(super) fn sorted_by_path(&self) -> bool {
        self.sorted_prefix_len == self.entries.len()
    }

    /// 先頭から何件までがフルパスのバイト順に並んでいるか（**計測ハーネスと検知器のため**）。
    ///
    /// 契約は [`Self::cmp_paths`] の doc。
    #[cfg(test)]
    pub(super) fn sorted_prefix_len(&self) -> usize {
        self.sorted_prefix_len
    }

    /// `i` のフルパスを新しい `String` として返す（**テスト専用**）。
    ///
    /// **製品はこれを呼ばない**——空の `String` から段ごとに書き足すので、容量が伸びるたびに
    /// 確保する。結果の組み立ては使い回しのバッファから長さちょうどで写す形
    /// （`scoring::result_at`）を通る。
    #[cfg(test)]
    pub(super) fn to_path(&self, i: usize) -> String {
        let mut buf = String::new();
        self.raw_into(&mut buf, i);
        buf
    }
}

/// 索引側の並べ方（1 件 12 B の構造体の列）を [`raw_path_into`] へ差し出す。
///
/// **単型化されるので、辿る段はこれまでどおり [`CompactEntry`] のフィールドを直接読む形へ
/// コンパイルされる**——`parent` と `name` が同じキャッシュラインに載る利得は失われない
/// （[`CompactEntry`] の doc がその測定を持つ）。
impl TreeNodes for PathStore {
    #[inline]
    fn parent_of(&self, i: usize) -> u32 {
        self.entries[i].parent
    }
    #[inline]
    fn aux_of(&self, i: usize) -> u32 {
        self.entries[i].aux
    }
    #[inline]
    fn name_of(&self, i: usize) -> &str {
        self.names.get(i)
    }
    #[inline]
    fn table_str(&self, id: u32) -> &str {
        &self.table[id as usize]
    }
    #[inline]
    fn node_count(&self) -> usize {
        self.entries.len()
    }
}

/// 直前に載せた祖先のチェーンを持ち回るカーソル。
///
/// **寿命は走査ではなくスレッドである**（[`with_cursor`] がスレッドローカルに置く）。
/// そのため、カーソルは索引の差し替えをまたいで残る。チェーンが有効なのは同じ索引の中だけ
/// なので、索引が替わったら [`PathStore::generation`] の違いで見分け、チェーンを捨てる（#1442）。
///
/// **索引はソート順に並んでいるので、隣り合うエントリは祖先をほぼ共有する。** 毎回根まで
/// 辿って全部書き直すと、共有している部分を何度も書き直すことになる。チェーンを持ち回れば、
/// 大半のエントリは**チェーンを巻き戻して 1 段だけ積む**だけで済む。
///
/// 親がチェーンに載っているかの判定は `u32` の線形走査（高々 [`crate::index_tree::CHAIN_CAP`] 個・実測の深さは平均
/// 6.05 段）であり、メモリを追いかけない。外れたときは、チェーンに載っている最も深い祖先から
/// 積み足す（載っていなければ根から作り直す）。ソート順では `a\b c`・`a\b.txt` が `a\b` とその子の
/// 間に挟まるので、子の番で親が外れていることは多い。**順序が乱れた入力でも、索引をまたいでも、
/// 結果は変わらない**（速さだけが落ちる）。
///
/// **チェーンに載せることと、正規化キーを `buf` に書くことは分けてある**（#1635）。パスクエリの近道
/// （[`with_parent_match`]）は親をチェーンに載せるが、キーは要らない。`buf` に書くのは、キーを貸す
/// [`Self::normalized`] が呼ばれたときだけで、まだ書いていない段（`written` より深い段）を書き足す。
///
/// チェーンの各段は、パスクエリの needle を照合オートマトンに流した状態（`SegMatch`）も持つ
/// （[`with_parent_match`]）。状態は needle ごとの値なので、求めた検索の通し番号を添え、番号が
/// 違えば求め直す。
///
/// 効く根拠は構築側と同じ性質である——`PathStore::build` で親解決の照合表を「直前の親の
/// 使い回し」に替えたとき 152 → 23 ms になった。
pub(super) struct PathCursor {
    /// チェーンの先頭 `written` 段の正規化キー。
    buf: String,
    /// いまのチェーン。先頭が根で、末尾が直前に載せたエントリ。
    /// index はすべて、`generation` が示す索引に属する。
    stack: Vec<ChainSeg>,
    /// `buf` に書いてある段の数。**`written > 0` なら `buf.len() == stack[written - 1].len` である**
    /// ——巻き戻しは `len` を信じて `buf` を切り詰めるので、ずれるとキーが黙って壊れる
    /// （`search/tests/path.rs` の `path_cursor_materializes_lazily_between_shortcut_and_normalized`）。
    written: usize,
    /// `stack` を組み立てた索引の [`PathStore::generation`]。0 は、まだどの索引も見ていないことを表す。
    generation: u64,
}

/// チェーンの 1 段。
#[derive(Clone, Copy)]
struct ChainSeg {
    index: u32,
    /// その段まで書いた時点の `buf` の長さ。**`written` より浅い段でだけ有効である。**
    len: u32,
    /// `state` を求めた検索の通し番号（`QueryPlan::path_split`）。0 はまだ求めていない。
    match_id: u64,
    /// この段のキーに needle を流した状態。
    state: SegMatch,
}

impl ChainSeg {
    fn new(index: usize) -> Self {
        Self {
            index: index as u32,
            len: 0,
            match_id: 0,
            state: SegMatch::Poison,
        }
    }
}

/// 段のキー `K` に、パスクエリの needle の照合オートマトン（[`PathAutomaton`]）を流した状態（#1635）。
#[derive(Clone, Copy, Debug)]
enum SegMatch {
    /// `K` が ASCII でない。近道を使わない（キーを組み立て、合成〈NFC〉してから照合する経路へ戻す）。
    Poison,
    /// `K` が needle を含む（値は最初の出現の位置）。
    Found(u32),
    /// `K` は needle を含まない。`q` は `front(K)`（`K` が `\` で終わればそれを除いたもの）を流した状態、
    /// `front_len` はその長さ。子のキーは `front(K)` の後に `\` と子の 1 段を継いだものになる
    /// （[`crate::index_tree::push_separator`] の規則）。
    Run { q: u32, front_len: u32 },
}

/// パスクエリの needle の照合オートマトン（KMP の DFA）。検索 1 回に 1 度だけ作る（`QueryPlan::path_split`）。
///
/// 親の照合状態をこの状態で持つと、子の段の状態は、親の状態に子の 1 段のバイトだけを流して求まる。
/// 子を持つフォルダごとにキー全体を組み立てて `find` する仕事が、段の長さに比例する仕事に替わる。
///
/// 表は行 `m`（needle の長さ）・列 256 で、要素は次の状態である。`m` に届いたら（一致したら）先へは
/// 流さないので、行 `m` は持たない。
pub(super) struct PathAutomaton {
    m: usize,
    table: Vec<u16>,
}

// 表の要素は `u16` で、状態 `m` まで入る。
const _: () = assert!(PathAutomaton::MAX_NEEDLE_LEN < u16::MAX as usize);

impl PathAutomaton {
    /// 作る needle の長さの上限。表は `m × 256 × 2` B なので、貼り付けた長いクエリで打鍵ごとに大きな
    /// 表を作らない。超えた needle では近道を使わない（結果は変わらない・
    /// `search/tests/path.rs` の `path_boundary_falls_back_when_needle_is_too_long_for_automaton`）。
    pub(super) const MAX_NEEDLE_LEN: usize = 1024;

    /// needle `n` のオートマトン。`n` が空か [`Self::MAX_NEEDLE_LEN`] を超えるなら `None`。
    pub(super) fn new(n: &[u8]) -> Option<Self> {
        let m = n.len();
        if m == 0 || m > Self::MAX_NEEDLE_LEN {
            return None;
        }
        let mut table = vec![0u16; m * 256];
        table[usize::from(n[0])] = 1;
        // `x` は、`n[1..j]` を流したときの状態（不一致のときに戻る先の行）。
        let mut x = 0usize;
        for j in 1..m {
            let (row_x, row_j) = (x * 256, j * 256);
            table.copy_within(row_x..row_x + 256, row_j);
            table[row_j + usize::from(n[j])] = (j + 1) as u16;
            x = usize::from(table[row_x + usize::from(n[j])]);
        }
        Some(Self { m, table })
    }

    #[inline]
    fn next(&self, q: usize, b: u8) -> usize {
        usize::from(self.table[q * 256 + usize::from(b)])
    }

    /// `st` の段に、子の 1 段 `parts`（名前と拡張子。根なら `lead_sep` を偽にして根の 1 段）を継いだ段の状態。
    ///
    /// 流すバイトは正規化キーに書くバイトと同じにする——`/` は `\`、ASCII は小文字（[`push_segment`] の
    /// ASCII の規則の写しである。`buf` へ書かずに流すために写してある。一致は `search/tests/path.rs` の
    /// `path_boundary_automaton_matches_reference_exhaustively` が、正規化キーと照らして守る）。
    #[inline]
    fn feed(&self, st: SegMatch, lead_sep: bool, parts: [&[u8]; 2]) -> SegMatch {
        // **一致した後も、段が ASCII でなければ近道を使わない。** 合成は `\` をまたがないが、出現の直後に
        // 結合文字が続けば、合成で一致そのものが消える（`c:\e` と `C:\e` + U+0301）。
        let ascii = || parts[0].is_ascii() && parts[1].is_ascii();
        let (mut q, front_len) = match st {
            SegMatch::Poison => return st,
            SegMatch::Found(_) => return if ascii() { st } else { SegMatch::Poison },
            SegMatch::Run { q, front_len } => (q as usize, front_len as usize),
        };
        let mut off = front_len;
        // 最後に流したバイトが `\` なら、`front` はその手前である（キーが `\` で終わる段）。
        let mut before_last = q;
        let mut last_is_sep = false;
        let sep: &[u8] = if lead_sep { b"\\" } else { b"" };
        for part in [sep, parts[0], parts[1]] {
            for &b in part {
                if !b.is_ascii() {
                    return SegMatch::Poison;
                }
                let b = if b == b'/' {
                    b'\\'
                } else {
                    b.to_ascii_lowercase()
                };
                before_last = q;
                q = self.next(q, b);
                off += 1;
                if q == self.m {
                    let found = SegMatch::Found((off - self.m) as u32);
                    return if ascii() { found } else { SegMatch::Poison };
                }
                last_is_sep = b == b'\\';
            }
        }
        let (q, front_len) = if last_is_sep {
            (before_last, off - 1)
        } else {
            (q, off)
        };
        SegMatch::Run {
            q: q as u32,
            front_len: front_len as u32,
        }
    }

    /// 段の状態から、子の照合に使う形（[`ParentMatch`]）を導く。`head_len` は needle の最後の `\` の位置。
    /// `None` は近道を使わないことを表す。
    ///
    /// `Boundary` の条件は「`front(K)` が `h`（needle の最後の `\` より前）で終わる」である。KMP の DFA では、
    /// `\` を流した次の状態は「`front(K)` の接尾辞である needle の接頭辞のうち、次が `\` のものの最長 + 1」
    /// になる。needle の `\` はどれも `|h|` 以下にあり、最も後ろが `|h|` なので、次の状態が `|h| + 1` に
    /// なるのは `h` が接尾辞のときだけである（`h` が自己重複しても成り立つ）。
    #[inline]
    fn parent_match(&self, st: SegMatch, head_len: usize) -> Option<ParentMatch> {
        match st {
            SegMatch::Poison => None,
            SegMatch::Found(pos) => Some(ParentMatch::Found(pos as usize)),
            SegMatch::Run { q, front_len } => {
                Some(if self.next(q as usize, b'\\') == head_len + 1 {
                    ParentMatch::Boundary(front_len as usize - head_len)
                } else {
                    ParentMatch::Miss
                })
            }
        }
    }
}

/// 親の照合状態を使う近道へ渡す、パスクエリの needle（`QueryPlan::boundary_needle` が作る）。
pub(super) struct BoundaryNeedle<'a> {
    /// 検索 1 回ごとの通し番号。
    pub(super) search_id: u64,
    /// needle の照合オートマトン（`QueryPlan::path_split`）。
    pub(super) automaton: &'a PathAutomaton,
    /// needle の最後の `\` より前。
    pub(super) head: &'a [u8],
    /// needle の最後の `\` より後。
    pub(super) tail: &'a [u8],
}

impl PathCursor {
    pub(super) const fn new() -> Self {
        Self {
            buf: String::new(),
            stack: Vec::new(),
            written: 0,
            generation: 0,
        }
    }

    /// `i` の正規化キーを組み立てて貸す。チェーンの状態に依らない素直な組み立て（`PathStore::normalized_into`・`cfg(test)`）と**必ず同じバイト列**を
    /// 返す（差し替えは最適化であって意味の変更ではない）。
    ///
    /// **記録側（`normalize_entry_key`）と 1 バイトも違わないことがここの契約である**——ずれると
    /// 履歴照合が黙って外れる（クラッシュせず検索結果も返り、ブーストだけが消える）。合成 fixture
    /// での検証は `search/tests/path.rs` の `path_store_cursor_matches_full_rebuild`（順・逆順・
    /// 乱順）、実 `index.bin` の全件での照合は同ファイルの
    /// `path_store_cursor_matches_normalize_entry_key_over_real_index`（**実インデックスが無ければ
    /// 自動スキップ**）。索引をまたぐ場合は `path_store_cursor_discards_chain_across_stores`、近道と
    /// 交互に呼ぶ場合は `path_cursor_materializes_lazily_between_shortcut_and_normalized`。
    pub(super) fn normalized(&mut self, store: &PathStore, i: usize) -> &str {
        self.load(store, i);
        self.materialize(store);
        &self.buf
    }

    /// `i` をチェーンの末尾に載せる（`buf` には書かない）。
    fn load(&mut self, store: &PathStore, i: usize) {
        // 索引が替わっていたらチェーンを捨てる。**根の分岐より前に置く**（根の分岐も世代を
        // 記録する必要がある・`path_store_cursor_discards_chain_across_stores` の系列 2）。
        // `with_cursor` ではなくここで見るのは、テストが `normalized` を直接呼ぶからである。
        if self.generation != store.generation {
            self.clear();
            self.generation = store.generation;
        }
        // 自分がもう載っている（近道が載せた親のキーを、履歴照合のために求め直す形など）。
        if let Some(pos) = self.position(i) {
            self.truncate_to(pos);
            return;
        }
        let parent = store.entries[i].parent;
        if parent == NO_PARENT {
            self.load_root(i);
            return;
        }
        match self.position(parent as usize) {
            // 当たり: 親の段まで巻き戻す。共有している接頭辞は積み直さない。
            Some(pos) => self.truncate_to(pos),
            // 外れ: 載っている最も深い祖先まで巻き戻し、そこから積み足す。`chain[0]` は `i`
            // 自身なので下の `push` へ譲る。
            None => {
                let (root, chain, depth) = walk_to_root(store, i);
                let found = (1..depth).find_map(|d| Some((d, self.position(chain[d] as usize)?)));
                let from = match found {
                    Some((d, pos)) => {
                        self.truncate_to(pos);
                        d
                    }
                    None => {
                        self.load_root(root);
                        depth
                    }
                };
                for d in (1..from).rev() {
                    self.stack.push(ChainSeg::new(chain[d] as usize));
                }
            }
        }
        self.stack.push(ChainSeg::new(i));
    }

    /// 根 `root` だけのチェーンにする。
    fn load_root(&mut self, root: usize) {
        if self.stack.first().is_some_and(|s| s.index as usize == root) {
            self.truncate_to(0);
            return;
        }
        self.clear();
        self.stack.push(ChainSeg::new(root));
    }

    fn clear(&mut self) {
        self.buf.clear();
        self.stack.clear();
        self.written = 0;
    }

    /// `i` がチェーンの何段目に載っているか。
    #[inline]
    fn position(&self, i: usize) -> Option<usize> {
        self.stack.iter().rposition(|s| s.index as usize == i)
    }

    /// `pos` 段目より深い段を捨てる。`buf` は、書いた段を捨てるときだけ巻き戻す。
    #[inline]
    fn truncate_to(&mut self, pos: usize) {
        self.stack.truncate(pos + 1);
        if self.written > pos + 1 {
            self.written = pos + 1;
            self.buf.truncate(self.stack[pos].len as usize);
        }
    }

    /// まだ `buf` に書いていない段を書き足す。**小文字化は書き足した範囲だけに当てる**——
    /// 全体へ当て直すと、巻き戻しで節約したぶんを取り戻してしまう。
    fn materialize(&mut self, store: &PathStore) {
        for k in self.written..self.stack.len() {
            let idx = self.stack[k].index as usize;
            let start = if k == 0 {
                // チェーンの先頭は常に根である（根だけが `load_root` で先頭に積まれる）。
                // `written` が 0 に戻るのは `clear` だけで、`buf` もそこで空になっている。
                debug_assert!(self.buf.is_empty());
                store.push_own_segment(&mut self.buf, idx);
                0
            } else {
                push_separator(&mut self.buf);
                let start = self.buf.len();
                // 根でないことは分かっているので、`push_own_segment` の分岐を通さず直に書く
                // （全件走査で 1 段ごとに走るホットループである）。
                push_segment(&mut self.buf, store.names.get(idx));
                push_segment(&mut self.buf, &store.table[store.entries[idx].aux as usize]);
                start
            };
            self.buf[start..].make_ascii_lowercase();
            self.stack[k].len = self.buf.len() as u32;
        }
        self.written = self.stack.len();
    }

    /// [`with_parent_match`] の本体（テストがカーソルを直に持ち、走査順を変えて試せるように分けてある）。
    pub(super) fn boundary_match(
        &mut self,
        store: &PathStore,
        i: usize,
        needle: &BoundaryNeedle<'_>,
    ) -> Option<Option<usize>> {
        let entry = &store.entries[i];
        if entry.parent == NO_PARENT {
            return None;
        }
        if !store.plain_segments.get(i) {
            return None;
        }
        let state = self.parent_match(store, entry.parent as usize, needle)?;
        // 1 段のバイトを読むのは `Boundary` のときだけにする。`child_match` は `Found`・`Miss` では 1 段を読まないので、
        // 空のスライスを渡しても結果は同じである（0 件のクエリでは、ほぼ全件が `Miss` になる）。
        let (name, ext): (&[u8], &[u8]) = match state {
            ParentMatch::Boundary(_) => (
                store.names.get(i).as_bytes(),
                store.table[entry.aux as usize].as_bytes(),
            ),
            ParentMatch::Found(_) | ParentMatch::Miss => (&[], &[]),
        };
        Some(child_match(state, name, ext, needle.tail))
    }

    /// `parent` をチェーンに載せ、その親の照合状態を返す。状態がこの検索のものでない段は、
    /// この検索の状態を持つ最も深い段（無ければ根）から末尾まで、オートマトンに流して求め直す。
    fn parent_match(
        &mut self,
        store: &PathStore,
        parent: usize,
        needle: &BoundaryNeedle<'_>,
    ) -> Option<ParentMatch> {
        self.load(store, parent);
        let id = needle.search_id;
        let automaton = needle.automaton;
        let last = self.stack.len() - 1;
        if self.stack[last].match_id != id {
            let from = self.stack[..last]
                .iter()
                .rposition(|s| s.match_id == id)
                .map_or(0, |p| p + 1);
            let mut st = match from {
                0 => SegMatch::Run { q: 0, front_len: 0 },
                _ => self.stack[from - 1].state,
            };
            for (k, seg) in (from..).zip(&mut self.stack[from..=last]) {
                // チェーンの先頭（`k == 0`）は根で、区切りを前に置かない。
                let parts = store.own_segment_parts(seg.index as usize);
                st = automaton.feed(st, k > 0, parts.map(str::as_bytes));
                seg.state = st;
                seg.match_id = id;
            }
        }
        automaton.parent_match(self.stack[last].state, needle.head.len())
    }
}

/// パスクエリでの `i` の一致の位置を、`i` のキーを組み立てずに、親の照合状態から求める（#1631）。
///
/// `None` は近道を使えないことを表す。呼び出し側は、キーを組み立てて `find` する経路へ戻す
/// （戻すと結果は同じで、速さだけが落ちる）。`Some(None)` は一致しないこと、`Some(Some(pos))` は
/// 一致の位置である。近道を使うのは、根でなく、親のキーと自分の 1 段がどちらも ASCII で（合成〈NFC〉
/// が当たらない）、1 段が `\` も `/` も含まないときだけである。自分の 1 段の条件は、葉ごとに走査せず、構築時に
/// 求めたビット（[`PathStore::plain_segments`]）で判定する。正しさの論証は
/// [`crate::search::scoring::ParentMatch`] の doc が指す。
///
/// 借用の規則は [`with_cursor`] と同じで、入れ子にしてはならない（同じカーソルを借りる）。
pub(super) fn with_parent_match(
    store: &PathStore,
    i: usize,
    needle: &BoundaryNeedle<'_>,
) -> Option<Option<usize>> {
    CURSOR.with(|cell| cell.borrow_mut().boundary_match(store, i, needle))
}

/// スレッドローカルのカーソルで `i` の正規化キーを組み立て、`&str` として貸す。
///
/// **キーを組み立てて得る経路はここ 1 本である**（`search/scoring.rs` の `with_normalized_key` が
/// 唯一の呼び出し元で、検索の `score_one_entry` と空クエリの `recent_history` が共有する）。
/// パスクエリの照合は、キーを組み立てずに [`with_parent_match`] で済むことがある。
///
/// 借用は `f` の中に閉じる。**`f` の中からこの関数を再び呼んではならない**——`borrow_mut` の
/// 二重取得で panic する（誤りは沈黙せず落ちる）。
pub(super) fn with_cursor<R>(store: &PathStore, i: usize, f: impl FnOnce(&str) -> R) -> R {
    CURSOR.with(|cell| {
        let mut cursor = cell.borrow_mut();
        let key = cursor.normalized(store, i);
        f(key)
    })
}

thread_local! {
    /// 全件走査のカーソル。走査するスレッドごとに 1 本である（分割しない走査は呼び出し
    /// スレッドで、分割した走査は rayon の worker で走る）。走査は連続した index を順に舐めるので、
    /// スレッドごとにチェーンがウォームアップされる。索引の差し替えをまたぐときの扱いは、
    /// [`PathCursor`] の doc にある。
    static CURSOR: std::cell::RefCell<PathCursor> =
        const { std::cell::RefCell::new(PathCursor::new()) };

    /// tie-break の組み立て先。**2 本要る**——`cmp_paths` が両辺を同時に持つためである。
    /// 容量を再利用するのでウォームアップ後の確保は起きない。
    static CMP_BUFS: std::cell::RefCell<(String, String)> =
        const { std::cell::RefCell::new((String::new(), String::new())) };
}

/// 正規化キーの末尾セグメント（最後の `\` より後。`\` が無ければ全体）。
pub(super) fn key_tail(key: &str) -> &str {
    key.rfind('\\').map_or(key, |pos| &key[pos + 1..])
}

/// 1 セグメントを `/` → `\` だけ直して**追記**する（`clear` も `trim` も小文字化もしない）。
///
/// **ASCII は一括で動かす。** 1 文字ずつ `push` すると `String: Extend<char>` が毎回 UTF-8
/// 符号化の分岐を通り、実測で 2.5-3 倍遅くなる（[`crate::indexer::normalize_entry_key_into`]
/// が同じ理由で同じ形を取っている）。ASCII の小文字化は呼び出し側が最後に 1 回
/// `make_ascii_lowercase` でまとめて当てる。
///
/// **ASCII の規則（`/` → `\` と小文字化）の写しが [`PathAutomaton::feed`] にある**——キーを書かずに
/// バイトを流すためである。規則を変えたら両方を直す（一致は `search/tests/path.rs` の
/// `path_boundary_automaton_matches_reference_exhaustively` が守る）。
#[inline]
fn push_segment(buf: &mut String, s: &str) {
    if s.is_ascii() {
        let mut rest = s;
        while let Some(pos) = rest.find('/') {
            buf.push_str(&rest[..pos]);
            buf.push('\\');
            rest = &rest[pos + 1..];
        }
        buf.push_str(rest);
    } else {
        // 非 ASCII はここで小文字化まで済ませる。末尾の `make_ascii_lowercase` は ASCII
        // バイトしか触らないため、ここで書いた結果に二重適用しても変わらない（冪等）。
        for ch in s.chars() {
            if ch == '/' {
                buf.push('\\');
            } else {
                buf.extend(ch.to_lowercase());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 構築
// ---------------------------------------------------------------------------

impl PathStore {
    /// [`IndexTree`] を索引側の並べ方（1 件 12 B の構造体の列）へ組み替えて受け取る。
    ///
    /// **並べ方を変えるだけで、ツリーそのものは作り直さない。** 親と拡張子の解決は
    /// [`IndexTree::build`] が済ませてあり、`index.bin` から読んだツリーでは**保存した側が**
    /// 済ませてある——ここが「ディスクのツリー表現」がロードと構築の両方に効く理由である。
    ///
    /// **名前のアリーナは move で受け取る**——ディスクと索引で同じ表現ゆえ、1 バイトも
    /// 写さない。かつては 1 件ずつ `String` → `Box<str>` へ移していた（31 万件ぶんの
    /// 付け替え）。
    ///
    /// **長さの一致は、ツリーを組む口が保つ**（`IndexTree::build` は 1 件ずつ建て、ほかに組む口は
    /// `IndexTree::empty` だけである）。ここで `zip` が短い側で
    /// 黙って止まらないのはそのためであり、`zip` 自身が保証するのではない。
    pub(super) fn adopt(tree: IndexTree) -> Self {
        let OwnedTreeColumns {
            names,
            is_folder,
            parent,
            aux,
            table,
            sorted_prefix_len,
        } = tree.into_columns();
        debug_assert_eq!(names.len(), is_folder.len());
        debug_assert_eq!(names.len(), parent.len());
        debug_assert_eq!(names.len(), aux.len());
        let entries = is_folder
            .into_iter()
            .zip(parent)
            .zip(aux)
            // `file_name_is_lower_name` は `build.rs` の `assemble` が派生文字列を測ってから立てる。
            // ツリーは `target_path` の形しか知らないので判定できない。
            .map(|((is_folder, parent), aux)| CompactEntry::new(parent, aux, is_folder))
            .collect();
        let table: Vec<Box<str>> = table.into_iter().map(String::into_boxed_str).collect();
        // 製品の cache-miss では、この索引は列ファイルの形へ書き出して `from_parts` で組み直すので、ここで求めた分は
        // 捨てられる（`SearchEngine::into_column_file_form`）。テストの fixture はこの索引をそのまま使うので、省かない。
        let plain_segments = plain_segment_bits(&entries, &names, &table);
        Self {
            entries,
            names,
            table,
            sorted_prefix_len,
            // 要るのは値の一意性だけで、他のメモリ操作との順序づけは要らない（ゆえに `Relaxed`）。
            generation: NEXT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            plain_segments,
        }
    }

    /// 列ファイルを解析した列から組む（`crate::indexer::colfile`。列の長さと各不変条件は
    /// 呼び出し側の検証が確かめてある）。
    pub(crate) fn from_parts(
        entries: SegVec<CompactEntry>,
        names: NameArena,
        table: Vec<Box<str>>,
        sorted_prefix_len: usize,
    ) -> Self {
        // 列ファイルは名前の区切りを検証しない（`any_name_has_path_sep` は測るだけ）。区切り入りの段を近道から
        // 除くのは、ここで求めるビットである。
        let plain_segments = plain_segment_bits(&entries, &names, &table);
        Self {
            entries,
            names,
            table,
            sorted_prefix_len,
            generation: NEXT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            plain_segments,
        }
    }

    /// 列ファイルへ書く列を借りる（`crate::indexer::colfile`）。
    pub(crate) fn columns(&self) -> (&SegVec<CompactEntry>, &NameArena, &[Box<str>], usize) {
        (
            &self.entries,
            &self.names,
            &self.table,
            self.sorted_prefix_len,
        )
    }

    /// PATH エントリを根として末尾へ足す（[`IndexTree::extend_with_roots`] と同じ規則）。
    ///
    /// **世代を進める**——親子関係・名前・`table` を書き換えたので、[`PathCursor`] が持つ古い
    /// チェーンを捨てさせる（[`Self::generation`] の doc）。`sorted_prefix_len` には触れない
    /// （理由は `IndexTree::extend_with_roots`）。
    pub(super) fn extend_with_roots(&mut self, entries: &[AppEntry]) {
        if entries.is_empty() {
            return;
        }
        for entry in entries {
            self.table.push(entry.target_path.clone().into_boxed_str());
            self.names.push(&entry.name);
            self.entries.push(CompactEntry::new(
                NO_PARENT,
                (self.table.len() - 1) as u32,
                entry.is_folder,
            ));
            // 根のビットは偽（[`Self::plain_segments`]）。
            self.plain_segments.push(false);
        }
        debug_assert_eq!(self.plain_segments.len(), self.entries.len());
        self.generation = NEXT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// `Vec<AppEntry>` からツリーを建てて受け取る（テストの fixture 用）。
    ///
    /// **製品は通らない**——`SearchEngine` の全経路は `IndexTree` を受け取る形へ移った。
    ///
    /// ツリーを建てる規則そのものは [`IndexTree::build`] が持つ——`index.bin` へ書く側と
    /// ここが**同じ 1 つを通る**ことが、ディスクと索引でツリーが一致する根拠である。
    #[cfg(test)]
    pub(super) fn build(entries: Vec<AppEntry>) -> Self {
        Self::adopt(IndexTree::build(entries))
    }

    /// 名前 `i` だけを `name` に替えた索引を、列ファイルから組む口（[`Self::from_parts`]）で作り直す（検知器専用）。
    ///
    /// [`Self::build`] の経路は区切りを含む段を作らないが、列ファイルから組む経路は名前の区切りを
    /// 検証しない。その索引でも近道が区切りを含む段を避けることを確かめるのに要る
    /// （`search/tests/path.rs` の `path_boundary_falls_back_on_segments_with_separators`）。
    #[cfg(test)]
    pub(super) fn with_name_for_test(self, i: usize, name: &str) -> Self {
        let mut names = NameArena::new();
        for j in 0..self.names.len() {
            names.push(if j == i { name } else { self.names.get(j) });
        }
        Self::from_parts(self.entries, names, self.table, self.sorted_prefix_len)
    }
}
