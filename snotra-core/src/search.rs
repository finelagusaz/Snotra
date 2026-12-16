//! 検索順位計算エンジン（`SearchEngine`）。
//!
//! Prefix / Substring / Kana / Fuzzy / Path のマッチと履歴ブースト、incremental search
//! キャッシュ、空クエリ時の履歴候補を担う。スコア階層は Prefix > Substring > Kana > Path >
//! Fuzzy（基準は `mod score_tier`）。cache locality のためエントリ属性は並列 Vec で保持する
//! （struct 化はベンチ劣化を確認済み——根拠は `SearchEngine` の struct doc を参照）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;
use rustc_hash::FxHashSet;

use crate::columns::SegVec;
use crate::config::{SearchConfig, SearchHistoryNormalizationConfig};
use crate::history::HistoryStore;
use crate::index_tree::NameArena;
use crate::str_arena::{LowerFileColumn, LowerNameColumn};
use crate::ui_types::SearchResult;

// 構築処理（Wave 1/2・kana・IndexCache 復元・全コンストラクタ）は子モジュールへ分離（#598）。
mod build;
// 常駐ヒープの内訳を数える計測専用の走査。**製品のレイアウトの隣に置く**——別クレートの
// 統合テストからは private フィールドへ届かず、代用すると測る対象が製品からずれる。
mod footprint;
pub use footprint::FootprintRow;
// `target_path` の圧縮表現（フォルダツリーの接頭辞共有）は子モジュールへ分離。
mod path_store;
pub(crate) use path_store::CompactEntry;
use path_store::PathStore;
// クエリ計画（QueryPlan・prepare_query_plan の純粋導出）は子モジュールへ分離（#599）。
mod query_plan;
use query_plan::{QueryPlan, prepare_query_plan};
// スコアリング・順位計算（score_tier・ScoredEntry・score_one_entry・heap_into_results 等）は
// 子モジュールへ分離（#600）。候補選択・rayon fold/reduce・incremental cache 更新は本ファイル。
mod scoring;
pub(crate) use scoring::fuzzy_match_score;
use scoring::{HistoryLookup, TopK};

const GLOBAL_WEIGHT: i64 = 5;
const QUERY_WEIGHT: i64 = 20;
const FOLDER_EXPANSION_WEIGHT: i64 = 5;
/// D-3: minimum candidate count for rayon parallel scoring.
/// Below this threshold, thread-splitting overhead exceeds the scoring cost
/// (typical after several keystrokes when incremental search narrows candidates).
const MIN_PAR_CANDIDATES: usize = 512;
/// パスクエリで次回のために集める一致の上限を、索引の件数のこの分の 1 にする
/// （`IncrementalCache::candidate_cap`。値は両機の計測で決めた・#1669）。
const PATH_CANDIDATE_CAP_DIV: usize = 2;
/// 集めた件数を、rayon の葉の間で共有の数へ足し合わせる（数え合わせる）刻み（#1669）。
/// 葉ごとの上限だけでは、上限を超えたと分かるのが根の reduce まで遅れる。
const COLLECT_TALLY_STEP: usize = 64;
/// 葉の間で数え合わせる件数。**キャッシュ線を 1 本で占める**（128 B は隣の線を一緒に取る
/// プリフェッチまで含めた幅）。ほかの値と線を分け合うと、葉が刻みで `fetch_add` するたびに、
/// その値を読むほかの葉がミスする（額は `PERFORMANCE.md`「採用: 数え合わせの件数を、ほかの値と
/// 線を分け合わない場所に置く」）。
#[repr(align(128))]
struct CollectTally(AtomicUsize);

/// 検索エンジン内部で使うマッチ方式のドメイン enum。
///
/// `config::SearchModeConfig`（serde 由来の config.toml wire 形式）とは**意図的に別定義**とする。
/// engine 側を serde 非依存に保つための層境界（anti-corruption boundary）であり、
/// 下記 `From` 変換が config→engine の唯一の橋渡し（`SearchOptions ← SearchConfig` と同型）。
/// 統合すると engine が serde/wire 形式に依存するため、二重定義は仕様であって重複ではない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchMode {
    Prefix,
    Substring,
    Fuzzy,
}

impl From<crate::config::SearchModeConfig> for SearchMode {
    fn from(c: crate::config::SearchModeConfig) -> Self {
        match c {
            crate::config::SearchModeConfig::Prefix => SearchMode::Prefix,
            crate::config::SearchModeConfig::Substring => SearchMode::Substring,
            crate::config::SearchModeConfig::Fuzzy => SearchMode::Fuzzy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchOptions {
    pub normalization: SearchHistoryNormalizationConfig,
    pub fuzzy_history_cap_ratio: f64,
    pub migemo_enabled: bool,
    pub migemo_min_chars: usize,
}

impl Default for SearchOptions {
    /// `SearchConfig` の既定から導く——4 値を再手打ちすると `config.rs` と乖離しうる（#795）。
    /// 本番経路は `SearchOptions::from(&config.search)` を直接使い、この `Default` はテストが使う。
    fn default() -> Self {
        Self::from(&SearchConfig::default())
    }
}

impl From<&SearchConfig> for SearchOptions {
    fn from(config: &SearchConfig) -> Self {
        Self {
            normalization: config.history_normalization,
            fuzzy_history_cap_ratio: config.fuzzy_history_cap_ratio,
            migemo_enabled: config.migemo_enabled,
            migemo_min_chars: config.migemo_min_chars,
        }
    }
}

/// Search index holding per-entry pre-computed data as parallel Vecs.
///
/// # Why parallel Vecs instead of a single `Vec<CachedEntry>` struct?
///
/// A `CachedEntry` struct grouping all per-entry fields was prototyped and benchmarked
/// (branch `refactor/cached-entry`, issue #110). Results showed **35–120% regression**
/// in Fuzzy full-scan speed across all entry counts:
///
/// | entries | parallel Vec | CachedEntry struct |
/// |--------:|-------------:|-------------------:|
/// |   1,000 |      ~7 ms   |           ~14 ms   |
/// |  50,000 |     ~14 ms   |           ~30 ms   |
/// | 100,000 |     ~22 ms   |           ~29 ms   |
///
/// Root cause: the bitmask pre-filter (`char_masks` / `file_name_char_masks`) sweeps
/// every candidate index before any scoring occurs.  As a compact `Vec<u64>` it fits
/// 8 entries per 64-byte cache line.  Embedded in a `CachedEntry` (~160 bytes/entry)
/// the same sweep loads ~25× more cache lines, degrading L1 locality significantly.
///
/// The parallel-Vec layout is therefore intentional, not accidental tech debt.
/// Adding a new derived field requires updating `new()` and keeping all Vecs in sync —
/// enforce this by running the full test suite after any structural change.
pub struct SearchEngine {
    /// エントリ本体（`name` / `is_folder`）と、`target_path` をフォルダツリーの接頭辞共有で
    /// 保持する表現。フルパスは持たず、必要な時点で組み立てる（`search/path_store.rs` の `//!`）。
    entries: PathStore,
    /// 派生文字列の並列 Vec は `Box<str>` で保持する。これらは構築後に伸長しないため、
    /// `String` の容量ワード（8B/要素）が無駄になる。`str` へ Deref するので読み取り側は無変更。
    ///
    /// **`None` は「`entries[i].name` と同一」を意味する**（`assemble` が構築時に測って潰す）。
    /// `normalize_for_match` が名前をそのまま返す名前——既に小文字の ASCII と、変換対象を持たない
    /// CJK——がそれに当たり、実データでは 86.6% を占める。**`Option` で足りるのは
    /// `lower_names` に「無い」という状態が元から無いからである**（`lower_file_names` の
    /// `None` は「file name 成分が無い」を先に意味しており、そちらはフラグを別に要した）。
    /// **型は `Vec<Option<Box<str>>>` ではなく [`LowerNameColumn`]（アリーナ）である**——
    /// 1 エントリ 1 確保をやめ、spine（16 B × 件数）ごと消すための表現で、線上のバイト列は
    /// 変わっていない（正本は `crate::str_arena` の doc）。
    lower_names: LowerNameColumn,
    /// `None` は「file name 成分が無い」。内容が `lower_names[i]` と同一のときは
    /// `CompactEntry::file_name_is_lower_name` が立ち、ここは `None` に潰れている。
    ///
    /// **ディスク側の 3 状態のうち `SameAsLowerName` はここに残らない**（`assemble` がフラグへ
    /// 移す）ので、列としては [`LowerNameColumn`] と同じ 2 状態で足りる。
    lower_file_names: LowerFileColumn,
    /// Character-presence bitmask for lower_name (a-z: bits 0-25, 0-9: bits 26-35).
    /// Kept as a compact `Vec<u64>` — 8 entries per cache line — so the pre-filter sweep
    /// that discards non-matching candidates before scoring is L1-cache-friendly.
    /// Merging this into a per-entry struct would inflate the per-entry size ~20× and
    /// cause a measured 35–120% Fuzzy search regression (see struct-level doc comment).
    char_masks: SegVec<u64>,
    /// Character-presence bitmask for lower_file_name (same layout as char_masks).
    file_name_char_masks: SegVec<u64>,
    /// エントリ名をひらがな正規化したアリーナ（katakana→hiragana）。照合用に正規化した名前が
    /// ASCII のエントリは空である（ローマ字検索の対象外・#1658。規則は `build.rs` の `entry_kana`）。
    /// migemo 検索（ローマ字→かな変換マッチ）で使用。**`index.bin` の列ファイルは migemo が有効で
    /// 建てたときだけこの列を持つ**（#1563）。持たない列ファイルを読んだら、組み立てが表示名から建てる
    /// （`Self::set_kana`）。
    kana_lower_names: NameArena,
    /// 照合に使う文字列（`entry_view` が返す `lower_name` / `lower_file_name` と、kana の名前）のいずれかが
    /// パス区切り（`\` `/` `¥`）を含むか。**契約ではなく構築時に測った結果である**
    /// （`PathStore::sorted_by_path` と同じ形——`SearchEngine::new` は任意の `AppEntry` を
    /// 受け取れるので、「名前に区切りは入らない」を前提にしない）。
    ///
    /// false のとき、パスクエリでは name/file_name の照合を飛ばす。区切りを含む needle は区切りを含まない名前に
    /// 当たりえないことに拠る（論証の正本は `search/scoring.rs` の `skips_name_match` の doc が指す Lean の定理）。
    /// kana の照合も、kana のクエリが区切りを含むときは同じ理由で飛ばす（`skips_kana_match`・#1634）。
    /// kana の列も測るのは、kana の名前が区切りを含まないことを wana_kana の変換の性質に置かないためである。
    /// 外れた入力（区切りを含む表示名）は従来どおり照合を通る。
    ///
    /// 判定述語は [`crate::query::contains_path_sep`] 1 本で、クエリ側
    /// （`QueryPlan::needle_has_path_sep`）と**必ず同じ関数を通る**。
    any_name_has_path_sep: bool,
    /// incremental search の再利用状態（前回クエリ・候補・mode・kana query）。
    /// read（再利用判定）と write（検索後更新）を [`IncrementalCache`] のメソッドに閉じ、
    /// 述語や状態を足したときの read/write 対称更新漏れを防ぐ（#601）。
    incremental_cache: IncrementalCache,
    /// 各件が履歴に当たりうるかのビット列（#1664）。検索ごとの末尾セグメントの照合を、
    /// 1 件 1 ビットの読みに置き換える。**索引の列ではない**（列ファイルに載せず、組み立ては
    /// 空で始める）。同期は [`Self::sync_history_tails`]。
    history_bits: HistoryBits,
}

/// 履歴のビット列（`SearchEngine::history_bits`）。
///
/// **不変条件: `len` が索引の件数に等しい間、`covered` のどの末尾セグメントに当たる件も、
/// `bits` のビットが立っている。** 同期は、件数が違えば全件を組み直し、等しければ `covered` に
/// 無い末尾だけを全件の走査で足す（末尾が増えないかぎり何もしない）。
///
/// **ビットは下ろさない。** 履歴から消えた末尾（`prune`）の件は立ったまま残る。ビット列は
/// 「当たりうる」の上位集合で、立ちすぎた件は照合が 0 を返すので、結果は変わらない
/// （`HistoryLookup` の doc の論証と同じ）。`covered` はプロセスの間、増えるだけである。
#[derive(Default)]
struct HistoryBits {
    /// `bits` を組んだときの索引の件数。
    len: usize,
    /// ビットを立て終えた末尾セグメント。
    covered: FxHashSet<Box<str>>,
    /// `i` 番のビットは `bits[i / 64] >> (i % 64) & 1`。
    bits: Vec<u64>,
}

// **`SearchEngine` はスレッドをまたいで渡り（`PrebuiltIndex`）、rayon の並列走査が共有して読む。**
// 列の本体は生ポインタを持つ `crate::columns::Col` で、自動導出が外れうる。外れたらここで
// コンパイルが止まる。
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SearchEngine>();
};

/// incremental search（前回候補の再利用）の状態を集約する private 型（#601）。
/// ホットパスの並列 `Vec` とは別の小さな状態であり、専用型に閉じても cache locality は不変。
/// 再利用判定（read）と検索完了後の状態更新（write）を対にしてメソッド化し、述語追加時の
/// 対称更新漏れを型で防ぐ。全 5 フィールドは `Default`（空 query / 空候補 / mode 未設定 /
/// kana なし / パスクエリなし）で初期化し、初回検索は必ず full scan になる。
#[derive(Default)]
struct IncrementalCache {
    /// 正規化済み前回クエリ。
    prev_query: String,
    /// 前回一致した entry index 群。`max_results` truncation の**前**に全件保存する
    /// （top-k から落ちた一致も次回の再利用候補に残し、候補集合の縮小を防ぐ）。
    prev_candidates: Vec<usize>,
    /// 前回の SearchMode。
    prev_mode: Option<SearchMode>,
    /// 前回の kana_query 文字列。ローマ字→かな変換は非単調（"kan"→"かん", "kana"→"かな"）
    /// なため bool では不十分で、実値の prefix 比較が要る。
    prev_kana_query: Option<String>,
    /// 前回の `path_query`（パスクエリでなければ `None`）。`path_query` は `norm_query` と
    /// 別の正規化（生クエリ・NFC の合成）なので、単調性は実値の接頭辞で見る（#1669）。
    prev_path_query: Option<String>,
}

impl IncrementalCache {
    /// 次回のために集める全一致 index の上限（#1669・`SPEC.md`「4.2.1 インクリメンタル検索の
    /// 不変条件」）。一致がこれを超えたと分かった時点で、集めた分を捨てる（`prev_candidates` は空に
    /// なり、次の打鍵は全件の走査に戻るだけで結果は変わらない）。
    ///
    /// 非パスクエリは上限を置かない。パスクエリはビットマスクの前段を通らないので、全件近くが当たる
    /// `c:\` で集めると、集める費用が次の打鍵で得る分を上回る。上限は索引の件数の
    /// [`PATH_CANDIDATE_CAP_DIV`] 分の 1 である。
    fn candidate_cap(plan: &QueryPlan, entries: usize) -> usize {
        if plan.has_path_sep {
            entries / PATH_CANDIDATE_CAP_DIV
        } else {
            usize::MAX
        }
    }

    /// incremental search（前回候補の再利用）の可否を判定する（read のみ）。
    ///
    /// 全述語は「今回の候補集合 ⊆ 前回の候補集合」を保証する単調条件。
    ///
    /// - `!has_dot || prev_query.contains('.')`: "no-dot → dot" 遷移は full scan にフォールバック。
    ///   prev_candidates が file_name スコアリングなしで構築されており、file_name のみで
    ///   マッチするエントリが欠落して false negative になるのを防ぐ。
    /// - kana_monotonic: kana_query の単調性。(None,_)→OK / (Some curr, Some prev) は
    ///   `curr.starts_with(prev)` のとき候補が狭まる / (Some,None) は新規出現ゆえ full scan。
    ///   ローマ字→かな変換は非単調（"kan"→"かん", "kana"→"かな"）ゆえ実値比較が必要。
    /// - path_monotonic: `path_query` の単調性（#1669）。kana と同じ形で、(None,_)→OK /
    ///   (Some curr, Some prev) は `curr.starts_with(prev)` / (Some,None)（非パス → パス）は
    ///   full scan。パスの一致は `path_query` の部分文字列なので、接頭辞を伸ばせば狭まる。
    ///   正規化（trim・小文字化・`¥` `/` の統一・NFC の合成）が伸ばした先で前を書き換える
    ///   場合は、実値の接頭辞が崩れて full scan に落ちる。
    fn can_reuse(&self, plan: &QueryPlan, mode: SearchMode) -> bool {
        // **`..` を書かない。** 状態を足すと、ここで read の要否を決めるまでコンパイルが
        // 通らない——[`Self::update`] の同じ網羅パターンと対で、read / write の片側漏れのガードである。
        let Self {
            prev_query,
            prev_candidates,
            prev_mode,
            prev_kana_query,
            prev_path_query,
        } = self;
        let kana_monotonic = match (&plan.kana_query, prev_kana_query) {
            (None, _) => true,
            (Some(curr), Some(prev)) => curr.starts_with(prev.as_str()),
            (Some(_), None) => false,
        };
        let path_monotonic = match (&plan.path_query, prev_path_query) {
            (None, _) => true,
            (Some(curr), Some(prev)) => curr.starts_with(prev.as_str()),
            (Some(_), None) => false,
        };
        *prev_mode == Some(mode)
            && !prev_candidates.is_empty()
            && !prev_query.is_empty()
            && plan.norm_query.starts_with(prev_query.as_str())
            && (!plan.has_dot || prev_query.contains('.'))
            && kana_monotonic
            && path_monotonic
    }

    /// 再利用時に前回候補の所有権を取り出す（`std::mem::take` で `self` から移す）。
    fn take_candidates(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.prev_candidates)
    }

    /// 検索完了後に状態を更新する（write）。`candidates` は truncation 前の全一致 index
    /// ——ただし一致が [`Self::candidate_cap`] を超えたクエリでは**空である**（#1669）。
    /// `can_reuse` が read する全フィールドをここで対にして書き、対称更新漏れを構造で防ぐ。
    ///
    /// **残り 4 フィールド（`prev_query` / `prev_mode` / `prev_kana_query` / `prev_path_query`）は
    /// 条件づけない。**
    /// 止めると「`can_reuse` が read する全フィールドを `update` が書く」という上の対称
    /// 不変条件のほうが壊れる。候補が空になれば `!is_empty()` で再利用は落ちるので、
    /// 条件づける必要もない。
    fn update(
        &mut self,
        norm_query: String,
        candidates: Vec<usize>,
        mode: SearchMode,
        kana_query: Option<String>,
        path_query: Option<String>,
    ) {
        // **`..` を書かない。** 状態を足すと、ここで書くまでコンパイルが通らない
        // ——この網羅パターンが write 側の対称更新漏れのガードである。
        let Self {
            prev_query,
            prev_candidates,
            prev_mode,
            prev_kana_query,
            prev_path_query,
        } = self;
        *prev_query = norm_query;
        *prev_candidates = candidates;
        *prev_mode = Some(mode);
        *prev_kana_query = kana_query;
        *prev_path_query = path_query;
    }
}

impl SearchEngine {
    /// 履歴ブーストとデフォルト設定（migemo 無効）で検索する便宜 API。
    /// migemo（ローマ字→かな変換マッチ）を有効にするには
    /// [`Self::search_with_options`] に `migemo_enabled = true` の
    /// [`SearchOptions`] を渡すこと。
    pub fn search(
        &mut self,
        query: &str,
        max_results: usize,
        history: &HistoryStore,
        mode: SearchMode,
    ) -> Vec<SearchResult> {
        self.search_with_options(query, max_results, history, mode, SearchOptions::default())
    }

    pub fn search_with_options(
        &mut self,
        query: &str,
        max_results: usize,
        history: &HistoryStore,
        mode: SearchMode,
        options: SearchOptions,
    ) -> Vec<SearchResult> {
        if max_results == 0 {
            return Vec::new();
        }

        // 候補準備: クエリ解析・migemo/path クエリ・UTF-32 needle を 1 度だけ導出する。
        // norm_query が空のとき None（早期 return）。
        let Some(plan) = prepare_query_plan(query, mode, &options) else {
            return Vec::new();
        };

        // Phase 4: incremental search — クエリが前回クエリの単調拡張でモードが不変の
        // とき、前回のマッチ候補を再利用する。
        // 述語（no-dot→dot / kana 単調性 / path 単調性）と前回状態の read は
        // IncrementalCache::can_reuse に集約する。
        let use_incremental = self.incremental_cache.can_reuse(&plan, mode);

        // 次回のために集める全一致 index の上限（IncrementalCache::candidate_cap）。
        let collect_cap = IncrementalCache::candidate_cap(&plan, self.entries.len());
        // 葉をまたいで集めた件数を数え合わせ（COLLECT_TALLY_STEP）、上限を超えたと分かった葉から
        // 集めるのをやめる。上限の無いクエリ（非パス）では数え合わせない（共有の読みを一致ごとに
        // 乗せない）。
        let shared_tally = collect_cap != usize::MAX;
        let collected = CollectTally(AtomicUsize::new(0));
        let collected = &collected.0;

        // 再利用しない検索は添字を範囲のまま走査する。`Vec<usize>` へ集めると全件ぶんの確保と
        // 書き込みが全件走査のたびに乗る。
        //
        // **走査は 1 つの型のまま行う**——再利用時も範囲を回し、`map` の中で前回候補へ読み替える。
        // 再利用と全件で別の並列イテレータ（`rayon::iter::Either`）を組む形は、全規模で
        // この形より遅く、小さい索引のパスクエリでは集める形より遅かった（実測。額と、
        // 機序が推定に留まることは `PERFORMANCE.md`「採用: 検索の候補ごとの確保をやめる」）。
        let reused: Option<Vec<usize>> =
            use_incremental.then(|| self.incremental_cache.take_candidates());
        let reused: Option<&[usize]> = reused.as_deref();
        let candidate_count = reused.map_or(self.entries.len(), <[usize]>::len);

        // kana_lower_names は migemo 無効で構築されたとき空（issue #337）。
        // 構築時 migemo OFF → 検索時 migemo ON（kana_query=Some）のウィンドウで
        // self.kana_lower_names.get(i) が範囲外の添字で panic するのを防ぐ。
        // Copy な bool としてクロージャに move する（self への可変借用は不要）。
        let kana_available = !self.kana_lower_names.is_empty();
        // 履歴に当たりえない候補でキーの組み立てを省く（#1450）。検索 1 回に 1 度だけ作る。
        let history = HistoryLookup::new(history);
        // 候補ごとの末尾の照合をビット列の読みに置き換える（#1664）。**履歴を変える経路と
        // 索引を替える経路を、この同期がすべて覆う**——ほかの場所での同期は、この入口へ
        // 費用を乗せないための前倒しである（`Engine::from_material`・`Engine::record_launch`）。
        self.sync_history_tails(history.tails());
        let history = history.with_bits(&self.history_bits.bits);

        // 並列スコアリング: 各 task は自分の top-k ヒープを組み、reduce() で併合する。
        //
        // top-k 更新規則は TopK 型に一元化する（fold の単一候補挿入・reduce の task 統合が
        // 同じ push 規則を通す・#602）。fold state の Vec<usize> は top-k とは別に全一致 index を
        // 集める（incremental search cache 用。top-k から落ちた一致も残す）。
        //
        // **葉ごとの確保は 3 点の組で抑える**（#1280。額は
        // `PERFORMANCE.md`「採用: 検索の rayon の葉ごとの確保を減らす（#1280）」）: 葉の最初の一致で
        // 予約する・reduce に identity を渡さない（`reduce_with`）・join で連結の前に、足りない分だけを
        // 長さちょうど予約する。**3 点目を外してはならない**——外すと、葉が倍々で伸ばした `Vec` が
        // そのまま左辺になって根で 2 の冪まで膨らむ（`prev_candidates` として次の打鍵まで残る）。
        // 2 だけを入れた版では、Substring で壁時計も退行した。機序は分かっていない（最終容量だけを
        // 縮めても退行は残った）。
        //
        // **それでも根の容量は長さを超えうる。** join の予約は、左辺の余りが右辺の長さ以上なら
        // 何もせず、足りなければ長さちょうどへ確保し直す。ゆえに根に残る余りは、一致を持つ最も
        // 左の葉の余りまでである（一致がまばらな検索では予約の残りがそのまま残る）。
        //
        // 葉は `with_min_len` ゆえ、分割されれば候補をこの件数以上持ち、分割されなければ候補の
        // 全件が 1 枚に入る。ゆえに予約は葉の候補数を超えない。
        let leaf_reserve = MIN_PAR_CANDIDATES.min(candidate_count);
        let (top_k, all_match_indices, _): (TopK, Vec<usize>, bool) = (0..candidate_count)
            .into_par_iter()
            .map(|j| reused.map_or(j, |c| c[j]))
            .with_min_len(MIN_PAR_CANDIDATES)
            .fold(
                || (TopK::new(max_results), Vec::<usize>::new(), false),
                |(mut top_k, mut local_matches, mut overflowed), i| {
                    // スコアリング本体は score_one_entry に委譲する（bitmask pre-filter →
                    // name/file_name/kana/path スコア → 履歴ブースト → ScoredEntry 構築）。
                    // Some ⟺ マッチ成立。local_matches.push(i) は top-k 採否とは独立に
                    // 行い、top-k から落ちた一致も incremental cache に残す（縮小を防ぐ）。
                    // **収集は上限（collect_cap）を超えたと分かったら、集めた分を全部捨てて止める**
                    // （#1669・IncrementalCache::candidate_cap）。top_k.push は影響を受けないので結果は
                    // 変わらない。**一部だけ残してはならない**——次の打鍵がそれを使い回し、残りの一致を落とす。
                    if let Some(scored) =
                        self.score_one_entry(i, &plan, mode, kana_available, &history, options)
                    {
                        if !overflowed && local_matches.len() >= collect_cap {
                            overflowed = true;
                            local_matches = Vec::new();
                        }
                        // 葉をまたいで集めた件数を、`COLLECT_TALLY_STEP` 件ごとに数え合わせる。
                        // 数えた件数は一致の件数を超えない（足す時点で、その葉で刻みの件数ぶん一致している）
                        // ので、上限を超えたと見たら本当に超えている。逆に、刻みのぶん遅れて気づくので、
                        // 上限を少し超えて集めてから捨てることはある。
                        // ほかの葉が上限を超えたと数えていれば、この葉も集めない。それを知るのは、
                        // 刻みで足すとき（`fetch_add` の戻り値がほかの葉の分を含む）と、葉の最初の一致
                        // （予約の前）だけである。一致ごとには読まない——ほかの葉が刻みで書く共有の
                        // 件数を、全件が当たるクエリで一致ごとに読むことになる。
                        if !overflowed
                            && shared_tally
                            && if local_matches.is_empty() {
                                collected.load(Ordering::Relaxed) > collect_cap
                            } else {
                                local_matches.len() % COLLECT_TALLY_STEP == COLLECT_TALLY_STEP - 1
                                    && collected.fetch_add(COLLECT_TALLY_STEP, Ordering::Relaxed)
                                        + COLLECT_TALLY_STEP
                                        > collect_cap
                            }
                        {
                            overflowed = true;
                            local_matches = Vec::new();
                        }
                        if !overflowed {
                            // 容量 0 から倍々で伸ばすと葉ごとに十数回確保する。一致が少ない
                            // 葉でも、予約は同じ大きさで取る（大きさは `leaf_reserve` の上のコメント）。
                            if local_matches.capacity() == 0 {
                                local_matches.reserve_exact(leaf_reserve);
                            }
                            local_matches.push(i);
                        }
                        top_k.push(scored);
                    }

                    (top_k, local_matches, overflowed)
                },
            )
            // identity を渡すと、葉ごとに `TopK::new` と、葉の一致を空の `Vec` へ写す確保が乗る。
            // 葉は 1 枚以上できるので `None` は来ないが、来ても空の結果になる。
            .reduce_with(
                |(mut a_top, mut a_matches, a_over), (b_top, b_matches, b_over)| {
                    a_top.merge(b_top);
                    if a_over
                        || b_over
                        || a_matches.len() + b_matches.len() > collect_cap
                        || (shared_tally && collected.load(Ordering::Relaxed) > collect_cap)
                    {
                        return (a_top, Vec::new(), true);
                    }
                    // 左辺に一致が無ければ右辺をそのまま使う——新しく確保して写すと、identity を
                    // 外して消した写しが join の側に戻る。並びは変わらない（左辺は空である）。
                    if a_matches.is_empty() {
                        a_matches = b_matches;
                    } else {
                        a_matches.reserve_exact(b_matches.len());
                        a_matches.extend(b_matches);
                    }
                    (a_top, a_matches, false)
                },
            )
            .unwrap_or_else(|| (TopK::new(max_results), Vec::new(), false));

        // top_k は self（lower_names / entries）を借用しているため、先に所有 SearchResult へ
        // 変換して借用を終わらせてから incremental cache を write する
        // （all_match_indices は owned な Vec<usize> ゆえ write 順序の入れ替えは意味論に影響しない）。
        let results = top_k.into_results(&self.entries);

        // write: can_reuse が read する全状態を IncrementalCache::update で対にして更新する。
        // all_match_indices は top-k から落ちた一致も含む全件（ただし collect_cap を超えた
        // クエリでは空。#1669）。
        self.incremental_cache.update(
            plan.norm_query.into_owned(),
            all_match_indices,
            mode,
            plan.kana_query,
            plan.path_query,
        );

        results
    }

    /// 履歴のビット列を `history` に合わせる（[`Self::sync_history_tails`]）。
    ///
    /// 検索の入口が毎回同期するので、呼ばなくても結果は変わらない。**呼ぶのは、全件の走査を
    /// 打鍵の後の最初の検索から前へ移すときである**（起動と、起動を記録した後・`Engine`）。
    pub(crate) fn sync_history_bits(&mut self, history: &HistoryStore) {
        let lookup = HistoryLookup::new(history);
        self.sync_history_tails(lookup.tails());
    }

    /// 履歴のビット列を、末尾セグメントの集合 `tails` に合わせる（不変条件は [`HistoryBits`]）。
    ///
    /// 件数が組んだときと違えば（索引を伸ばした・初回）、全件を組み直す。等しければ、
    /// まだ覆っていない末尾だけを探し、無ければ集合の引き 1 回ずつで戻る。走査は rayon で
    /// 64 件（1 語）ずつ割る。照合は [`scoring::tail_in`]——素の答え
    /// （`HistoryLookup::may_hit_slow`）と同じ 1 本を通る。
    fn sync_history_tails(&mut self, tails: &FxHashSet<&str>) {
        let n = self.entries.len();
        let HistoryBits { len, covered, bits } = &mut self.history_bits;
        if *len != n || bits.len() != n.div_ceil(64) {
            *len = n;
            covered.clear();
            bits.clear();
            bits.resize(n.div_ceil(64), 0);
        }
        let fresh: FxHashSet<&str> = tails
            .iter()
            .copied()
            .filter(|t| !covered.contains(*t))
            .collect();
        if fresh.is_empty() {
            return;
        }
        let paths = &self.entries;
        bits.par_iter_mut().enumerate().for_each(|(w, word)| {
            for b in 0..64 {
                let i = w * 64 + b;
                if i >= n {
                    break;
                }
                if scoring::tail_in(&fresh, paths, i) {
                    *word |= 1 << b;
                }
            }
        });
        covered.extend(fresh.into_iter().map(Box::from));
    }

    /// テスト用: 同期済みのビット列で、`i` 番のビットが立っているか。
    #[cfg(test)]
    pub(crate) fn history_bit(&self, i: usize) -> bool {
        self.history_bits.bits[i / 64] >> (i % 64) & 1 == 1
    }

    /// 「最近起動した」候補。**呼び出し元はいずれも明示の操作である**——`/r` スラッシュコマンド（`src-tauri` の `launcher_controller`）とトレイの履歴メニュー。
    ///
    /// **ウィンドウを開くたび・クエリを消すたびには走らない。** [`Self::search_with_options`] は
    /// 空クエリに対して `Vec::new()` を返すだけで、ここを呼ばない。
    /// この一行が「全件走査が毎回のウィンドウ表示に乗る」という誤読を 2 度招いたので、頻度を
    /// 推測させない形にしてある——**頻度を書くなら呼び出し元を名指しする。**
    ///
    /// **照合表は探す側（履歴・高々 `max_results` 件）で組む。** 探される側（全エントリ）で
    /// 組むと索引の規模に比例した確保が毎回走り、312,377 エントリで 65.4 ms を実測した
    /// （`recent_launches` が返すのは既定 8 件である）。走査は 1 パスで、キーは
    /// [`scoring::with_normalized_key`] が導出する。
    pub fn recent_history(&self, history: &HistoryStore, max_results: usize) -> Vec<SearchResult> {
        // recent_launches() は正規化済みキーを返すため、照合側も同じ正規化を通した値で引く。
        let recent = history.recent_launches(max_results);
        if recent.is_empty() {
            return Vec::new();
        }
        let wanted: HashMap<&str, usize> = recent
            .iter()
            .enumerate()
            .map(|(rank, path)| (*path, rank))
            .collect();

        // rayon の collect は入力順を保つ。後勝ちで詰めることで、同じキーへ潰れる
        // エントリが複数あるときの取り分けを旧実装（HashMap への後勝ち collect）と揃える。
        // 借用ではなく index で拾う——索引はフルパスを連続したバイト列として持たず、
        // 正規化キーはスレッドローカルの一時バッファにしか無い（`path_store` の `//!`）。
        let hits: Vec<(usize, usize)> = (0..self.entries.len())
            .into_par_iter()
            .filter_map(|i| {
                scoring::with_normalized_key(&self.entries, i, |key| {
                    wanted.get(key).map(|&rank| (rank, i))
                })
            })
            .collect();
        let mut found: Vec<Option<usize>> = vec![None; recent.len()];
        for (rank, i) in hits {
            found[rank] = Some(i);
        }

        // フルパスの組み立ては高々 `max_results` 件に閉じる。
        let mut scratch = String::new();
        found
            .into_iter()
            .flatten()
            .map(|i| scoring::result_at(&self.entries, &mut scratch, i))
            .collect()
    }

    /// 索引の件数。
    ///
    /// **`&[AppEntry]` を貸す `entries()` は無い**——索引は `target_path` を圧縮して持ち、
    /// `AppEntry` の形では存在しないからである（`search/path_store.rs` の `//!`）。
    /// フルパスが要る呼び出し元は `search` / `recent_history` が返す `SearchResult` を使う。
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// 索引が `target_path` のバイト順に並んでいるか（**計測ハーネス専用の観測口**）。
    ///
    /// **製品はこれを読んで分岐してはならない**——分岐は `PathStore::cmp_paths` の内側に
    /// 閉じており、そこへ戻すためにこの値を外へ出していない。要るのは 1 つの理由による:
    /// **パスクエリのフレームコストは、このフラグで tie-break の経路が変わる**（真なら index の
    /// 比較、偽なら両辺のフルパスを組み立てる）。フラグは構築時の実測であって契約ではないので、
    /// **計測コードが「どちらの経路を測ったか」を出力に添えられなければ、その計測値は読めない。**
    ///
    /// PATH エントリのマージ（`IndexTree::extend_with_roots`）は**非空のときに限り**フラグを
    /// 下ろす。ゆえに「`include_path_env` が真か」は代理指標にならない。
    /// **`pub` にしない。** 唯一の crate 外の読み手は計測ハーネスであり、そちらは
    /// `Engine` の passthrough を通る（そこは `src-tauri/clippy.toml` が製品 crate で禁じている）。
    /// ここを `pub` にすると、**禁止の掛からない 2 つ目の綴り**が生まれる。
    pub(crate) fn sorted_by_path(&self) -> bool {
        self.entries.sorted_by_path()
    }

    /// 先頭から何件までがフルパスのバイト順に並んでいるか（**計測ハーネス専用の観測口**）。
    ///
    /// **`sorted_by_path` が偽でも 0 とは限らない。** PATH マージは末尾へ足すだけなので、
    /// マージ前の範囲は今もバイト順のままである——`cmp_paths` はその範囲の中でだけ
    /// index 比較の高速路へ入れる（契約は `PathStore::cmp_paths` の doc）。
    /// **読み手は crate 内の検知器だけなので `#[cfg(test)]` で閉じる。**
    /// 計測ハーネス（別 crate）が読むのは `Engine::sorted_by_path` であってこちらではない
    /// ——製品から届く綴りを増やさないほうが、禁止を 1 つ足すより強い。
    #[cfg(test)]
    pub(crate) fn sorted_prefix_len(&self) -> usize {
        self.entries.sorted_prefix_len()
    }

    /// 整列している範囲を 0 へ潰す（**A/B 検知器専用**・契約は `PathStore` の同名メソッド）。
    #[cfg(test)]
    pub(crate) fn force_unsorted_for_test(&mut self) {
        self.entries.force_unsorted_for_test();
    }

    /// 索引 `i` の表示名。
    pub fn entry_name(&self, i: usize) -> &str {
        self.entries.name_at(i)
    }
}

/// 照合が読む名前の列のどれかがパス区切りを含むか（`SearchEngine::any_name_has_path_sep` の測り方）。
///
/// **所有で組む経路（`assemble`）と列ファイルを解析する経路（`crate::indexer::colfile::parse`）と、
/// 旧版の列ファイルから派生の列を導き直す経路（`crate::indexer` の `rederive_derived_columns`）がここを通る**——舐める列を片方だけ変えると、片方の経路でだけ照合を飛ばして結果が黙って欠ける。
/// 後から列を足す経路（`SearchEngine::set_kana`・`SearchEngine::extend_with_path_entries`）は、
/// 足した分を同じ `crate::query::contains_path_sep` で測ってフラグへ OR する。
///
/// 連結バイト列を 1 パスずつ舐める。照合が読む文字列は、どれもこの 4 本のいずれかの部分文字列である。
/// 名前の照合（`entry_view` が返す 2 本）は表示名・`lower_names`・`lower_file_names` に在り
/// （`lower_names` の `None` は表示名を指し、file name 側は `Text` なら 3 本目、共有フラグが立てば
/// 1 本目か 2 本目に在る）、かなの照合はかなの列に在る（#1634。かなの列が空なら空の 2 片を渡す）。
/// アリーナは要素の区切りを持たないので、境界をまたいだ偽の一致はありうる。ただし誤る向きは
/// 「飛ばさない＝現行どおり」である。
pub(crate) fn names_have_path_sep(
    names: [&str; 2],
    lower: &LowerNameColumn,
    lower_file: &LowerFileColumn,
    kana: [&str; 2],
) -> bool {
    names
        .into_iter()
        .chain(lower.blobs())
        .chain(lower_file.blobs())
        .chain(kana)
        .any(crate::query::contains_path_sep)
}

#[cfg(test)]
mod tests;
