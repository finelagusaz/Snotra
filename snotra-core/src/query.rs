//! クエリと履歴キーの正規化、および文字存在ビットマスク計算。
//!
//! 照合用の正規化の唯一の入口 `normalize_for_match`（クエリとエントリ名の両側が通る・
//! SPEC §4.2。Unicode の合成（NFC）とラテン文字の折りたたみ `fold_latin` を含む。変える文字が
//! 無ければ `Cow` で借用）、パスマッチの照合用の合成 `compose_for_path_match`、
//! 履歴クエリキー正規化 `normalize_history_query_key`、検索/インデクサ
//! 双方が使う `char_bitmask`（bits 0-25 = a-z, 26-35 = 0-9）、migemo のかな変換 `to_kana`
//! を一元定義する。正規化が冪等である
//! ことは全コードポイントの検知器と 2 字の列の検知器で固定してある。

use std::borrow::Cow;

use icu_normalizer::properties::{CanonicalDecompositionBorrowed, Decomposed};
use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use nucleo_matcher::chars::{normalize as nucleo_normalize, to_lower_case};

/// ASCII ローマ字をひらがなに変換する（カタカナもひらがなに正規化）。
/// 非 ASCII 文字（漢字など）はそのまま通過する。
///
/// wana_kana 5.0.0 の `to_hiragana` は、直前の字と合成できない半角の濁点・半濁点（U+FF9E・U+FF9F）で
/// 戻らない（debug はパニック、release は無限ループ。PSeitz/wana_kana_rust#26・#1637）。そこで、
/// その印と入力に元からある U+E000 を、私用領域（Private Use Area）の字 U+E000 に置き換えて変換し、
/// 出力の U+E000 を元の字へ前から順に戻す。U+E000 は変換で順序を保って素通しされる。
/// 合成できない印は、出力にそのまま残る。
///
/// `to_hiragana` が戻る入力の出力は変えない。kana 列が `index.bin` に保存されるからである。
/// 一致の検証と撤去条件は `tests/to_kana_halfwidth_marks.rs` にある。
pub fn to_kana(s: &str) -> String {
    use wana_kana::ConvertJapanese;
    if !marks_that_cannot_combine(s).any(|(_, mark)| mark) {
        return s.to_hiragana();
    }
    let mut originals = Vec::new();
    let mut replaced = String::with_capacity(s.len());
    replaced.extend(marks_that_cannot_combine(s).map(|(c, mark)| {
        if mark || c == PRIVATE_USE_STANDIN {
            originals.push(c);
            PRIVATE_USE_STANDIN
        } else {
            c
        }
    }));
    let converted = replaced.to_hiragana();
    // 戻す字はどれも UTF-8 で 3 バイトなので、出力の長さは `converted` と同じ。
    let mut out = String::with_capacity(converted.len());
    let mut originals = originals.into_iter();
    for c in converted.chars() {
        out.push(if c == PRIVATE_USE_STANDIN {
            originals.next().unwrap_or(PRIVATE_USE_STANDIN)
        } else {
            c
        });
    }
    debug_assert!(
        originals.next().is_none(),
        "to_hiragana が U+E000 を素通ししなかった: {s:?}"
    );
    out
}

const PRIVATE_USE_STANDIN: char = '\u{E000}';

fn marks_that_cannot_combine(s: &str) -> impl Iterator<Item = (char, bool)> + '_ {
    let mut prev = None;
    s.chars().map(move |c| {
        let mark = is_mark_that_cannot_combine(prev, c);
        prev = Some(c);
        (c, mark)
    })
}

/// 字の集合は wana_kana 5.0.0 の半角の変換の木の写しである。木は深さ 2 で、2 段目は印の葉だけなので、
/// 合成できるかは直前の 1 字で決まる。写しのずれは `tests/to_kana_halfwidth_marks.rs` が検知する。
fn is_mark_that_cannot_combine(prev: Option<char>, c: char) -> bool {
    let bases = match c {
        '\u{FF9E}' => "ｳｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾊﾋﾌﾍﾎ",
        '\u{FF9F}' => "ﾊﾋﾌﾍﾎ",
        _ => return false,
    };
    !prev.is_some_and(|p| bases.contains(p))
}

/// [`normalize_for_match`] + パス区切り文字（`/` `¥`）を `\` に統一する。
/// 履歴キーの正規化はこの関数に一元化する（DRY）。
/// `record_launch`・`query_count`・`migrate_normalize_keys`・`search.rs` の
/// `path_history_key` が全て同じ正規化を使うことを保証する。
pub fn normalize_history_query_key(query: &str) -> Cow<'_, str> {
    let nq = normalize_for_match(query);
    if nq.contains('/') || nq.contains('\u{00a5}') {
        Cow::Owned(nq.replace(['/', '\u{00a5}'], "\\"))
    } else {
        nq
    }
}

/// パスマッチ（`SPEC.md`「4.1 検索方式」）の照合用の合成（NFC）。合成しなくてよければ `s` を、
/// 合成したら `buf` に書いた結果を返す（`buf` の中身は捨てられる）。
///
/// **パス側（`search/scoring.rs`）とクエリ側（`search/query_plan.rs` の `path_query`）が、この 1 つを
/// 通す。** 識別用のパスキー（`indexer::normalize_entry_key`）には当てない——当てると履歴のキーが
/// 変わる（#1394）。opener のパス条件の照合（`SPEC.md`「18.3 起動フロー」）も、`opener.rs` の
/// `match_key` と、保存される `target` の正規化（`normalize_opener_target`）からこれを通す。
/// 設定の `target` は識別用のキーではないので、大文字小文字と同じく保存の時点で揃える（#1399）。
///
/// 合成を飛ばすかは `s` 自身で決める（ASCII か、すでに NFC か）。**相手側が ASCII だからといって
/// 飛ばしてはならない**——NFC には非 ASCII を ASCII へ写す字がある（U+037E → `;`。検知器は
/// `search/tests/path.rs` の `path_match_composes_the_path_even_for_an_ascii_query`）。
pub(crate) fn compose_for_path_match<'a>(buf: &'a mut String, s: &'a str) -> &'a str {
    if s.is_ascii() {
        return s;
    }
    // 合成済みの接頭辞を切り出し、残りだけを合成する（`ComposingNormalizerBorrowed::normalize` と
    // 同じ手順で、接頭辞を 2 度走査しない）。
    let (head, tail) = NFC.split_normalized(s);
    if tail.is_empty() {
        return s;
    }
    buf.clear();
    buf.push_str(head);
    // `String` への書き込みは失敗しない。
    let _ = NFC.normalize_to(tail, buf);
    buf
}

/// 小文字化してから合成（NFC）する。互換分解（NFKC）はしない。小文字化を合成より先に置く——逆にすると、
/// `J` + U+030C が `ǰ`（U+01F0）に揃わない（検知器は照合側が `opener.rs` の
/// `find_matching_tools_lowercases_before_composing`、保存側が
/// `normalize_opener_target_composes_path_condition_and_extensions`）。
///
/// **opener の照合キーと、走査の除外（`exclude.rs`）の照合キーが、この 1 つを通す。** 除外では、設定の
/// 側と走査中に出会う名前の側が同じ規則で揃っていることが一致の根拠である。
pub(crate) fn lower_composed(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut buf = String::new();
    compose_for_path_match(&mut buf, &lower).to_owned()
}

/// パス区切り文字（`\` `/` `¥`）を 1 つでも含むか。
///
/// **クエリ側とエントリ側が同じ述語を通ることが、#1057 の最適化の根拠である。** パスクエリで
/// name の照合を飛ばしてよいのは「区切りを含む needle は、区切りを含まない名前に当たりえない」
/// からで（論証の正本は `search/scoring.rs` の `skips_name_match` の doc）、
/// **両辺を別々の判定で見た瞬間にその論証が切れる**。
/// ゆえに片方だけを書き換えられない形（この 1 関数）に閉じる。
///
/// `¥`(U+00A5) は日本語 Windows でバックスラッシュとして使われるため含める。
/// **`contains(['\\', '/', '¥'])` と 1 つに束ねないこと。** 複数 `char` のパターンは 1 文字ずつ
/// UTF-8 を復号して 3 通り比べる。単一 `char` の [`str::contains`] は memchr へ落ちるので、
/// **3 パスに分けるほうが速い**——束ねたくなる形が遅いほうである。額の正本は
/// `PERFORMANCE.md`「採用: パスクエリで name の Fuzzy スコアリングを行わない」の「対価」節
/// （**ここへ写さない**——写した数字が正本と食い違う事故を実際に踏んだ）。
#[inline]
pub fn contains_path_sep(s: &str) -> bool {
    s.contains('\\') || s.contains('/') || s.contains('\u{00a5}')
}

/// 1 文字がパス区切りか。[`contains_path_sep`] をその文字に当てる（区切りの一覧を写さない）。
#[inline]
pub(crate) fn is_path_sep(c: char) -> bool {
    contains_path_sep(c.encode_utf8(&mut [0; 4]))
}

/// Compute a character-presence bitmask for a lowercase ASCII string.
/// Bits 0-25 = 'a'-'z', bits 26-35 = '0'-'9'. All other chars are ignored.
/// Used by both `SearchEngine` (query-time pre-filter) and `IndexCache` (build-time persistence).
pub fn char_bitmask(lower: &str) -> u64 {
    let mut mask: u64 = 0;
    for b in lower.bytes() {
        match b {
            b'a'..=b'z' => mask |= 1u64 << (b - b'a'),
            b'0'..=b'9' => mask |= 1u64 << (26 + (b - b'0')),
            _ => {}
        }
    }
    mask
}

/// Character-presence bitmask for a single lowercase entry name (or file name).
/// ASCII strings get the bit-exact mask from [`char_bitmask`]; non-ASCII strings
/// (typically CJK, Arabic, etc. — `normalize_for_match` already folds Latin accents to
/// ASCII) get `u64::MAX` so `(query_mask & u64::MAX) == query_mask` always holds and
/// the entry is never excluded by the bitmask pre-filter. Using [`char_bitmask`] for them too
/// would drop Fuzzy matches: see `all_bits_necessary` in `formal/Snotra/Search/Prefilter.lean`.
///
/// Single definition shared by `search.rs` (Wave 2) and `indexer.rs` (cache build /
/// incremental extend) — previously duplicated in 3 call sites (issue #437).
#[inline]
pub fn name_char_mask(lower: &str) -> u64 {
    if lower.is_ascii() {
        char_bitmask(lower)
    } else {
        u64::MAX
    }
}

/// Character-presence bitmask for an optional lowercase file name. `None` (entry has no
/// file_name component) yields `0` — such entries cannot match via the file_name path,
/// so failing the bitmask pre-filter is correct. `Some` defers to [`name_char_mask`].
#[inline]
pub fn file_char_mask(lower_file_name: Option<&str>) -> u64 {
    lower_file_name.map_or(0, name_char_mask)
}

/// 1 エントリぶんの派生文字列が、どこまで上流と重複しているか。
///
/// チェーンは `lower_file_name` → `lower_name` → `name` の順で、各段が上流と一致すれば持たずに済む。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DerivedSharing {
    /// `lower_name` が `name` とバイト一致する（`normalize_for_match` が名前をそのまま返す）。
    pub lower_name_is_name: bool,
    /// `lower_file_name` が `lower_name` とバイト一致する。
    ///
    /// **`None`（file name 成分が無い）はここに含まれない。** 「無い」と「同一」は別の状態で
    /// あり、混ぜると `entry_view` が file name として `lower_name` を返す。
    pub file_name_is_lower_name: bool,
}

/// 派生文字列の共有を**測る**（推論しない）。
///
/// **記録側（`indexer::save_cache_sorted_in`）と適用側（`SearchEngine::assemble`）が同じ関数を
/// 通ることだけが、ディスクとメモリで潰れ方が一致する根拠である**（`normalize_entry_key_into`
/// と同じ理屈）。片方だけを書き換えると、索引はディスクの潰し方を信じて読み替えるので、
/// **結果が静かにずれる**——クラッシュも検索の失敗も起こさず、スコアだけが変わる。
///
/// **両方を同時に測るのは、呼び出し側に順序の責任を持たせないためである。** file name 側の
/// 比較相手は「潰す前の `lower_name`」であり、name 側を先に潰すとその相手が消えて共有を
/// 取りこぼす（結果は正しいまま削減だけが減るので、挙動テストでは検出されない）。
///
/// **`is_folder` から推論してはならない。** 実データでは folder の 100% が一致するが、それは
/// indexer の名前導出規則（folder は `file_name()`、file は `file_stem()`）の帰結であって、
/// `SearchEngine::new` が受け取る `AppEntry` の性質ではない。
#[inline]
pub fn measure_derived_sharing(
    name: &str,
    lower_name: &str,
    lower_file_name: Option<&str>,
) -> DerivedSharing {
    DerivedSharing {
        lower_name_is_name: lower_name == name,
        file_name_is_lower_name: lower_file_name == Some(lower_name),
    }
}

/// Derive the lowercase, accent-folded file name from an entry's `target_path`, or
/// `None` if the path has no file name component. Single definition shared by
/// `search.rs` (Wave 1) and `indexer.rs` (cache build / incremental extend) —
/// previously duplicated in 3 call sites (issue #437).
#[inline]
pub fn lower_file_name(target_path: &str) -> Option<String> {
    std::path::Path::new(target_path)
        .file_name()
        .and_then(|f| f.to_str())
        .map(|f| normalize_for_match(f).into_owned())
}

/// 1 文字ぶんの照合用の写像。ケースフォールディング → 小文字化 → 折りたたみ → 小文字化の順である。
///
/// **最初に、非 ASCII の字へ nucleo-matcher の単純ケースフォールディング（`chars::to_lower_case`）を
/// 当てる**（#1593）。小文字化だけでは揃わない、大文字にすると同じ字になる字（`µ` と `μ`・`ς` と `σ`）
/// を 1 つにする。照合器は畳まずに比べるので（`matcher_config`）、揃えるのはここだけである。
/// 小文字化より後に置くと、`ẛ` の冪等性が割れ、チェロキー文字が大文字の側へ寄る。表は
/// `case_fold_table_is_pinned` が固定している。
///
/// **最後の小文字化が冪等性を閉じる。** [`fold_latin`] は小文字を大文字へ写すことがあり
/// （`ʀ` → `R`・U+0262 `ɢ` → `G`）、そこで止めると 2 回目の適用で結果が変わる。
#[inline]
fn fold_char(c: char) -> impl Iterator<Item = char> {
    let c = if c.is_ascii() { c } else { fold_case(c) };
    c.to_lowercase()
        .map(fold_latin)
        .flat_map(char::to_lowercase)
}

/// 非 ASCII の字のケースフォールディング（[`fold_char`] の最初の段）。表の二分探索を
/// [`fold_char`] の外へ出し、ASCII の経路のインライン展開を保つ。
#[inline(never)]
fn fold_case(c: char) -> char {
    to_lower_case(c)
}

/// ラテン文字の折りたたみ（SPEC §4.2）。[`fold_char`] が小文字化した字に当てる。
///
/// 1. canonical 分解したときの基底文字が ASCII の英字なら、その英字（`ǘ`→`u`・`ẗ`→`t`）
/// 2. 上付き・下付き（U+2070〜U+209F）は、互換分解が ASCII の英字 1 字ならその英字（`ⁱ`→`i`）。
///    数字は畳まない
/// 3. [`NUCLEO_FOLD_END`] 未満の残り（分解できない `ł`・`ø`・`ß` など）は nucleo-matcher の写像
/// 4. それ以外は畳まない
///
/// **nucleo-matcher 0.3.1 の写像を使うのは 3 の範囲だけである。** その表は U+1D00 以降を誤った字へ
/// 写し（`ẗ`→`n`）、結合文字を 2 つ持つ字を畳まない（#1395）。3 の範囲の写像は
/// `fold_char_below_1d00_is_pinned` が固定している。照合器を替えずにこの写像を持つ理由は
/// `docs/adr/ADR-latin-fold-own-mapping.md`。
fn fold_latin(c: char) -> char {
    if c.is_ascii() {
        return c;
    }
    if let Some(base) = decomposed_base(c) {
        return base;
    }
    match c {
        '\u{2070}'..='\u{209F}' => {
            let mut buf = [0; 4];
            let d = NFKD.normalize(c.encode_utf8(&mut buf));
            let mut it = d.chars();
            match (it.next(), it.next()) {
                (Some(x), None) if x.is_ascii_alphabetic() => x,
                _ => c,
            }
        }
        _ if c < NUCLEO_FOLD_END => nucleo_normalize(c),
        _ => c,
    }
}

/// [`fold_latin`] が nucleo-matcher 0.3.1 の写像を使う範囲の上端（この字を含まない）。これ以降の
/// 0.3.1 の表は壊れている（#1395）。
const NUCLEO_FOLD_END: char = '\u{1D00}';

/// canonical 分解の先頭を辿った基底文字が、`c` と違う ASCII の英字ならそれを返す。
fn decomposed_base(c: char) -> Option<char> {
    let mut base = c;
    while let Decomposed::Expansion(first, _) = CANONICAL_DECOMPOSITION.decompose(base) {
        base = first;
    }
    (base != c && base.is_ascii_alphabetic()).then_some(base)
}

const CANONICAL_DECOMPOSITION: CanonicalDecompositionBorrowed<'static> =
    CanonicalDecompositionBorrowed::new();

/// Unicode の互換分解（NFKD）。[`fold_latin`] が上付き・下付きの字にだけ使う。
const NFKD: DecomposingNormalizerBorrowed<'static> = DecomposingNormalizerBorrowed::new_nfkd();

/// [`fold_char`] が `c` をそれ自身 1 文字へ写すか。借用の判定は、組み立てと同じ写像に
/// この問いを当てるだけで決める——別の条件を書くと、片方だけが変わる文字で割れる（#1310）。
#[inline]
fn folds_to_itself(c: char) -> bool {
    if c.is_ascii() {
        // ASCII では [`fold_latin`] は恒等であり、変わるのは大文字だけ（全コードポイントの
        // 検知器がこの近道も通す）。
        return !c.is_ascii_uppercase();
    }
    let mut it = fold_char(c);
    it.next() == Some(c) && it.next().is_none()
}

/// Unicode の合成（NFC）。分解済み（NFD）の `か` + U+3099 を `が` に揃える。
const NFC: ComposingNormalizerBorrowed<'static> = ComposingNormalizerBorrowed::new_nfc();

/// 「合成 → [`fold_once`]」を繰り返す上限。実測した最大は、2 字の列の検知器の母集団で 3 回、結合文字を
/// 2 つ続けた 3 字の列（一度きりの測定）で 4 回である（#1285）。
const MAX_COMPOSE_ROUNDS: usize = 8;

/// 照合用の正規化の唯一の入口（SPEC §4.2）。クエリとエントリ名の両側がこれを通る。
///
/// 合成（NFC）してから [`fold_once`] を当て、結果が NFC でなければもう一度繰り返す。返す値は
/// 「合成 → `fold_once`」の不動点（もう一度通しても変わらない値）である。`fold_once` の出力が
/// NFC なら次の 1 回は `fold_once` だけになり、`fold_once` は冪等だからである。
///
/// **1 回で止めてはならない。** 折りたたみで基底文字が変わると、後ろの結合文字と新たに合成できる
/// ようになる（`ł` + U+0301 → `l` + U+0301 → `ĺ` → `l`）。ASCII は合成で変わらないので、合成を飛ばす。
///
/// 変える文字が無ければ trim 済みの入力を借用で返す（ASCII の小文字と単一の空白だけのクエリは
/// 確保しない）。
///
/// 上限 [`MAX_COMPOSE_ROUNDS`] に達したときは、その時点の値を返す。**その値は冪等とは限らない**ので、
/// 履歴のクエリキーが記録時と読み込み時（`migrate_normalize_keys`）で割れうる。到達しないことは
/// 2 字の列の検知器が固定している。
///
/// 借用と所有の一致・冪等性は、全コードポイントと 2 字の列の検知器で固定してある
/// （`normalize_for_match_agrees_with_the_owned_reference_on_every_codepoint`・
/// `normalize_for_match_is_idempotent_on_every_codepoint`・
/// `normalize_for_match_is_idempotent_on_composing_pairs`）。
pub fn normalize_for_match(s: &str) -> Cow<'_, str> {
    let trimmed = s.trim();
    if trimmed.is_ascii() {
        return fold_once(trimmed);
    }
    let mut cur = compose_then_fold(trimmed);
    for _ in 1..MAX_COMPOSE_ROUNDS {
        if NFC.is_normalized(&cur) {
            break;
        }
        cur = Cow::Owned(compose_then_fold(&cur).into_owned());
    }
    debug_assert!(
        NFC.is_normalized(&cur),
        "合成と折りたたみが {MAX_COMPOSE_ROUNDS} 回で収まらない: {s:?}"
    );
    cur
}

/// 「合成 → [`fold_once`]」の 1 段。どちらも変えなければ借用のまま返す。
fn compose_then_fold(s: &str) -> Cow<'_, str> {
    match NFC.normalize(s) {
        Cow::Borrowed(b) => fold_once(b),
        Cow::Owned(o) => Cow::Owned(fold_once(&o).into_owned()),
    }
}

/// 合成を含まない 1 回分の正規化（[`normalize_for_match`] の反復の 1 段）。
///
/// 前後の空白を除き、空白類（`char::is_whitespace`）を `' '` へ揃えて連続を 1 つに圧縮し、
/// 各文字に [`fold_char`] を当てる。変える文字が無ければ trim 済みの入力を借用で返す。
fn fold_once(s: &str) -> Cow<'_, str> {
    let trimmed = s.trim();

    let mut prev_space = false;
    let borrowable = trimmed.chars().all(|ch| {
        if ch.is_whitespace() {
            let single = ch == ' ' && !prev_space;
            prev_space = true;
            single
        } else {
            prev_space = false;
            folds_to_itself(ch)
        }
    });
    if borrowable {
        return Cow::Borrowed(trimmed);
    }

    // 写した結果が空白になる文字も空白の連続として扱い、圧縮と前後の除去を写したあとの
    // 列に当てる。今の [`fold_char`] の写像にそういう文字は無い（全コードポイントで 0 件）が、
    // 表が変わって現れれば、ここで扱わない限り 2 回目の適用で結果が変わる——そのときは
    // 冪等性の検知器が落ちる。
    let mut out = String::with_capacity(trimmed.len());
    let mut pending_space = false;
    let mut push = |q: char| {
        if q.is_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(q);
        }
    };
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            push(' ');
        } else {
            fold_char(ch).for_each(&mut push);
        }
    }

    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::{
        DerivedSharing, char_bitmask, compose_for_path_match, measure_derived_sharing,
        name_char_mask, normalize_for_match, normalize_history_query_key, to_kana,
    };
    use nucleo_matcher::chars::{normalize as nucleo_normalize, to_lower_case};
    use std::borrow::Cow;

    /// **合成しなくてよい入力は、そのまま返してバッファに触れない**（#1394）。パスクエリの全件走査は
    /// 全キーをここへ通すので、ASCII と NFC 済みのキーで書き写しが起きると、その費用が全件に乗る。
    #[test]
    fn compose_for_path_match_returns_the_input_when_already_composed() {
        for s in ["c:\\tools\\app.exe", "c:\\ツール\\がーむ\\app.exe"] {
            let mut buf = String::from("untouched");
            let out = compose_for_path_match(&mut buf, s);
            assert!(std::ptr::eq(out, s), "{s:?}");
            assert_eq!(buf, "untouched", "{s:?}");
        }
    }

    /// 合成済みの接頭辞の後ろだけを合成しても、全体を合成した結果と一致する（#1394）。
    #[test]
    fn compose_for_path_match_composes_after_a_composed_prefix() {
        let mut buf = String::from("stale");
        assert_eq!(
            compose_for_path_match(&mut buf, "c:\\ツール\\か\u{3099}ーむ\\e\u{301}"),
            "c:\\ツール\\がーむ\\é"
        );
    }

    /// **`lower_file` が `None` のとき、共有フラグを立ててはならない。**
    ///
    /// `None` は「file name 成分が無い」であって「`lower_name` と同一」ではない。ここを
    /// 取り違えると `entry_view` が `Some(lower_name)` を返し、file name を持たないエントリが
    /// file name 経由でマッチする。**実データの影響は小さくない**——フォルダ 256,262 件は
    /// すべて `None` である（実運用点の内訳で folder 側が 0 件なのはそれが理由）。
    ///
    /// しかも `lower_name` 側も同時に潰れていると、素朴な `lower_file == lower_name` 比較は
    /// `None == None` で真になる。**その形はディスク由来の潰し済み入力でだけ現れる**ので、
    /// 潰す前の値どうしを比べるこの関数を通すことが唯一の防ぎ方である。
    #[test]
    fn absent_file_name_never_shares_even_when_lower_name_is_shared() {
        let s = measure_derived_sharing("Projects", "projects", None);
        assert!(!s.file_name_is_lower_name, "None は「同一」ではない");

        // `name` がそのまま小文字（= lower_name を潰せる）フォルダでも同じ。
        let s = measure_derived_sharing("projects", "projects", None);
        assert_eq!(
            s,
            DerivedSharing {
                lower_name_is_name: true,
                file_name_is_lower_name: false,
            }
        );
    }

    #[test]
    fn measures_both_sharings_independently() {
        // file と lower_name が一致し、name も小文字（両方潰せる）。
        assert_eq!(
            measure_derived_sharing("readme", "readme", Some("readme")),
            DerivedSharing {
                lower_name_is_name: true,
                file_name_is_lower_name: true,
            }
        );
        // name に大文字があるので lower_name は潰せないが、file は lower_name と同一。
        assert_eq!(
            measure_derived_sharing("README", "readme", Some("readme")),
            DerivedSharing {
                lower_name_is_name: false,
                file_name_is_lower_name: true,
            }
        );
        // file が別物（`file_stem` と `file_name` の差＝拡張子）。
        assert_eq!(
            measure_derived_sharing("firefox", "firefox", Some("firefox.lnk")),
            DerivedSharing {
                lower_name_is_name: true,
                file_name_is_lower_name: false,
            }
        );
    }

    /// **判定は「潰す前の値」に対して行う。** file name 側の比較相手は解決後の `lower_name`
    /// であり、name 側を先に潰すとその相手が消える。この関数が両方を同時に測るのは、
    /// 呼び出し側に順序の責任を持たせないためである（`assemble` はかつてコメントで
    /// 順序を約束していた）。
    #[test]
    fn file_name_sharing_is_measured_against_the_uncollapsed_lower_name() {
        // lower_name が name と同一（潰せる）でも、file 側の判定はその文字列に対して行う。
        let s = measure_derived_sharing("projects", "projects", Some("projects"));
        assert!(s.lower_name_is_name);
        assert!(
            s.file_name_is_lower_name,
            "name 側を先に潰した実装ではここが false になり、共有を取りこぼす"
        );
    }

    #[test]
    fn trim_and_lowercase() {
        assert_eq!(normalize_for_match("  HeLLo  "), "hello");
    }

    #[test]
    fn collapse_whitespace() {
        assert_eq!(normalize_for_match("a   b\t\tc"), "a b c");
    }

    #[test]
    fn requires_alloc_for_tabs() {
        let q = normalize_for_match("foo\tbar");
        assert!(matches!(q, Cow::Owned(_)));
        assert_eq!(q, "foo bar");
    }

    #[test]
    fn requires_alloc_for_fullwidth_space() {
        let q = normalize_for_match("foo\u{3000}bar");
        assert!(matches!(q, Cow::Owned(_)));
        assert_eq!(q, "foo bar");
    }

    #[test]
    fn requires_alloc_for_nbsp() {
        let q = normalize_for_match("foo bar");
        assert!(matches!(q, Cow::Owned(_)));
        assert_eq!(q, "foo bar");
    }

    /// 正規化後に空なら空を返す。空の扱いは呼び出し側の面が決める（SPEC §4.2）。
    #[test]
    fn whitespace_only_normalizes_to_empty() {
        assert_eq!(normalize_for_match(" \t\u{3000}\u{a0}"), "");
    }

    #[test]
    fn accent_folding_resume() {
        assert_eq!(normalize_for_match("résumé"), "resume");
        assert_eq!(normalize_for_match("RÉSUMÉ"), "resume");
    }

    #[test]
    fn accent_folding_cafe() {
        assert_eq!(normalize_for_match("Café"), "cafe");
    }

    #[test]
    fn accent_folding_naive() {
        assert_eq!(normalize_for_match("naïve"), "naive");
    }

    #[test]
    fn accent_folding_allocates() {
        let q = normalize_for_match("café");
        assert!(matches!(q, Cow::Owned(_)));
    }

    #[test]
    fn ascii_only_borrows() {
        let q = normalize_for_match("hello");
        assert!(matches!(q, Cow::Borrowed(_)));
    }

    #[test]
    fn lowercases_ascii_and_keeps_single_spaces() {
        assert_eq!(normalize_for_match("Hello World"), "hello world");
    }

    #[test]
    fn to_kana_converts_romaji_to_hiragana() {
        assert_eq!(to_kana("dokyu"), "どきゅ");
    }

    #[test]
    fn to_kana_converts_katakana_to_hiragana() {
        assert_eq!(to_kana("ドキュメント"), "どきゅめんと");
    }

    #[test]
    fn to_kana_normalizes_halfwidth_katakana() {
        // wana_kana 5.0 で半角カタカナの正規化が to_hiragana に入った（#365 / crate PR #21）。
        // to_kana はクエリと索引名の両方に対称適用されるため、半角カナ入力もひらがなとして
        // マッチするようになる。この有益な新挙動を回帰として固定する。
        assert_eq!(to_kana("ﾜﾅｶﾅ"), "わなかな");
        // 半角濁点（ﾞ U+FF9E）の合成も全角と同じく濁音ひらがなになる。
        assert_eq!(to_kana("ｶﾞ"), "が");
    }

    #[test]
    fn to_kana_keeps_halfwidth_marks_that_cannot_combine() {
        // 回帰テスト: 合成できない半角の濁点・半濁点がそのまま残る（#1637）。to_hiragana はこれらの
        // 入力で戻らず、差分照合では出力を比べられないので、ここで期待値を固定する。U+E000 を含む
        // 2 件は、元からある U+E000 と印の順が入れ替わらないことを見る。
        assert_eq!(to_kana("ｱﾞ"), "あﾞ");
        assert_eq!(to_kana("\u{E000}ﾞ"), "\u{E000}ﾞ");
        assert_eq!(to_kana("ﾞ\u{E000}ﾟ"), "ﾞ\u{E000}ﾟ");
        assert_eq!(to_kana("ﾞ"), "ﾞ");
        assert_eq!(to_kana("ﾟ"), "ﾟ");
        assert_eq!(to_kana("aﾞ"), "aﾞ");
        assert_eq!(to_kana("ｶﾞﾞ"), "がﾞ");
        assert_eq!(to_kana("ｶﾟ"), "かﾟ");
        assert_eq!(to_kana("ﾞｱ"), "ﾞあ");
    }

    #[test]
    fn to_kana_still_combines_halfwidth_marks_with_their_bases() {
        assert_eq!(to_kana("ｶﾞ"), "が");
        assert_eq!(to_kana("ﾊﾟ"), "ぱ");
        assert_eq!(to_kana("ｳﾞ"), "ゔ");
    }

    #[test]
    fn to_kana_fully_converts_when_possible() {
        // "dokyu" は完全にひらがなに変換され、ASCII アルファベットが残留しない。
        // kana_query ガード（ASCII 残留チェック）の前提を確認する。
        let result = to_kana("dokyu");
        assert!(
            !result.bytes().any(|b| b.is_ascii_alphabetic()),
            "完全に変換できるローマ字は ASCII アルファベットが残留しないはず: {}",
            result
        );
    }

    #[test]
    fn to_kana_leaves_ascii_residue_for_partial_romaji() {
        // "documents" の "ts" は wana_kana が単独のかなにマップできないため残留する。
        // → kana_query ガードが None にして migemo マッチをスキップする。
        let result = to_kana("documents");
        assert!(
            result.bytes().any(|b| b.is_ascii_alphabetic()),
            "部分変換で ASCII 残留が発生するはず: {}",
            result
        );
    }

    #[test]
    fn to_kana_passes_through_kanji() {
        let result = to_kana("書類");
        assert!(result.contains("書類"));
    }

    #[test]
    fn history_query_key_unifies_slash() {
        assert_eq!(normalize_history_query_key("tool/editor"), "tool\\editor");
    }

    #[test]
    fn history_query_key_unifies_yen() {
        assert_eq!(
            normalize_history_query_key("tool\u{00a5}editor"),
            "tool\\editor"
        );
    }

    #[test]
    fn history_query_key_folds_accents() {
        // normalize_for_match が é→e に折りたたむことを確認
        assert_eq!(normalize_history_query_key("café\\foo"), "cafe\\foo");
    }

    #[test]
    fn history_query_key_collapses_spaces() {
        // normalize_for_match が連続スペースを圧縮することを確認
        assert_eq!(
            normalize_history_query_key("my  tools\\foo"),
            "my tools\\foo"
        );
    }

    #[test]
    fn history_query_key_no_path_sep_passthrough() {
        // パス区切りなしの場合は normalize_for_match と同じ
        assert_eq!(normalize_history_query_key("hello"), "hello");
    }

    #[test]
    fn history_query_key_borrows_when_no_change() {
        // ASCII 小文字 + バックスラッシュのみの場合は Cow::Borrowed
        let result = normalize_history_query_key("tool\\editor");
        assert!(matches!(result, Cow::Borrowed(_)));
    }

    /// 常に所有で組み立てる素朴な参照実装。借用の判定を持たないので、`normalize_for_match`
    /// の借用路と所有路のどちらがずれても、この出力との不一致として現れる（#1310）。
    ///
    /// **合成は素の不動点で書く**——「合成 → 1 回分」を、結果が変わらなくなるまで繰り返す（#1285）。
    /// 製品の停止規則（出力が NFC なら止める）と同じ形にすると、1 回で止める誤りをこの比較が拾えない。
    /// 上限の誤りはここでは拾えない（全コードポイントの文脈に 3 回の反復を要する入力が無い）——それは
    /// 2 字の列の検知器が拾う。
    fn reference_normalize(s: &str) -> String {
        let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
        let mut cur = s.to_string();
        loop {
            let next = reference_fold_once(&nfc.normalize(&cur));
            if next == cur {
                return next;
            }
            cur = next;
        }
    }

    fn reference_fold_once(s: &str) -> String {
        let mapped: String = s
            .chars()
            .flat_map(|c| -> Vec<char> {
                if c.is_whitespace() {
                    vec![' ']
                } else {
                    let c = if c.is_ascii() {
                        c
                    } else {
                        nucleo_matcher::chars::to_lower_case(c)
                    };
                    c.to_lowercase()
                        .map(super::fold_latin)
                        .flat_map(char::to_lowercase)
                        .collect()
                }
            })
            .collect();
        mapped.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// 全コードポイントを、#1310 の表の文脈と空白をはさむ文脈に置いた入力。
    fn all_codepoint_inputs() -> impl Iterator<Item = String> {
        (0..=0x10FFFF_u32).filter_map(char::from_u32).flat_map(|c| {
            [
                format!("{c}"),
                format!("a{c}"),
                format!("A{c}x"),
                format!("x  {c}"),
                format!("{c} {c}"),
            ]
        })
    }

    fn report(failures: &[String]) -> String {
        format!(
            "{} 件: {:?}",
            failures.len(),
            failures.iter().take(8).collect::<Vec<_>>()
        )
    }

    /// **借用で返す条件と、所有で組み立てる結果が、全コードポイントで一致する**（#1310）。
    /// 借用で返るのは、組み立てた結果が trim 済みの入力と等しいときに限る——不一致は、
    /// 借用路が「変わらない」と判定した文字を所有路が変える形でしか起きない。
    #[test]
    fn normalize_for_match_agrees_with_the_owned_reference_on_every_codepoint() {
        let failures: Vec<String> = all_codepoint_inputs()
            .filter(|s| normalize_for_match(s) != reference_normalize(s).as_str())
            .map(|s| format!("{:?}", s))
            .collect();
        assert!(
            failures.is_empty(),
            "参照実装との不一致 {}",
            report(&failures)
        );
    }

    /// **正規化は冪等で、出力を入れ直すと借用で返る。** 履歴のキーは読み込みのたびに
    /// `migrate_normalize_keys` で正規化し直されるので、冪等でない文字を含むキーは
    /// 記録時の形と食い違う。`normalize_history_query_key` も同じ性質を持つ。
    #[test]
    fn normalize_for_match_is_idempotent_on_every_codepoint() {
        let mut failures = Vec::new();
        for s in all_codepoint_inputs() {
            let once = normalize_for_match(&s).into_owned();
            let twice = normalize_for_match(&once);
            if twice != once.as_str() || !matches!(twice, Cow::Borrowed(_)) {
                failures.push(format!("{:?} -> {:?} -> {:?}", s, once, twice));
            }
            let key = normalize_history_query_key(&s).into_owned();
            let key2 = normalize_history_query_key(&key);
            if key2 != key.as_str() || !matches!(key2, Cow::Borrowed(_)) {
                failures.push(format!("history {:?} -> {:?} -> {:?}", s, key, key2));
            }
        }
        assert!(failures.is_empty(), "冪等でない {}", report(&failures));
    }

    /// **NFD で書かれた名前は、NFC と同じ照合用の名前になる**（`SPEC.md`「4.2 クエリ正規化」・#1285）。
    /// アクセントは合成してから畳まれるので、ASCII に落ちてビットマスクも実マスクになる。
    #[test]
    fn nfd_and_nfc_normalize_to_the_same_key() {
        for (nfd, nfc) in [
            ("か\u{3099}いど", "がいど"),
            ("カ\u{3099}イド", "ガイド"),
            ("Cafe\u{301}", "Café"),
            ("\u{212b}", "Å"),
        ] {
            assert_eq!(
                normalize_for_match(nfd),
                normalize_for_match(nfc),
                "{nfd:?}"
            );
        }
        let cafe = normalize_for_match("Cafe\u{301}");
        assert_eq!(cafe, "cafe");
        assert_eq!(name_char_mask(&cafe), char_bitmask("cafe"));
    }

    /// **折りたたみで基底文字が変わり、続く結合文字と合成できるようになる列も、1 回で畳み切る**（#1285）。
    /// `ł` は U+0301 と合成しないが、`l` へ畳まれると `ĺ` に合成でき、そこから `l` へ畳まれる。
    /// 1 回だけ合成して畳む形は `l` + U+0301 を返し、2 回目の適用で結果が変わる。
    #[test]
    fn folding_that_enables_a_new_composition_is_closed_in_one_call() {
        assert_eq!(normalize_for_match("ł\u{301}"), "l");
        assert_eq!(normalize_for_match("Ł\u{301}x"), "lx");
    }

    /// 2 字の列の検知器の母集団。
    ///
    /// - 1 字目: 折りたたみで変わる字（[`folds_to_itself`](super::folds_to_itself) が偽）と、
    ///   canonical 分解の 1 字目
    /// - 2 字目: canonical 結合クラスが 0 でない字と、canonical 分解の 2 字目
    ///
    /// **折りたたみで変わらない 1 字目も外せない。** `a` + U+0344 では U+0344 が 2 つの結合文字へ
    /// 分解され、1 回目の結果が `a` + U+0301（`á` と合成できる）になる。
    ///
    /// 母集団の外に残る 1 字目（折りたたみで変わらず、canonical 分解の 1 字目でもない字）は、合成しても
    /// 変わらない。2 回目に変わりうるのは 2 字目の側だけで、その変化は 2 字目を単独で通しても起きるので、
    /// 全コードポイントの検知器（`{c}`・`a{c}` の文脈）が拾う。これは論証であり、残りの組（BMP だけで
    /// 約 6×10^7 件）は列挙していない。論証が弱い組は、一度きりの測定で補った（#1285）:
    ///
    /// - 1 字目が結合文字の組は、NFC の並べ替えで 2 字目と順序が入れ替わりうる。残りの 1 字目のうち
    ///   結合文字（987 字）× 2 字目の候補を、単独と `x` の後ろの両方で測り、非冪等 0 件だった
    /// - 折りたたみで変わる 2 字目（U+0363–U+036F の 13 字）を全コードポイントと組ませ、非冪等 0 件だった
    fn composing_pair_inputs() -> impl Iterator<Item = String> {
        use icu_normalizer::properties::{
            CanonicalCombiningClassMapBorrowed, CanonicalDecompositionBorrowed, Decomposed,
        };
        let all = || (0..=0x10FFFF_u32).filter_map(char::from_u32);
        let ccc = CanonicalCombiningClassMapBorrowed::new();
        let dec = CanonicalDecompositionBorrowed::new();
        let mut seconds: Vec<char> = all().filter(|&c| ccc.get32_u8(c as u32) != 0).collect();
        let pairs: Vec<(char, char)> = all()
            .filter_map(|c| match dec.decompose(c) {
                Decomposed::Expansion(a, b) => Some((a, b)),
                _ => None,
            })
            .collect();
        seconds.extend(pairs.iter().map(|&(_, b)| b));
        seconds.sort_unstable();
        seconds.dedup();
        let mut firsts: Vec<char> = all().filter(|&c| !super::folds_to_itself(c)).collect();
        firsts.extend(pairs.iter().map(|&(a, _)| a));
        firsts.sort_unstable();
        firsts.dedup();
        firsts
            .into_iter()
            .flat_map(move |a| seconds.clone().into_iter().map(move |b| format!("{a}{b}")))
    }

    /// **2 字の列でも冪等である**（#1285）。合成と折りたたみを 1 回ずつ当てる形は、全コードポイントの
    /// 単一字では冪等でも、2 字の列では約 7,700 件で 2 回目の結果が変わる。単一字の検知器では原理的に
    /// 見えないので、2 字の列を母集団にして別に固定する。全コードポイントの canonical 分解（NFD）列も通す。
    #[test]
    fn normalize_for_match_is_idempotent_on_composing_pairs() {
        let nfd = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd();
        let decomposed = (0..=0x10FFFF_u32)
            .filter_map(char::from_u32)
            .map(|c| nfd.normalize(&c.to_string()).into_owned());
        // 母集団が数百万件あるので並列に回す（debug で逐次だと 30 秒近くかかる）。
        use rayon::iter::{ParallelBridge, ParallelIterator};
        let mut failures: Vec<String> = composing_pair_inputs()
            .chain(decomposed)
            .par_bridge()
            .filter_map(|s| {
                let once = normalize_for_match(&s).into_owned();
                let twice = normalize_for_match(&once);
                (twice != once.as_str() || !matches!(twice, Cow::Borrowed(_)))
                    .then(|| format!("{:?} -> {:?} -> {:?}", s, once, twice))
            })
            .collect();
        failures.sort_unstable();
        assert!(failures.is_empty(), "冪等でない {}", report(&failures));
    }

    /// **ラテン文字の折りたたみは、分解したときの基底文字へ畳む**（`SPEC.md`「4.2 クエリ正規化」・#1395）。
    /// 規則は [`fold_latin`](super::fold_latin) の doc。0.3.1 の表が誤って写していた字のうち、分解で
    /// 英字にならない字は畳まない。
    #[test]
    fn latin_letters_fold_to_their_base_letter() {
        let cases = [
            ("ẗ", "t"),
            ("ḋ", "d"),
            ("Ḋ", "d"),
            ("ⁱ", "i"),
            ("ₕ", "h"),
            ("ǘ", "u"),
            ("Ǘ", "u"),
            ("ȫ", "o"),
            // 0.3.1 で正しく畳めていた字は変わらない。
            ("ł", "l"),
            ("ß", "s"),
            ("Č", "c"),
            ("é", "e"),
            // 分解で英字にならない字は畳まない（上付きの数字・小型大文字・反転した c）。
            ("⁹", "⁹"),
            ("ᴀ", "ᴀ"),
            ("ↄ", "ↄ"),
        ];
        let got: Vec<(&str, String)> = cases
            .iter()
            .map(|&(s, _)| (s, normalize_for_match(s).into_owned()))
            .collect();
        let want: Vec<(&str, String)> = cases.iter().map(|&(s, w)| (s, w.to_string())).collect();
        assert_eq!(got, want);
    }

    /// **0.3.1 で正しく畳めていた字は、自前の写像でも同じ字へ畳む**（#1395）。U+1D00 未満で、0.3.1 も
    /// 分解の規則も字を変える字を比べる——自前の写像は分解できない字に 0.3.1 の写像そのものを使うので、
    /// その字どうしを比べても循環する。循環しない比較はここだけで、残りは
    /// `fold_char_below_1d00_is_pinned` が固定する。
    #[test]
    fn fold_char_agrees_with_0_3_1_where_both_fold() {
        let mut compared = 0;
        let mut failures = Vec::new();
        for c in (0..u32::from(super::NUCLEO_FOLD_END)).filter_map(char::from_u32) {
            let Some(base) = super::decomposed_base(c) else {
                continue;
            };
            // 比べるのはどちらも製品の経路（小文字化 → 写像 → 小文字化）の出力である。分解の結果だけを
            // 比べると `fold_latin` の配線の誤りを見逃し、0.3.1 の表を直に引くと、先に小文字化する
            // 製品の経路と違う字（`İ` は小文字化で 2 字になる）を誤って数える。
            let lower: String = c.to_lowercase().collect();
            let old: String = c
                .to_lowercase()
                .map(nucleo_normalize)
                .flat_map(char::to_lowercase)
                .collect();
            if old == lower {
                continue;
            }
            compared += 1;
            let new: String = super::fold_char(c).collect();
            if new != old {
                failures.push(format!(
                    "{c:?}: 0.3.1 {old:?} / 新 {new:?}（分解 {base:?}）"
                ));
            }
        }
        assert!(compared > 0, "比べた字が 0 件では裏付けにならない");
        assert!(
            failures.is_empty(),
            "0.3.1 と食い違う {}",
            report(&failures)
        );
    }

    /// **U+1D00 未満の写像を固定する**（#1395）。0.3.1 の表を写さずに、依存の更新や規則の変更で写像が
    /// 動いたことに気づくための検知器である。動いたのが意図した変更なら、`index.bin` の版を上げてから
    /// この値を更新する（照合用の名前は `index.bin` に保存されている）。ラテン文字の折りたたみが字を
    /// 変えた出力（ケースフォールディングと小文字化だけでは出ない出力）がすべて ASCII であることも
    /// 確かめる。
    #[test]
    fn fold_char_below_1d00_is_pinned() {
        const PINNED: u64 = 0x3658_017e_9c99_b7bb;
        // FNV-1a（64 bit）。字ごとに出力と区切りを畳む。
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut non_ascii = Vec::new();
        for c in (0..u32::from(super::NUCLEO_FOLD_END)).filter_map(char::from_u32) {
            let out: String = super::fold_char(c).collect();
            let lower: String = to_lower_case(c).to_lowercase().collect();
            if out != lower && !out.is_ascii() {
                non_ascii.push(format!("{c:?} -> {out:?}"));
            }
            for b in out.bytes().chain([0xff]) {
                hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert!(
            non_ascii.is_empty(),
            "ASCII でない写像 {}",
            report(&non_ascii)
        );
        assert_eq!(hash, PINNED, "U+1D00 未満の写像が変わった（{hash:#018x}）");
    }

    /// **大文字にすると同じ字になる字は、同じ照合用の文字列になる**（`SPEC.md`「4.2 クエリ
    /// 正規化」・#1593）。照合器の単純ケースフォールディング（`chars::to_lower_case`）が写す先と
    /// 元は、正規化の後で区別できない。照合器は畳まずに等号で比べるので（`matcher_config`）、
    /// この性質が欠けた字は、片方の字で打つともう片方の名前に当たらない。
    #[test]
    fn case_fold_partners_normalize_to_the_same_string() {
        let failures: Vec<String> = ('\0'..=char::MAX)
            .filter(|&c| to_lower_case(c) != c)
            .filter_map(|c| {
                let (a, b) = (c.to_string(), to_lower_case(c).to_string());
                let (na, nb) = (normalize_for_match(&a), normalize_for_match(&b));
                (na != nb).then(|| format!("{c:?} -> {na:?} / {:?} -> {nb:?}", to_lower_case(c)))
            })
            .collect();
        assert!(failures.is_empty(), "揃わない {}", report(&failures));
    }

    /// **照合器の単純ケースフォールディングの表を固定する**（#1593）。正規化はこの表で畳むので
    /// （[`super::fold_char`]）、nucleo-matcher の版上げで表が動くと、`index.bin` に保存した照合用の
    /// 名前と食い違う。動いたのが意図した更新なら、`index.bin` の版を上げてからこの値を更新する。
    #[test]
    fn case_fold_table_is_pinned() {
        const PINNED: u64 = 0x7eea_48eb_a006_ec1a;
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for c in '\0'..=char::MAX {
            let f = nucleo_matcher::chars::to_lower_case(c);
            if f == c {
                continue;
            }
            for b in u32::from(c)
                .to_le_bytes()
                .into_iter()
                .chain(u32::from(f).to_le_bytes())
            {
                hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(
            hash, PINNED,
            "単純ケースフォールディングの表が変わった（{hash:#018x}）"
        );
    }
}
