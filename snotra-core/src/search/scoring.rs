//! 検索スコアリングと順位計算（マッチ方式・bitmask pre-filter・履歴加点・tie-break・
//! `BinaryHeap` 順序・所有 `SearchResult` 変換）を search.rs から分離（#600）。
//!
//! スコア階層 Prefix > Substring > Kana > Path > Fuzzy の基準は `mod score_tier`（直後の
//! `const _` がコンパイル時に全順序を強制）。`ScoredEntry::Ord` は better = `Ordering::Less`
//! で `BinaryHeap::peek()` = worst。候補選択・rayon fold/reduce・incremental cache 更新は
//! 親 `search.rs` に残す。`SearchEngine` の private 並列 Vec を子モジュールとして直接読む。

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use memchr::memmem::Finder;
use nucleo_matcher::{Config as MatcherConfig, Matcher, Utf32Str};
use rustc_hash::FxHashSet;

use crate::config::SearchHistoryNormalizationConfig;
use crate::history::HistoryStore;
use crate::query::compose_for_path_match;
use crate::ui_types::{IconSource, SearchResult};

use super::path_store::{CompactEntry, key_tail};
use super::{
    FOLDER_EXPANSION_WEIGHT, GLOBAL_WEIGHT, PathStore, QUERY_WEIGHT, QueryPlan, SearchEngine,
    SearchMode, SearchOptions,
};

/// マッチ種別ごとの基準スコア（全順序の不変条件を単一定義に集約）。
///
/// 実行時スコアは Prefix > Substring > Kana > Path > Fuzzy(nucleo) の全順序を保つ。
/// ここに置くのは各種別の**基準定数**のみ——直後の `const _` コンパイル時アサーションが
/// 基準定数の大小（`PREFIX_BASE > SUBSTRING_BASE > KANA_BASE > PATH_BASE`）を守る。
/// 位置ペナルティ（`- byte_pos`）・`.max(1)` 補正込みの実行時全順序は、既存の挙動テスト
/// （`kana_search_direct_match_ranks_above_kana_match` 等）が保証する。
/// Fuzzy は nucleo-matcher が独自スコアを返すため基準定数を持たない。
/// （命名: fold ボディのローカル変数 `score` との視覚的衝突を避け `score_tier` とする）
mod score_tier {
    /// Prefix マッチ: `PREFIX_BASE - lower_name.len()`（短い名前ほど高スコア）。
    pub const PREFIX_BASE: i64 = 10_000;
    /// Substring マッチ: `SUBSTRING_BASE - byte_idx`。
    pub const SUBSTRING_BASE: i64 = 5_000;
    /// Kana（migemo）マッチ: `KANA_BASE - byte_pos`（Substring より低い）。
    pub const KANA_BASE: i64 = 4_500;
    /// Path マッチ: `PATH_BASE - min(byte_pos, PATH_POS_CAP)`（Kana より低い）。クエリがパス区切り
    /// （`\` `/`）を含むとき、導出した正規化キー（`normalize_entry_key(target_path)` と同値）への
    /// Substring マッチで、name / file_name / kana がすべて不成立のときのフォールバックである。
    pub const PATH_BASE: i64 = 3_000;
    /// Path マッチの位置ペナルティ上限。
    pub const PATH_POS_CAP: i64 = 500;
}

/// 基準スコアの全順序 Prefix > Substring > Kana > Path をコンパイル時に強制する
/// （test ビルドに限らず全ビルドで検証。値を反転させる編集はビルドを止める）。
const _: () = {
    assert!(score_tier::PREFIX_BASE > score_tier::SUBSTRING_BASE);
    assert!(score_tier::SUBSTRING_BASE > score_tier::KANA_BASE);
    assert!(score_tier::KANA_BASE > score_tier::PATH_BASE);
    assert!(score_tier::PATH_BASE > 0);
    assert!(score_tier::PATH_POS_CAP > 0);
};

/// Fuzzy の照合に使う、スレッドごとに 1 組のツール（[`fuzzy_match_score`] を呼ぶスレッドに置かれる）。
struct FuzzyScratch {
    matcher: Matcher,
    /// 非 ASCII の haystack を UTF-32 へ展開する先（[`utf32_haystack`]）。容量を使い回すので、
    /// ウォームアップ後は候補ごとの確保が起きない。
    haystack: Vec<char>,
}

/// 照合器の設定。**照合器自身の折りたたみ（`normalize`）とケースフォールディング（`ignore_case`）は
/// 切る**——名前も needle も照合の入口（[`crate::query::normalize_for_match`]）で畳み済みであり、
/// 照合器は名前の側の字だけを畳み直して needle と食い違う（`normalize` は #1395、`ignore_case` は
/// #1593。`µ` が `µTorrent` に当たらなかった）。照合器は等号で比べる。
fn matcher_config() -> MatcherConfig {
    let mut config = MatcherConfig::DEFAULT;
    config.normalize = false;
    config.ignore_case = false;
    config
}

// D-5: one Matcher per thread that calls fuzzy_match_score, reused across calls on that thread.
// Matcher::new() is one alloc_zeroed of 133,120 B in nucleo-matcher 0.3.1 (measured 2026-10-24);
// thread_local avoids paying it per rayon chunk boundary or per folder filter call.
thread_local! {
    static MATCHER: RefCell<FuzzyScratch> = RefCell::new(FuzzyScratch {
        matcher: Matcher::new(matcher_config()),
        haystack: Vec::new(),
    });
}

/// `haystack` を照合器へ渡す形にする。**候補ごとには確保しない**——ASCII は借用し、非 ASCII は
/// `buf` の容量を使い回す（伸びるのは容量が足りないときだけ）。照合は照合へ進んだ候補ごとに走るので、
/// ここで確保すると候補の数だけ確保が乗る（pre-filter との順序の正本は
/// [`SearchEngine::score_one_entry`] の doc。額は `PERFORMANCE.md`「採用: 検索の候補ごとの確保をやめる」）。
///
/// **`Utf32String::from(haystack).slice(..)` と同じ値を返す**——`nucleo-matcher` 0.3.1 の
/// `From<&str>` を書き写した形である（一致は `search/tests/basic.rs` の
/// `utf32_haystack_matches_utf32_string_from` が固定する）。**0.3.1 では `Utf32Str::new` で
/// 代用してはならない**——非 ASCII でも書記素の先頭がすべて ASCII の文字列（`e` + 結合アクセント等）に
/// `Ascii` を返し、照合器への入力が変わる（スコアが静かに動く）。**版を上げてその一致が赤になったら、
/// まず上流の `From<&str>` / `Utf32Str::new` の側が変わったかを見る**——両者が揃っていれば、この
/// 関数は書き写しをやめて `Utf32Str::new` へ置き換えられる。
pub(super) fn utf32_haystack<'a>(haystack: &'a str, buf: &'a mut Vec<char>) -> Utf32Str<'a> {
    if haystack.is_ascii() {
        Utf32Str::Ascii(haystack.as_bytes())
    } else {
        buf.clear();
        buf.extend(nucleo_matcher::chars::graphemes(haystack));
        Utf32Str::Unicode(buf)
    }
}

/// 小文字化済みの `haystack` を `needle` と Fuzzy で照合する。haystack は [`utf32_haystack`] が組み、
/// `needle` は呼び出し側が `Utf32String::from` で 1 度だけ作る（両辺を同じ規則で組むこと——片側だけ
/// `Utf32Str::new` にすると一致が落ちる・#1276）。
///
/// **検索の Fuzzy の分岐とフォルダ絞り込みの Fuzzy の分岐が共有する。** `fuzzy_match` を直接呼ぶ箇所を他に
/// 足すと規則が 2 か所になる（検知器は無い）。スレッドローカル（`MATCHER`）の借用はこの関数の中に
/// 閉じてあり、ここから照合以外を呼ばないので再入しない。
pub(crate) fn fuzzy_match_score(haystack: &str, needle: Utf32Str<'_>) -> Option<u16> {
    MATCHER.with(|m| {
        let scratch = &mut *m.borrow_mut();
        let haystack = utf32_haystack(haystack, &mut scratch.haystack);
        scratch.matcher.fuzzy_match(haystack, needle)
    })
}

/// スレッドローカルのバッファへ索引 `i` の正規化キーを詰め、`&str` として貸す。
///
/// **索引の `normalized_keys` を廃した後、正規化キーを得る経路はここ 1 本である**
/// （検索の `score_one_entry` と空クエリの `recent_history` が共有する）。
/// 組み立ての実体は [`super::path_store::with_cursor`]——索引は `target_path` すら持たず、
/// フォルダツリーの接頭辞共有から正規化バッファへ直接書き出す。規則の正本は
/// [`crate::indexer::normalize_entry_key_into`] で、記録側（`indexer` / `history`）と同じ
/// 規則を通ることが実インデックス全件のバイト一致テストで固定されている。
///
/// 借用は `f` の中に閉じる。`f` の戻り値へキーの参照を持ち出すことはできない
/// （持ち出せてしまうと、次のエントリの詰め直しで内容が入れ替わる）。
///
/// **`f` の中からこの関数を再び呼んではならない**——`borrow_mut` の二重取得で panic する。
/// 現在の 2 つの呼び出し点は入れ子にならないが、`f` は `history` の照合を含む長さがあるので、
/// 中へ正規化を要する処理を足すときは外へ出すこと（誤りは沈黙せず panic として出る）。
pub(super) fn with_normalized_key<R>(paths: &PathStore, i: usize, f: impl FnOnce(&str) -> R) -> R {
    super::path_store::with_cursor(paths, i, f)
}

/// 検索 1 回ぶんの履歴の照合の入口。履歴そのものと、履歴が持つ正規化キーの末尾セグメント
/// （[`key_tail`]）の集合を持つ。検索 1 回に 1 度だけ作る。
///
/// **候補の正規化キーが履歴にあるなら、その末尾セグメントは集合にある。** 対偶として、
/// 候補の末尾セグメントが集合に無ければ、履歴の 3 つの表（global・query・folder_expansion）の
/// どれにもキーは無く、照合はすべて 0 を返す。候補の側の末尾セグメントは
/// [`PathStore::key_tail_into`] がフルパスを組み立てずに書く。それがカーソルの組み立てるキーの
/// 末尾セグメントと一致することは、`search/tests/path.rs` の
/// `key_tail_into_matches_cursor_key_tail_over_real_index` と、合成 fixture の `key_tail_into_matches_cursor_key_tail` が守る。
///
/// 履歴は小さい（数十〜数百件）ので、組み立ては µs で済む。一方、名前で一致した候補ごとの
/// キーの組み立ては 1 文字のクエリで全件近くに乗る（額は `PERFORMANCE.md`）。
///
/// **候補ごとの末尾セグメントの照合も、索引が持つ履歴のビット列（[`super::HistoryBits`]）で
/// 置き換える**（#1664）。ビット列は「末尾が集合にありうる」の上位集合で、偽の件は照合しても
/// 偽になる。検索の入口が同期してから [`Self::with_bits`] で借りる。借りていなければ、
/// 候補ごとに末尾を書いて照合する（[`Self::may_hit_slow`]）。
pub(super) struct HistoryLookup<'h> {
    store: &'h HistoryStore,
    tails: FxHashSet<&'h str>,
    /// 索引の `i` 番のビットが立つ ⟸ `i` の末尾セグメントが `tails` にある（逆は言わない）。
    /// 長さは索引の件数ぶんで、同期の後にだけ借りる。
    bits: Option<&'h [u64]>,
}

impl<'h> HistoryLookup<'h> {
    pub(super) fn new(store: &'h HistoryStore) -> Self {
        Self {
            store,
            tails: store.path_keys().map(key_tail).collect(),
            bits: None,
        }
    }

    /// 履歴のキーの末尾セグメントの集合（索引のビット列の同期が読む）。
    pub(super) fn tails(&self) -> &FxHashSet<&'h str> {
        &self.tails
    }

    /// 同期した索引のビット列を借りる。**`bits` は `tails` のどの末尾に当たる件も立っていること**
    /// （[`super::SearchEngine::sync_history_tails`] の後）。
    pub(super) fn with_bits(mut self, bits: &'h [u64]) -> Self {
        self.bits = Some(bits);
        self
    }

    /// `i` の正規化キーが履歴の表にありうるか。偽なら確実に無い（真は「ありうる」だけを言う）。
    fn may_hit(&self, paths: &PathStore, i: usize) -> bool {
        if self.tails.is_empty() {
            return false;
        }
        match self.bits {
            Some(bits) => bits[i / 64] >> (i % 64) & 1 == 1,
            None => self.may_hit_slow(paths, i),
        }
    }

    /// ビット列を使わない素の答え（候補の末尾セグメントを書いて集合を引く）。
    pub(super) fn may_hit_slow(&self, paths: &PathStore, i: usize) -> bool {
        !self.tails.is_empty() && tail_in(&self.tails, paths, i)
    }
}

/// 索引 `i` の末尾セグメントが `tails` にあるか。[`HistoryLookup::may_hit_slow`] と、
/// 索引のビット列の同期（[`super::SearchEngine::sync_history_tails`]）が共有する照合の 1 本。
pub(super) fn tail_in(tails: &FxHashSet<&str>, paths: &PathStore, i: usize) -> bool {
    TAIL_BUF.with(|cell| {
        let mut buf = cell.borrow_mut();
        tails.contains(paths.key_tail_into(&mut buf, i))
    })
}

thread_local! {
    /// [`tail_in`] が候補の末尾セグメントを書く先。容量を再利用する。
    static TAIL_BUF: RefCell<String> = const { RefCell::new(String::new()) };
}

thread_local! {
    /// パスマッチの照合の直前に、正規化キーを合成（NFC）する先（[`compose_for_path_match`]）。
    /// **`with_normalized_key` の `f` の中で借りるので、カーソルとは別のセルに置く。**
    /// 容量を再利用するのでウォームアップ後の確保は起きない。
    static PATH_MATCH_BUF: RefCell<String> = const { RefCell::new(String::new()) };
}

/// 親の照合状態（パスクエリの needle に対する、親の正規化キーの照合の結果）。親 1 件につき 1 度だけ
/// 求め、兄弟で共有する（[`super::path_store::with_parent_match`]）。
///
/// needle `n` を最後の `\` で `h \ t` に割る。親のキー `K` に子の 1 段 `s`（`\` も `/` も含まない）を
/// 区切りの規則（[`crate::index_tree::push_separator`]）で継いだキーでの `find(n)` は、`K` での
/// `find(n)` と、境界の照合（needle の最後の区切りを、親と子の間の区切りに重ねること）だけで決まる。
/// 論証の正本は `formal/Snotra/Search/PathBoundary.lean` の `child_find_eq`、実物の `find` との照合は
/// `search/tests/path.rs` の `path_boundary_matches_find_exhaustively` である。
///
/// **製品はこの状態を `parent_match_state` からではなく、照合オートマトンの状態から導く**
/// （`super::path_store::PathAutomaton`・#1635）。Lean が証明するのは `parent_match_state` の形であり、
/// 製品の経路はそれを通らない。両者の間は、`search/tests/path.rs` の
/// `path_boundary_automaton_matches_reference_exhaustively` が全数の照合でつなぐ（オートマトンは自前のコードで
/// 検知器を置けるので、Lean の対象にしない・`formal/CLAUDE.md`「使う場所の基準」）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ParentMatch {
    /// 親のキー自身が needle を含む（値は最初の出現の位置）。子のどれでも同じ位置で一致する。
    Found(usize),
    /// 親のキーは needle を含まず、境界の手前が `h` で終わる（値は一致したときの位置）。子の 1 段が
    /// `t` で始まるときだけ、この位置で一致する。
    Boundary(usize),
    /// 子のどれも一致しない。
    Miss,
}

/// 親のキー `key` と、その `find(n)` の結果 `found` から、[`ParentMatch`] を求める。`head` は
/// needle の最後の `\` より前（`h`）。
///
/// 境界の区切りの位置 `b` は、`key` が `\` で終わるなら `|key| - 1`、そうでなければ `|key|` である
/// （ドライブ直下の `c:\` の子には区切りを足さない）。
///
/// テストの参照実装である（製品の経路は [`ParentMatch`] の doc）。
#[cfg(test)]
pub(super) fn parent_match_state(key: &[u8], found: Option<usize>, head: &[u8]) -> ParentMatch {
    if let Some(pos) = found {
        return ParentMatch::Found(pos);
    }
    let b = key.len() - usize::from(key.last() == Some(&b'\\'));
    if key[..b].ends_with(head) {
        ParentMatch::Boundary(b - head.len())
    } else {
        ParentMatch::Miss
    }
}

/// 親の照合状態 `state` から、子の 1 段（`name` の後に `ext` を継いだもの。大文字を含みうる）での
/// 一致の位置を求める。`tail` は needle の最後の `\` より後（`t`・小文字化済み）。
///
/// **子の 1 段が `\` も `/` も含まないことは呼び出し側が確かめる**（含めば区切りの位置が変わる。
/// 呼び出し側は `PathStore` の `plain_segments` で確かめる）。
/// 1 段は ASCII 小文字化して比べる（正規化キーの組み立てと同じ規則・[`super::path_store`] の
/// `push_segment`）。
///
/// **`Found`・`Miss` では `name`・`ext` を読まない。** 呼び出し側（`PathCursor::boundary_match`）はこれに頼り、
/// `Boundary` 以外では 1 段を引かずに空のスライスを渡す。
pub(super) fn child_match(
    state: ParentMatch,
    name: &[u8],
    ext: &[u8],
    tail: &[u8],
) -> Option<usize> {
    match state {
        ParentMatch::Found(pos) => Some(pos),
        ParentMatch::Boundary(pos) => {
            let (t_name, t_ext) = tail.split_at(tail.len().min(name.len()));
            let starts = name[..t_name.len()].eq_ignore_ascii_case(t_name)
                && ext.len() >= t_ext.len()
                && ext[..t_ext.len()].eq_ignore_ascii_case(t_ext);
            starts.then_some(pos)
        }
        ParentMatch::Miss => None,
    }
}

/// パスマッチの一致の位置から、基準スコアを求める。
pub(super) fn path_match_score(pos: usize) -> i64 {
    (score_tier::PATH_BASE - (pos as i64).min(score_tier::PATH_POS_CAP)).max(1)
}

/// Lightweight view over per-entry fields for index `i` that are used in the scoring loop.
/// Bundles 3 references (entry / lower_name / lower_file_name) without
/// changing the underlying SoA layout, so all cache-locality properties are preserved.
/// `char_masks` / `file_name_char_masks` / `kana_lower_names` are accessed
/// directly from SearchEngine in the scoring closure (same SoA pattern, intentionally excluded
/// from EntryView).
///
/// `normalized_key` はここに無い——索引から外し `KEY_BUF` へ導出する形へ移した
/// （`PERFORMANCE.md`「パスクエリ全走査のコスト — `normalized_keys` を保持するか導出するか」）。
pub(super) struct EntryView<'a> {
    pub(super) entry: &'a CompactEntry,
    pub(super) lower_name: &'a str,
    pub(super) lower_file_name: Option<&'a str>,
}

/// 並列 top-k ヒープで使う、借用ベースのスコア済みエントリ。
/// SearchEngine の並列 Vec（`lower_names` / `entries`）から借用するため、ヒープ滞在中は
/// String clone がゼロ。所有 `SearchResult` への変換（clone）は top-k 確定後に
/// `heap_into_results` が `index` 経由で K 件だけ行う（マッチ M 件 clone の回避、#436 で
/// score_one_entry を抽出した際に混入した M 件 clone の是正）。
pub(super) struct ScoredEntry<'a> {
    pub(super) score: i64,
    pub(super) last_launched: u64,
    /// `lower_name` の先頭 8 バイトの鍵（[`name_prefix_key`]）。第 3 キーの前段として、名前の
    /// 文字列の比較を整数 1 回の比較へ置き換える（#1664）。
    ///
    /// **`lower_name` から導く値なので、ほかのフィールドと別に組めないよう非公開にしてある。**
    /// 作るのは [`ScoredEntry::new`] だけである（鍵と名前が食い違う値を作らせない）。
    key: u64,
    pub(super) lower_name: &'a str, // tie-breaking key (alphabetical) = &self.lower_names[index]
    /// tie-break の最終キー（`index` のフルパス）を組み立てるための参照。
    ///
    /// **フルパスの `&str` は借用できない**——索引はフルパスを連続したバイト列として
    /// 持っておらず、組み立て先はスレッドローカルの一時バッファだからである。参照 1 本を
    /// 持ち、比較のときだけ [`PathStore::cmp_paths`] へ `index` を渡す。
    pub(super) paths: &'a PathStore,
    pub(super) index: usize, // SearchResult 組立時に entries[index] から clone する
}

impl<'a> ScoredEntry<'a> {
    /// 鍵（`key`）を `lower_name` から求めて組む。`ScoredEntry` を作る経路はここ 1 本である。
    pub(super) fn new(
        score: i64,
        last_launched: u64,
        lower_name: &'a str,
        paths: &'a PathStore,
        index: usize,
    ) -> Self {
        Self {
            score,
            last_launched,
            key: name_prefix_key(lower_name),
            lower_name,
            paths,
            index,
        }
    }
}

/// 名前の先頭 8 バイトを、大きい桁から詰めた整数にする（足りない分は 0 で埋める）。
///
/// **鍵が違えば、鍵の大小は名前の `str::cmp`（バイト列の辞書順）と同じ向きである。** 0 で埋めた
/// 8 バイトの列で最初に違う位置を `q` とする。`q` で両方が実のバイトを持てば、名前もそこで初めて
/// 違う。片方が `q` より前で尽きていれば、それまでの実のバイトは他方と等しい（埋めた 0 と実の
/// 0 も等しい）ので、尽きたほうは他方の接頭辞で `str::cmp` でも小さく、鍵でも `q` の桁が 0 で、
/// 他方の 0 でない実のバイトより小さい。鍵が等しいときは、呼び出し側が名前の比較へ落とす。
/// 性質は `search/tests/ranking.rs` の `name_prefix_key_orders_like_str_cmp` が守る。
pub(super) fn name_prefix_key(lower_name: &str) -> u64 {
    let bytes = lower_name.as_bytes();
    let mut buf = [0u8; 8];
    let n = bytes.len().min(8);
    buf[..n].copy_from_slice(&bytes[..n]);
    u64::from_be_bytes(buf)
}

// Higher score is better; better entries are ordered as `Ordering::Less`.
// This makes BinaryHeap::peek() point to the current worst (max by Ord = least good).
// scored.sort() (ascending) then puts the best entry first.
impl PartialEq for ScoredEntry<'_> {
    fn eq(&self, other: &Self) -> bool {
        // `key` の連言は論理上は冗長（`lower_name` が等しければ `key` も等しい）だが、
        // `cmp` と同じ連言にそろえておく（片方だけを直す誤りを読んで気づけるように）。
        self.score == other.score
            && self.last_launched == other.last_launched
            && self.key == other.key
            && self.lower_name == other.lower_name
            // `cmp` と同じ経路で判定する（フルパスは組み立てないと比べられない）。
            && self.paths.cmp_paths(self.index, other.index) == Ordering::Equal
    }
}

impl Eq for ScoredEntry<'_> {}

impl PartialOrd for ScoredEntry<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ScoredEntry<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .score
            .cmp(&self.score)
            .then_with(|| other.last_launched.cmp(&self.last_launched))
            // 鍵が違えば名前も同じ向きに違う（[`name_prefix_key`]）。等しいときだけ名前を比べる。
            .then_with(|| self.key.cmp(&other.key))
            .then_with(|| self.lower_name.cmp(other.lower_name))
            // フルパスの**原文のバイト列**で比べる。組み立てはここまで落ちたときだけ走る。
            .then_with(|| self.paths.cmp_paths(self.index, other.index))
    }
}

/// ひらがな正規化済みエントリ名に対して substring マッチを行い、
/// マッチした場合は `score_tier::KANA_BASE - byte_position` を返す
/// （Substring の `SUBSTRING_BASE` より低いスコア）。
/// byte_pos を使用: ひらがなは3バイト/文字のため文字位置の3倍差がある。
/// 先頭マッチが高スコアになる意図は保たれており、SPEC.md §4.2 に準拠。
/// kana_lower_name が常にひらがな/カタカナであることは保証されない（漢字はそのまま通過）が、
/// kana_query は常に純ひらがな（ASCII アルファベット残留ガード後）のため実運用上問題なし。
///
/// `kana_query` は [`QueryPlan::kana_finder`]（検索 1 回に 1 度だけ作る照合器）で受け取る。
/// 位置が `str::find` と一致する根拠はそのフィールドの doc。
fn kana_substring_score(kana_lower_name: &str, kana_query: &Finder<'_>) -> Option<i64> {
    kana_query
        .find(kana_lower_name.as_bytes())
        .map(|pos| (score_tier::KANA_BASE - pos as i64).max(1))
}

/// パスクエリで、このエントリの name/file_name の照合を飛ばすか。
///
/// **区切りを含む needle は、区切りを含まない名前に当たりえない**ことに拠る（Fuzzy は #1057、
/// 全モードへは #1526）。**論証の正本は
/// `formal/Snotra/Search/SkipName.lean` の `skip_name_sound` である**（`SearchEngine::any_name_has_path_sep`
/// と `query::contains_path_sep` の doc はここを経てそこを指す）。
/// この関数を変えると G-formal-links の指紋が赤になる（`formal/CLAUDE.md`「指紋が赤になったら」）。
/// 額は `PERFORMANCE.md`「採用: パスクエリで name の Fuzzy スコアリングを行わない」
/// （Fuzzy）と「採用: パスクエリで name の照合を飛ばす条件を全モードへ広げる」
/// （Substring/Prefix）が正本である（**ここへ写さない**——計測コードを回すたびに古くなる）。
///
/// **2 つの条件はどれも落とせない**:
/// - `needle_has_path_sep` — **`has_path_sep`（生クエリ）でも `norm_query` の判定でもない**。
///   クエリの区切りは needle から消えうる（正本は `QueryPlan` の当該フィールドの doc）。検知器は
///   `search/tests/path.rs` の `fuzzy_name_match_does_not_depend_on_unrelated_names`
/// - `!any_name_has_path_sep` — 前提そのもの。**契約ではなく構築時の実測**で、
///   表示名・`lower_names`・`lower_file_names` の 3 本を測る（正規化後の 2 本も含む。
///   取りこぼさない理由は `search/build.rs` の測る行のコメント）。外れた入力
///   （区切りを含む表示名）はここを通って照合を受ける。検知器は同じファイルの
///   `name_match_survives_when_display_name_contains_path_separator_in_every_mode`
#[inline]
fn skips_name_match(plan: &QueryPlan, any_name_has_path_sep: bool) -> bool {
    plan.needle_has_path_sep && !any_name_has_path_sep
}

/// パスクエリで、このエントリの kana の照合を飛ばすか（#1634）。
///
/// [`skips_name_match`] と同じく、**区切りを含む照合器の needle は、区切りを含まない名前に当たりえない**
/// ことに拠る。**論証の正本は `formal/Snotra/Search/SkipName.lean` の `skip_kana_sound` である。**
/// この関数を変えると G-formal-links の指紋が赤になる（`formal/CLAUDE.md`「指紋が赤になったら」）。
///
/// **2 つの条件はどれも落とせない**:
/// - `kana_has_path_sep` — **kana のクエリそのもの**の判定である。`needle_has_path_sep` で代えると、
///   `/` を含むクエリで kana のマッチが消える（`/` は `・` に変わる・`QueryPlan` の当該フィールドの doc）。
///   検知器は `search/tests/migemo.rs` の `kana_match_survives_slash_query_whose_kana_loses_separator`
/// - `!any_name_has_path_sep` — kana の名前が区切りを含まないこと。**kana の列も構築時に測っている**
///   （`SearchEngine::any_name_has_path_sep` の doc）。この連言を外すと、名前が区切りを含む索引で
///   kana のマッチが消える。検知器は `search/tests/migemo.rs` の
///   `kana_match_survives_separator_query_when_names_contain_separators`（列の測りの検知器は
///   `indexer/colfile/tests.rs` の `path_separator_in_the_kana_column_is_measured`）
///
/// [`skips_name_match`] と束ねない。名前の側は needle を、kana の側は kana のクエリを見るので、
/// 片方だけが変わりうる。
#[inline]
fn skips_kana_match(plan: &QueryPlan, any_name_has_path_sep: bool) -> bool {
    plan.kana_has_path_sep && !any_name_has_path_sep
}

/// ビットマスクのプレフィルタ（name / file_name の照合）。偽なら、どのモードの照合でも当たらない。
///
/// **論証の正本は `formal/Snotra/Search/Prefilter.lean` の `prefilter_sound` である。** Fuzzy の needle からは
/// クエリの文字が消えることがあるので、「クエリの文字がすべて名前にある」だけでは示せない。
/// この関数を変えると G-formal-links の指紋が赤になる（`formal/CLAUDE.md`「指紋が赤になったら」）。
#[inline]
fn latin_mask_passes(plan: &QueryPlan, name_mask: u64, fn_mask: u64) -> bool {
    (plan.query_mask & name_mask) == plan.query_mask
        || (plan.has_dot && (plan.query_mask & fn_mask) == plan.query_mask)
}

/// 小文字化済みの名前 1 つをスコアリングする。照合の材料（`norm_query` とその UTF-32 形・
/// 部分文字列の照合器）は `plan` が検索 1 回に 1 度だけ作ったものを使う。Fuzzy の照合は
/// [`fuzzy_match_score`] が行う。
///
/// **スレッドローカル（`MATCHER`）の借用は Fuzzy の分岐から呼ぶ [`fuzzy_match_score`] の中に閉じてある**
/// ——呼び出し側がスレッドローカルを知らずに済むためであって、速さのためではない（Substring の
/// 全件走査で差が測れなかった・実測は `PERFORMANCE.md`「採用: 検索の候補ごとの確保をやめる」）。
fn match_score_single_cached(mode: SearchMode, lower_name: &str, plan: &QueryPlan) -> Option<i64> {
    match mode {
        SearchMode::Prefix => {
            if lower_name.starts_with(plan.norm_query.as_ref()) {
                Some(score_tier::PREFIX_BASE - lower_name.len() as i64)
            } else {
                None
            }
        }
        // 位置が `str::find` と一致する根拠は `QueryPlan::substring_finder` の doc。
        SearchMode::Substring => plan
            .substring_finder
            .as_ref()
            .expect("prepare_query_plan は Substring のとき substring_finder を作る")
            .find(lower_name.as_bytes())
            .map(|idx| score_tier::SUBSTRING_BASE - idx as i64),
        SearchMode::Fuzzy => {
            // MEASURE V_both: ASCII の needle がバイトの部分列でなければ照合器を呼ばない。
            let q = plan.norm_query.as_bytes();
            if q.is_ascii() && {
                let mut rest = lower_name.as_bytes();
                !q.iter().all(|&c| match memchr::memchr(c, rest) {
                    Some(p) => {
                        rest = &rest[p + 1..];
                        true
                    }
                    None => false,
                })
            } {
                return None;
            }
            fuzzy_match_score(lower_name, plan.needle_u32.slice(..)).map(|s| s as i64)
        }
    }
}

pub(super) fn adjusted_history_boost(
    mode: SearchMode,
    base_score: i64,
    raw_history_boost: i64,
    config: SearchOptions,
) -> i64 {
    if mode != SearchMode::Fuzzy
        || config.normalization != SearchHistoryNormalizationConfig::FuzzyRelativeCap
    {
        return raw_history_boost;
    }

    let cap = ((base_score.max(1) as f64) * config.fuzzy_history_cap_ratio).floor() as i64;
    raw_history_boost.min(cap)
}

/// top-k ヒープを best-first の [`SearchResult`] 列へ変換する（結果組立フェーズ）。
/// `into_sorted_vec()` はヒープ内部 Vec を再利用して昇順ソートする。
/// `ScoredEntry::Ord` は Less = better ゆえ昇順で best が先頭になる（tie-break の意味を保つ）。
/// 所有 String の生成はここで初めて発生する（top-k 確定後の K 件のみ）。
/// 1 件の組み立ては [`result_at`] が持つ。
fn heap_into_results(paths: &PathStore, top_k: BinaryHeap<ScoredEntry>) -> Vec<SearchResult> {
    let mut scratch = String::new();
    top_k
        .into_sorted_vec()
        .into_iter()
        .map(|r| result_at(paths, &mut scratch, r.index))
        .collect()
}

/// 索引の `i` 番を [`SearchResult`] へ組み立てる。
///
/// **フルパスは `scratch` へ組み立ててから長さちょうどで写す。** 索引はフルパスを持たないので
/// 段ごとに書き足すことになり、新しい `String` へ直接書くと容量が倍々に伸びるたびに確保する
/// （額は `PERFORMANCE.md`「採用: 結果の組み立てでパスを長さちょうど 1 回で確保する（#1277）」）。`scratch` は呼び出し側が結果の列の
/// 全件で使い回す——伸びるのは最初の数件だけで、以降は 1 件 1 回になる。
/// 長さを先に数えて `with_capacity` する形は採らない。組み立ての規則（[`PathStore::raw_into`]）の写しを持つことになる。
pub(super) fn result_at(paths: &PathStore, scratch: &mut String, i: usize) -> SearchResult {
    paths.raw_into(scratch, i);
    SearchResult {
        name: paths.name_at(i).to_string(),
        path: scratch.as_str().to_owned(),
        is_folder: paths.get(i).is_folder(),
        is_error: false,
        icon: IconSource::FromPath,
    }
}

/// 並列 top-k 更新規則を一元化する型（#602）。rayon の fold（単一候補）と reduce
/// （task 統合）が同じ挿入規則を共有し、片方だけが変更されるドリフトを防ぐ。
///
/// 順序契約: `ScoredEntry::Ord` は better = `Ordering::Less`、`BinaryHeap` は max-heap ゆえ
/// `peek()` = current worst。満杯時は `candidate.cmp(worst) == Ordering::Less` のときだけ置換。
/// 最終結果は best-first（`into_results`）。tie-break（score / last_launched / lower_name / path）
/// は `ScoredEntry::Ord` が担う。incremental cache 用の全一致 index は TopK に含めず独立保持する。
pub(super) struct TopK<'a> {
    limit: usize,
    heap: BinaryHeap<ScoredEntry<'a>>,
}

impl<'a> TopK<'a> {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            heap: BinaryHeap::with_capacity(limit + 1),
        }
    }

    /// 単一候補を top-k 規則で挿入する。limit 未満なら push、満杯なら現在の worst
    /// （`peek_mut` = max by Ord = 最悪）より良い（`Ordering::Less`）ときだけ置換する。
    /// MEASURE V_bound: 満杯なら最下位の点。
    pub(super) fn floor(&self) -> i64 {
        if self.heap.len() < self.limit {
            i64::MIN
        } else {
            self.heap.peek().map_or(i64::MIN, |w| w.score)
        }
    }

    pub(super) fn push(&mut self, scored: ScoredEntry<'a>) {
        if self.heap.len() < self.limit {
            self.heap.push(scored);
        } else if let Some(mut worst) = self.heap.peek_mut()
            && scored.cmp(&worst) == Ordering::Less
        {
            *worst = scored;
        }
    }

    /// 別 rayon task の TopK を統合する。各候補を同じ `push` 規則へ通すため、
    /// merge 順を変えても最終集合は同一（task 分割の非決定性に依存しない）。
    pub(super) fn merge(&mut self, other: TopK<'a>) {
        for scored in other.heap {
            self.push(scored);
        }
    }

    /// best-first の `SearchResult` 列へ変換する終端操作。所有 String の clone は
    /// top-k 確定後の K 件だけで `index` 経由で行う。
    pub(super) fn into_results(self, paths: &PathStore) -> Vec<SearchResult> {
        heap_into_results(paths, self.heap)
    }
}

impl SearchEngine {
    #[inline]
    pub(super) fn entry_view(&self, i: usize) -> EntryView<'_> {
        let entry = self.entries.get(i);
        // チェーンを上から解く（`build.rs` の `assemble`）。`lower_names[i]` の `None` は
        // 「表示名と同一」、`lower_file_names[i]` の共有フラグは「解決後の `lower_name` と
        // 同一」を意味する。
        //
        // **`None` の分岐だけがアリーナを引く。** 表示名は [`PathStore`] の連結バイト列に在り、
        // `entry` と同じキャッシュラインには載らない（オフセット表と blob の 2 読み）。
        // 実データでこの分岐は 86.6% を通るが、通った先で読むのは**どのみち照合に要る文字列**
        // であって余分な読みではない——照合に要らない候補（名前の照合を飛ばすパスクエリで、近道で不一致と決まったもの）では、
        // [`Self::score_one_entry`] がこれを呼ばない。フラグの分岐（下）は今も分岐だけで済む。
        let lower_name = self
            .lower_names
            .get(i)
            .unwrap_or_else(|| self.entries.name_at(i));
        EntryView {
            entry,
            lower_name,
            // フラグが立つエントリは `lower_file_names[i]` が `None` に潰してあり、内容は
            // `lower_name` と**バイト一致する**（構築時に測って落とした・`build.rs` の
            // `assemble`）。**追加のメモリ読みは無い**——`entry` も `lower_name` も既に
            // 手元にあり、分岐が読むのは同じキャッシュラインの `bool` 1 つである。
            lower_file_name: if entry.file_name_is_lower_name() {
                Some(lower_name)
            } else {
                self.lower_file_names.text_at(i)
            },
        }
    }

    /// 1 エントリ（index `i`）をスコアリングし、マッチすれば `ScoredEntry` を返す。
    /// `Some` ⟺ マッチ成立（= base score が Some）。呼び出し側は**この条件と、収集可否の述語
    /// （`IncrementalCache::caches_candidates`）の両方**が立つときに incremental cache 用の
    /// index 記録（`local_matches.push(i)`）を行う（#1070）。**top-k への採否はこの述語に
    /// 依存しない**——ゆえに収集を止めても検索結果は 1 件も変わらない。
    ///
    /// **内部順序の不変条件（性能）**:
    /// - bitmask pre-filter を関数**先頭**に置く（`entry_view` / [`utf32_haystack`] より前）。
    ///   pre-filter で落ちる候補に UTF-32 変換コストを掛けないため。
    /// - 名前の照合を飛ばすとき（[`skips_name_match`]）は、近道で不一致と決まった候補では `entry_view` を
    ///   引かない。パスクエリは pre-filter を通らないので、不一致の候補の数だけ読みが乗る（#1634）。
    ///   一致した候補と、キーを組み立てて照合する候補では、照合の前に 1 回だけ引く（同点の第 3 キーと
    ///   フォルダ展開のブーストが読む）。
    /// - `has_dot` の file_name 短絡（`name_score <= 9000`）を保存する（MATCHER 呼び出し回数）。
    ///   `CompactEntry::file_name_is_lower_name` が立つエントリでは file_name を照合しない
    ///   （同じ文字列の 2 度目の照合は結果に寄与しない・#1281）。
    ///
    /// ホットループから呼ばれるため `#[inline]`、全引数を参照/Copy で受け取り fold 内 codegen を保つ。
    #[inline]
    pub(super) fn score_one_entry<'a>(
        &'a self,
        i: usize,
        plan: &QueryPlan,
        mode: SearchMode,
        kana_available: bool,
        history: &HistoryLookup,
        options: SearchOptions,
    ) -> Option<ScoredEntry<'a>> {
        self.score_one_entry_floor(i, plan, mode, kana_available, history, options, i64::MIN)
    }

    /// MEASURE V_bound: `floor` は葉の上位 k 件が満杯のときの最下位の点（満杯でなければ `i64::MIN`）。
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn score_one_entry_floor<'a>(
        &'a self,
        i: usize,
        plan: &QueryPlan,
        mode: SearchMode,
        kana_available: bool,
        history: &HistoryLookup,
        options: SearchOptions,
        floor: i64,
    ) -> Option<ScoredEntry<'a>> {
        // Bitmask pre-filter: 照合で当たりえないエントリを棄却する（全モード）。
        // 当たる候補を棄却しない論証は [`latin_mask_passes`] の doc。
        // **kana の一致もこのマスクだけで棄却しない。** kana を持つエントリは、照合用に正規化した
        // 名前が非 ASCII なので、ラテン文字のマスクが全ビットで必ず通る（`build.rs` の `entry_kana`
        // の doc・検知器は `entries_with_kana_have_all_bits_in_the_latin_mask`・#1658）。
        // has_path_sep 時は従来どおりスキップ: パスだけでマッチするエントリが
        // name/file_name mask で落ちる問題を回避する。
        // **必ず関数先頭**（entry_view / UTF-32 変換より前）。
        if !plan.has_path_sep
            && !latin_mask_passes(plan, self.char_masks[i], self.file_name_char_masks[i])
        {
            return None;
        }

        let norm_query_str: &str = plan.norm_query.as_ref();

        // 飛ばす条件と論証は [`skips_name_match`] の doc。
        let skip_name = skips_name_match(plan, self.any_name_has_path_sep);
        // 名前を照合するときだけ先に引く。飛ばすときは一致が決まった後で引く（下の早期 return の直後）。
        let v_early = (!skip_name).then(|| self.entry_view(i));
        // MEASURE V_bound: 履歴の加点が無い候補で、点の上限が葉の最下位に届かなければ採点しない。
        if mode == SearchMode::Fuzzy
            && floor > i64::MIN
            && let Some(v) = v_early.as_ref()
            && plan.norm_query.is_ascii()
            && !history.may_hit(&self.entries, i)
        {
            let q = plan.norm_query.as_bytes();
            let name_ub = fuzzy_upper_bound(q, v.lower_name);
            let fn_ub = if plan.has_dot && !v.entry.file_name_is_lower_name() {
                v.lower_file_name.map(|f| fuzzy_upper_bound(q, f))
            } else {
                Some(Bound::NoMatch)
            };
            if let Some(fn_ub) = fn_ub {
                match (name_ub, fn_ub) {
                    (Bound::Unknown, _) | (_, Bound::Unknown) => {}
                    (Bound::NoMatch, Bound::NoMatch) => {}
                    (a, b) => {
                        let ub = a.value().max(b.value());
                        if ub < floor {
                            return Some(ScoredEntry::new(
                                i64::MIN,
                                0,
                                v.lower_name,
                                &self.entries,
                                i,
                            ));
                        }
                    }
                }
            }
        }

        let name_score = v_early
            .as_ref()
            .and_then(|v| match_score_single_cached(mode, v.lower_name, plan));

        let primary_score = if plan.has_dot {
            // name マッチが高確度のときだけ file_name スコアリングを短絡する
            // （重い fuzzy 処理の回避）。
            // 注: 9000 は「file_name スコアリングを短絡する閾値」であり
            // score_tier の基準スコアではない（PREFIX_BASE=10000 と混同しないこと）。
            // `skip_name` のとき file_name も飛ばす——同じ論証が効く（file name 成分は
            // 区切りを含まず、`any_name_has_path_sep` は両方を測っている）。閉じているのは
            // `v_early` が `None` の腕である（`Some` ⟺ `!skip_name`）。**ここを閉じないと
            // `name_score = None` が file_name の照合を招き、削減が半分になる。**
            //
            // **file name が name と同一のエントリでは照合しない**（#1281）——`entry_view` は
            // file name として `lower_name` そのものを返し、照合は純関数なので、2 度目は
            // `name_score` と同じ値になって `max` に何も足さない。実データではフォルダのほぼ
            // 全件に立ち、Fuzzy では nucleo の照合 1 回ぶんに当たる。
            let fn_score = match &v_early {
                Some(v)
                    if !v.entry.file_name_is_lower_name()
                        && name_score.is_none_or(|s| s <= 9000) =>
                {
                    v.lower_file_name
                        .and_then(|fn_name| match_score_single_cached(mode, fn_name, plan))
                }
                _ => None,
            };
            match (name_score, fn_score) {
                (None, fn_s) => fn_s,
                (Some(s), Some(b)) => Some(s.max(b)),
                (Some(s), None) => Some(s),
            }
        } else {
            name_score
        };

        // kana マッチ: primary_score がない場合のみ試みる（OR 関係）。
        // kana_available=false（migemo 無効で構築＝空のアリーナ）のときは
        // self.kana_lower_names.get(i) に到達させない（panic ガード）。
        // 当たりえない照合を飛ばす条件（[`skips_kana_match`]）は、このガードと意味が別なので混ぜない。
        let kana_score = if primary_score.is_none()
            && kana_available
            && !skips_kana_match(plan, self.any_name_has_path_sep)
        {
            plan.kana_finder
                .as_ref()
                .and_then(|kq| kana_substring_score(self.kana_lower_names.get(i), kq))
        } else {
            None
        };

        let mut score = primary_score.or(kana_score);

        // **パスクエリは、まずキーを組み立てずに親の照合状態から決める**（#1631・
        // [`super::path_store::with_parent_match`]）。決まらなければ（近道の条件を満たさない候補）、
        // 下の `with_normalized_key` の中で、キーを組み立てて照合する。
        if score.is_none()
            && let Some(needle) = plan.boundary_needle()
            && let Some(found) = super::path_store::with_parent_match(&self.entries, i, &needle)
        {
            score = Some(path_match_score(found?));
        }

        // **正規化キーが要る候補だけを先に切り分ける。** 索引は `normalized_keys` を持たず
        // `target_path` から導出するため、ここを見逃させると bitmask を通っただけの
        // 不一致候補にまで導出コストが乗る（旧実装が `normalized_key` を読まずに
        // `score?` で抜けていた経路と同じ形を保つ）。キーが要るのは 2 通りだけ:
        // パスマッチ（name/file/kana 全滅かつパスクエリあり）と、マッチ成立後の履歴照合。
        if score.is_none() && plan.path_query.is_none() {
            return None;
        }
        // 以降は一致した候補か、キーを組み立てて照合する候補だけである。ここで 1 度だけ確定させる。
        let v = v_early.unwrap_or_else(|| self.entry_view(i));

        // **一致した候補（名前でも、上の近道のパスマッチでも）のうち、履歴に当たりえないものは
        // キーを組み立てない**（#1450・#1631）。
        // 以降でキーを読むのは、パスマッチ（`score` が `None` のときだけ）と履歴照合だけである。
        // 末尾セグメントが履歴のどのキーとも違えば、3 つの照合はすべて 0 を返すので、
        // 統計 0 で組み立てた結果と 1 バイトも変わらない（論証は [`HistoryLookup`] の doc）。
        // **下でキーを読む処理を足すなら、この早期 return の条件も見直す。**
        // 照合の結果から `ScoredEntry` を作る。2 つの出口（下の早期 return と末尾）が共有する。
        let finish = |base_score: i64, raw_history_boost: i64, last_launched: u64| {
            Some(ScoredEntry::new(
                base_score + adjusted_history_boost(mode, base_score, raw_history_boost, options),
                last_launched,
                v.lower_name,
                &self.entries,
                i,
            ))
        };
        if let Some(base_score) = score
            && !history.may_hit(&self.entries, i)
        {
            return finish(base_score, 0, 0);
        }

        // 1 エントリにつき 1 回だけ詰める——下のパスマッチと履歴照合 3 種が同じキーから始める。
        // パスマッチだけが照合の直前に合成（NFC）を当て、履歴照合は識別用のキーをそのまま使う。
        with_normalized_key(&self.entries, i, |key| {
            // パスマッチ: name/file_name/kana 全て不成立時のフォールバック。
            // スコア PATH_BASE(3000) は Kana(4500) より低く、名前マッチを常に優先する。
            let score = score.or_else(|| {
                // 照合は検索 1 回に 1 度だけ作った照合器で行う（`QueryPlan::path_finder`）。
                plan.path_finder.as_ref().and_then(|pq| {
                    // ASCII のキー（実運用の大半）はバッファに触れない。判定はキー自身で行う
                    // （クエリ側で決めない理由は `compose_for_path_match` の doc）。
                    let pos = if key.is_ascii() {
                        pq.find(key.as_bytes())
                    } else {
                        PATH_MATCH_BUF.with(|cell| {
                            let mut buf = cell.borrow_mut();
                            pq.find(compose_for_path_match(&mut buf, key).as_bytes())
                        })
                    }?;
                    Some(path_match_score(pos))
                })
            });

            let base_score = score?;

            let (global_launches, last_launched) = history.store.get_global_stats_normalized(key);
            // 履歴キーは record_launch の保存形式に合わせる:
            // normalize_for_match() + パス区切り統一。path_query は生クエリベースで
            // スペース/アクセントが異なるため履歴キーには使わない。
            let history_query_key = plan.path_history_key.as_deref().unwrap_or(norm_query_str);
            let qcount = history
                .store
                .query_count_pre_normalized(history_query_key, key) as i64;

            let folder_boost = if v.entry.is_folder() {
                history.store.folder_expansion_count_normalized(key) as i64
                    * FOLDER_EXPANSION_WEIGHT
            } else {
                0
            };

            let raw_history_boost =
                (global_launches as i64) * GLOBAL_WEIGHT + qcount * QUERY_WEIGHT + folder_boost;
            finish(base_score, raw_history_boost, last_launched)
        })
    }
}

#[cfg(test)]
mod tests;

/// MEASURE V_bound: 照合器の点の上限。
#[derive(Clone, Copy)]
enum Bound {
    /// 名前が ASCII でない（上限を出さない）。
    Unknown,
    /// needle が部分列でない（照合器も外す）。
    NoMatch,
    /// 一致し、点はこの値以下。
    Ub(i64),
}

impl Bound {
    fn value(self) -> i64 {
        match self {
            Bound::Ub(v) => v,
            _ => i64::MIN,
        }
    }
}

/// MEASURE V_bound: `needle`（ASCII）を `hay` で Fuzzy 照合したときの点の上限。
/// 1 字目は 16 + 2×10、2 字目以降は 16 + 10 が上限で、needle を含む最短の窓の幅が `w` なら、
/// 隙間の字数 `w − n` に、隙間 1 つあたり 2 を足した罰が少なくとも引かれる。
fn fuzzy_upper_bound(needle: &[u8], hay: &str) -> Bound {
    if !hay.is_ascii() {
        return Bound::Unknown;
    }
    let h = hay.as_bytes();
    let n = needle.len();
    let mut best: Option<usize> = None;
    let mut from = 0;
    while let Some(p) = memchr::memchr(needle[0], &h[from..]) {
        let i = from + p;
        let mut j = 1;
        let mut e = i;
        let mut k = i + 1;
        while j < n && k < h.len() {
            if h[k] == needle[j] {
                j += 1;
                e = k;
            }
            k += 1;
        }
        if j < n {
            break;
        }
        let w = e - i + 1;
        best = Some(best.map_or(w, |b| b.min(w)));
        if w == n {
            break;
        }
        from = i + 1;
    }
    match best {
        None => Bound::NoMatch,
        Some(w) => {
            let g = (w - n) as i64;
            Bound::Ub(26 * n as i64 + 10 - if g > 0 { g + 2 } else { 0 })
        }
    }
}
