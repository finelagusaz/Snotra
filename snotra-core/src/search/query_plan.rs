//! 検索クエリ計画（`QueryPlan` と `prepare_query_plan`）を search.rs から分離（#599）。
//!
//! 1 回の検索呼び出しについて、正規化クエリ・dot/path 判定・bitmask・migemo かな
//! クエリ・UTF-32 needle・パス照合クエリ・履歴キーを**純粋に**導出する（エントリ走査も
//! 履歴更新も行わない自由関数）。正本は `crate::query` の正規化群であり、ここは検索固有の
//! 組み立て責務のみを持つ。incremental 判定と前回状態の read/write は親 `search.rs` の
//! `IncrementalCache`（`can_reuse` / `update`・#601）。
//!
//! **`has_path_sep` のクエリはビットマスク pre-filter をスキップする**——パスマッチは
//! 正規化キーへの Substring であり、名前のビットマスクでは候補を絞れない。ゆえに全エントリの
//! 走査が毎打鍵で走る唯一の経路になる（費用の計測コードは `tests/path_query_cost.rs`）。

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};

use memchr::memmem::Finder;
use nucleo_matcher::Utf32String;

use crate::indexer::normalize_entry_key;
use crate::query::{
    char_bitmask, compose_for_path_match, contains_path_sep, is_path_sep, normalize_for_match,
    normalize_history_query_key, to_kana,
};

use super::path_store::{BoundaryNeedle, PathAutomaton};
use super::{SearchMode, SearchOptions, kana_char_mask};

/// [`QueryPlan::path_split`] の通し番号の採番元。1 から振る（0 は、照合の状態をまだ求めていない段の印）。
static NEXT_SEARCH_ID: AtomicU64 = AtomicU64::new(1);

/// パスクエリの needle の割り方と、それに付けた検索 1 回ごとの通し番号（#1631）。
#[derive(Clone, Copy, Debug)]
pub(super) struct PathSplit {
    /// needle（[`QueryPlan::path_query`]）の最後の `\` の位置。
    pub(super) last_sep: usize,
    /// 検索 1 回ごとの通し番号。**親の照合状態は needle ごとの値なので、この番号で持ち主を見分ける**——
    /// 状態を持つカーソルはスレッドに住み、検索をまたいで残る（[`super::path_store::with_parent_match`]）。
    pub(super) search_id: u64,
}

/// 1 回の検索呼び出しでクエリから 1 度だけ導出する、スコアリング共有データ。
/// `search_with_options` の候補準備フェーズ（`prepare_query_plan`）が構築し、
/// `IncrementalCache::can_reuse` と `score_one_entry` が `&QueryPlan` で共有する。
/// `norm_query` のみ入力 `query` を借用しうる（ASCII 小文字クエリはゼロアロケーション）。
/// `needle_u32` は `norm_query` から生成後は独立（借用しない）。
pub(super) struct QueryPlan<'a> {
    /// 正規化済みクエリ（アクセント折畳み・連続スペース圧縮・小文字化）。
    pub(super) norm_query: Cow<'a, str>,
    /// `norm_query` が `.` を含むか（file_name スコアリングと incremental ガードに連動）。
    pub(super) has_dot: bool,
    /// 生クエリがパス区切り（`\` `/` `¥`）を含むか。
    pub(super) has_path_sep: bool,
    /// **`needle_u32` が**パス区切りを含むか（[`Self::has_path_sep`] は**生クエリ**を見る）。
    ///
    /// **2 つを取り違えてはならない。** クエリに区切りが在っても needle には無いことがある
    /// （Grapheme_Cluster_Break=Prepend の文字〈U+0600 など〉の直後の区切りは、書記素の先頭でないので
    /// needle から消える・#1588）。`has_path_sep` を条件に name の照合を飛ばすと、**その入力で
    /// name マッチだけが静かに消える**。
    /// パスマッチの発火（`path_query`）は `has_path_sep` が決める。
    pub(super) needle_has_path_sep: bool,
    /// ビットマスク pre-filter 用のクエリマスク。
    pub(super) query_mask: u64,
    /// migemo 用ひらがな変換クエリ（ASCII 残留や条件未達のとき `None`）。
    pub(super) kana_query: Option<String>,
    /// kana_query 用の損失あり文字存在マスク。kana_query がないときは `None`。
    pub(super) kana_query_mask: Option<u64>,
    /// `norm_query` の UTF-32 事前計算（Fuzzy マッチで全スレッド共有）。
    pub(super) needle_u32: Utf32String,
    /// パスマッチ用クエリ（生クエリベース・アクセント/連続スペース保持・合成〈NFC〉済み）。
    /// `has_path_sep` 時のみ。
    pub(super) path_query: Option<String>,
    /// パスクエリの履歴照合キー（`normalize_history_query_key` 由来）。`path_query` とは別。
    pub(super) path_history_key: Option<String>,
    /// `norm_query` の部分文字列照合器。**Substring モードのときだけ `Some`**（他のモードは
    /// 名前を `find` で照合しないので、使われない確保を打鍵ごとに乗せない）。
    ///
    /// **3 つの照合器はどれも検索 1 回に 1 度だけ作る**（#1281）。`str::find` は呼ぶたびに
    /// needle の前処理（Two-Way）をやり直すので、全件走査では候補の数だけそれを払っていた。
    /// 位置は `str::find` と一致する——needle は妥当な UTF-8 なので、最左のバイト一致は
    /// 必ず文字境界に来る。rayon の葉や fold-init で作り直してはならない（葉の数だけ確保が乗る）。
    pub(super) substring_finder: Option<Finder<'static>>,
    /// `kana_query` の照合器（`kana_query` が `Some` のときだけ `Some`）。
    pub(super) kana_finder: Option<Finder<'static>>,
    /// **`kana_query` が**パス区切りを含むか（`kana_query` が `None` なら偽）。
    ///
    /// **`needle_has_path_sep` で代えてはならない。** クエリの `/` は `to_kana` で `・` に変わり、
    /// needle には区切りが在っても kana のクエリには無い（`a/i` → `あ・い`）。needle で kana の照合を
    /// 飛ばすと、**その入力で kana のマッチだけが静かに消える**（#1634）。作り方は [`kana_matcher_inputs`]。
    pub(super) kana_has_path_sep: bool,
    /// `path_query` の照合器（`path_query` が `Some` のときだけ `Some`）。**`path_query` の
    /// 有無の判定は `path_query` の側で行う**——同じ意味の述語を 2 つの名前に分けない。
    pub(super) path_finder: Option<Finder<'static>>,
    /// `path_query` を最後の `\` で割った位置と通し番号。`path_query` が `\` を含むときだけ `Some`。
    pub(super) path_split: Option<PathSplit>,
    /// `path_query` の照合オートマトン（#1635）。`path_split` が `Some` で、needle が
    /// [`PathAutomaton::MAX_NEEDLE_LEN`] 以下のときだけ `Some`。
    pub(super) path_automaton: Option<PathAutomaton>,
}

impl QueryPlan<'_> {
    /// 親の照合状態を使う近道へ渡すもの（[`super::path_store::with_parent_match`]）。パスクエリでなければ `None`。
    pub(super) fn boundary_needle(&self) -> Option<BoundaryNeedle<'_>> {
        let split = self.path_split?;
        let needle = self.path_query.as_deref()?.as_bytes();
        Some(BoundaryNeedle {
            search_id: split.search_id,
            automaton: self.path_automaton.as_ref()?,
            head: &needle[..split.last_sep],
            tail: &needle[split.last_sep + 1..],
        })
    }
}

/// 検索呼び出しの候補準備フェーズ。クエリを解析して [`QueryPlan`] を組み立てる。
/// `norm_query` が空のとき `None`（呼び出し側は空結果を返す）。`self` 非依存の自由 fn。
pub(super) fn prepare_query_plan<'a>(
    query: &'a str,
    mode: SearchMode,
    options: &SearchOptions,
) -> Option<QueryPlan<'a>> {
    let norm_query = normalize_for_match(query);
    if norm_query.is_empty() {
        return None;
    }

    let has_dot = norm_query.contains('.');
    let query_mask = char_bitmask(&norm_query);

    // Migemo: ローマ字 ASCII クエリをひらがなに変換した kana_query を生成する。
    // kana に ASCII アルファベットが残留する場合（"dok" → "どk" 等）は None にする。
    let kana_query: Option<String> = if options.migemo_enabled
        && norm_query.is_ascii()
        && norm_query.chars().count() >= options.migemo_min_chars
    {
        let k = to_kana(norm_query.as_ref());
        if k != norm_query.as_ref() && !k.bytes().any(|b| b.is_ascii_alphabetic()) {
            Some(k)
        } else {
            None
        }
    } else {
        None
    };
    let kana_query_mask = kana_query.as_deref().map(kana_char_mask);

    // Pre-compute needle as UTF-32 once per search call and share it across threads.
    // Reusing the same Utf32String avoids repeated O(|query|) char conversion per entry.
    let (needle_u32, substring_finder, needle_has_path_sep) =
        matcher_inputs(norm_query.as_ref(), mode);

    // Path matching: クエリにパス区切り文字（\ / ¥）を含む場合、normalized_key（フルパス）
    // に対して Substring マッチを試みる。
    // normalize_for_match() は連続スペースを潰すが normalize_entry_key() は保持するため、
    // パスマッチ用クエリは生クエリから normalize_entry_key() 相当で正規化する。
    // これにより "C:\My  Tools\" のような連続スペースを含むパスにもマッチする。
    // ¥（U+00A5）は日本語 Windows でバックスラッシュとして使われるため対象に含める。
    let has_path_sep = contains_path_sep(query.trim());
    let path_query: Option<String> = if has_path_sep {
        // パス側と同じ関数列を通す: `¥` を `\` に揃えてから `normalize_entry_key`（trim・小文字化・
        // `/` → `\`）、そのあとに照合用の合成（`compose_for_path_match`・#1394）。`¥` の置換だけが
        // クエリ側に固有である（パス側は `¥` を区切りとして扱わない）。
        let pq = normalize_entry_key(&query.replace('\u{00a5}', "\\"));
        let mut buf = String::new();
        Some(compose_for_path_match(&mut buf, &pq).to_owned())
    } else {
        None
    };
    // 履歴キー: normalize_history_query_key で一元化（normalize_for_match + パス区切り統一）。
    // path_query は生クエリベースでスペース/アクセントの扱いが異なるため別途作る。
    let path_history_key: Option<String> = if has_path_sep {
        Some(normalize_history_query_key(query).into_owned())
    } else {
        None
    };

    let (kana_finder, kana_has_path_sep) = kana_query.as_deref().map(kana_matcher_inputs).unzip();
    let kana_has_path_sep = kana_has_path_sep.unwrap_or(false);
    let path_finder = path_query.as_deref().map(|p| Finder::new(p).into_owned());
    let path_split = path_query
        .as_deref()
        .and_then(|p| p.rfind('\\'))
        .map(|last_sep| PathSplit {
            last_sep,
            search_id: NEXT_SEARCH_ID.fetch_add(1, Ordering::Relaxed),
        });

    let path_automaton = path_split
        .and(path_query.as_deref())
        .and_then(|p| PathAutomaton::new(p.as_bytes()));

    Some(QueryPlan {
        path_automaton,
        substring_finder,
        kana_finder,
        kana_has_path_sep,
        path_finder,
        path_split,
        norm_query,
        has_dot,
        has_path_sep,
        needle_has_path_sep,
        query_mask,
        kana_query,
        kana_query_mask,
        needle_u32,
        path_query,
        path_history_key,
    })
}

/// kana の照合器と、kana のクエリが区切りを含むかを、同じ 1 つの `kana_query` から作る。
///
/// **2 つを同じ文字列から作ることが、`skips_kana_match` の論証の前提である**（正本は
/// `formal/Snotra/Search/SkipName.lean` の `skip_kana_sound`。モデルは照合器を `find kq` と写す）。
/// 判定を `norm_query` や needle で行わない理由は `QueryPlan::kana_has_path_sep` の doc。
/// この関数を変えると G-formal-links の指紋が赤になる（`formal/CLAUDE.md`「指紋が赤になったら」）。
fn kana_matcher_inputs(kana_query: &str) -> (Finder<'static>, bool) {
    (
        Finder::new(kana_query).into_owned(),
        contains_path_sep(kana_query),
    )
}

/// 照合器へ渡すもの（Fuzzy の needle・Substring の照合器）と、needle が区切りを含むかを `norm_query` から作る。
///
/// **3 つを同じ 1 つの文字列から作ることが、`skips_name_match` の論証の前提である**（正本は
/// `formal/Snotra/Search/SkipName.lean` の `skip_name_sound`。モデルは needle を `toU32 nq`、照合器を
/// `find nq` と写す）。区切りの判定は needle で行う（理由は `QueryPlan::needle_has_path_sep` の doc）。
/// needle の文字はすべて `norm_query` の文字なので、この 1 つの判定で 3 モードとも足りる。
/// この関数を変えると G-formal-links の指紋が赤になる（`formal/CLAUDE.md`「指紋が赤になったら」）。
fn matcher_inputs(
    norm_query: &str,
    mode: SearchMode,
) -> (Utf32String, Option<Finder<'static>>, bool) {
    let needle_u32 = Utf32String::from(norm_query);
    let substring_finder =
        (mode == SearchMode::Substring).then(|| Finder::new(norm_query.as_bytes()).into_owned());
    let needle_has_path_sep = needle_u32.slice(..).chars().any(is_path_sep);
    (needle_u32, substring_finder, needle_has_path_sep)
}
