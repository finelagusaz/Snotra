//! 走査の除外（`paths.exclude`）の型・文字列の形・照合キー・よく使う除外の候補。
//!
//! 除外は種別を前置した文字列 1 つで持つ: `name:<glob>`（走査中に出会うフォルダの名前に当てる）と
//! `path:<絶対パス>`（そのフォルダに当てる）。意味の正本は `SPEC.md`「3.1 インデックス対象」。
//! 走査での当て方（根ごとの絞り込み・降りない）は `indexer/scan.rs` が持つ。
//!
//! **照合キーは設定の側と走査の側が同じ [`lower_composed`] を通す**（小文字化してから NFC）。
//! 一致の根拠はこの 1 本であり、`normalize_entry_key`（識別用のパスキー）とは規則が違うので混ぜない。
//!
//! **読み込みは寛容である**（[`ExcludeList`]）。読めない要素はその要素だけを走査から外し、書き出すときは書き戻す——
//! 新しい種別を足した将来の版の設定を古い版が読んでも、設定全体が壊れた扱いにならず、古い版が保存しても消えないため。
//! [`ExcludeRuleError`] は文言を持たない（文言は設定アプリの `i18n.rs` が組み立てる）。

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

use crate::config::normalize_scan_path_key;
use crate::query::lower_composed;

/// 除外の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcludeKind {
    Name,
    Path,
}

impl ExcludeKind {
    fn prefix(self) -> &'static str {
        match self {
            ExcludeKind::Name => "name:",
            ExcludeKind::Path => "path:",
        }
    }
}

/// 除外 1 件。値は書かれたまま（前後の空白だけを除いて）持つ——小文字化や環境変数の展開はしない。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExcludeRule {
    Name(String),
    Path(String),
}

/// 除外の文字列を読めなかった理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcludeRuleError {
    /// `name:` / `path:` の前置が無いか、未知の前置。
    UnknownKind,
    /// 値が空（空白だけを含む）。
    Empty,
    /// `name:` の値が区切り（`\` か `/`）を含む。
    NameHasSeparator,
    /// `name:` の値が `.` か `..`（走査はこの名前のフォルダに出会わないので、どこにも当たらない）。
    NameIsDot,
    /// `path:` の値が `\\?\` で始まる（走査中のパスの綴りと一致しない）。
    PathVerbatim,
    /// `%` を含まない `path:` の値が絶対パス（`X:\` か `\\`）でない。
    PathNotAbsolute,
    /// `path:` の値が `.` か `..` の成分を含む（走査は成分をそのまま比べるので、どのフォルダにも当たらない）。
    PathDotSegment,
}

impl ExcludeRuleError {
    /// stderr に出す種別の名前（UI の文言ではない）。
    fn tag(self) -> &'static str {
        match self {
            ExcludeRuleError::UnknownKind => "unknown_kind",
            ExcludeRuleError::Empty => "empty",
            ExcludeRuleError::NameHasSeparator => "name_has_separator",
            ExcludeRuleError::NameIsDot => "name_is_dot",
            ExcludeRuleError::PathVerbatim => "path_verbatim",
            ExcludeRuleError::PathNotAbsolute => "path_not_absolute",
            ExcludeRuleError::PathDotSegment => "path_dot_segment",
        }
    }
}

/// `X:\`（`X:/`）か UNC（`\\`）で始まるか。`\\?\` は呼び出し側が先に弾く。
pub(crate) fn is_absolute_path(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || s.starts_with("\\\\")
        || s.starts_with("//")
}

impl ExcludeRule {
    /// 種別と値から作る（設定画面のモーダルの入口）。
    pub fn new(kind: ExcludeKind, value: &str) -> Result<Self, ExcludeRuleError> {
        let value = value.trim();
        if value.is_empty() {
            return Err(ExcludeRuleError::Empty);
        }
        match kind {
            ExcludeKind::Name => {
                if value.contains(['\\', '/']) {
                    return Err(ExcludeRuleError::NameHasSeparator);
                }
                if value == "." || value == ".." {
                    return Err(ExcludeRuleError::NameIsDot);
                }
                Ok(ExcludeRule::Name(value.to_string()))
            }
            ExcludeKind::Path => {
                if value.starts_with("\\\\?\\") || value.starts_with("//?/") {
                    return Err(ExcludeRuleError::PathVerbatim);
                }
                // `%` を含む値は展開してからでないと決まらないので、走査の側で確かめる。
                if !value.contains('%') && !is_absolute_path(value) {
                    return Err(ExcludeRuleError::PathNotAbsolute);
                }
                if value.split(['\\', '/']).any(|c| c == "." || c == "..") {
                    return Err(ExcludeRuleError::PathDotSegment);
                }
                Ok(ExcludeRule::Path(value.to_string()))
            }
        }
    }

    /// `name:<値>` / `path:<値>` を読む。前置は小文字だけを受ける。
    pub fn parse(s: &str) -> Result<Self, ExcludeRuleError> {
        for kind in [ExcludeKind::Name, ExcludeKind::Path] {
            if let Some(value) = s.strip_prefix(kind.prefix()) {
                return Self::new(kind, value);
            }
        }
        Err(ExcludeRuleError::UnknownKind)
    }

    pub fn kind(&self) -> ExcludeKind {
        match self {
            ExcludeRule::Name(_) => ExcludeKind::Name,
            ExcludeRule::Path(_) => ExcludeKind::Path,
        }
    }

    pub fn value(&self) -> &str {
        match self {
            ExcludeRule::Name(v) | ExcludeRule::Path(v) => v,
        }
    }

    /// 照合と重複の判定に使うキー。`Path` は展開しないまま揃える（展開は走査のたびに行う）。
    pub fn match_key(&self) -> String {
        match self {
            ExcludeRule::Name(v) => lower_composed(v),
            ExcludeRule::Path(v) => path_key(v),
        }
    }
}

impl fmt::Display for ExcludeRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.kind().prefix(), self.value())
    }
}

impl Serialize for ExcludeRule {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// `paths.exclude` の中身: 読めた除外と、読めなかった要素の書かれたままの文字列。
///
/// **読めない要素は走査に使わないが、書き出すときにそのまま書き戻す**（`//!`）。捨てたまま保存すると、
/// 将来の版が書いた除外を古い版の設定画面が保存しただけで消してしまう。読めた除外へは
/// `Vec<ExcludeRule>` として触る（`Deref`）。読めない要素は、設定画面では見せるだけで、編集も削除もできない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExcludeList {
    rules: Vec<ExcludeRule>,
    unreadable: Vec<String>,
}

impl ExcludeList {
    /// 書き出すものが何も無いか（読めない要素も無い）。`skip_serializing_if` に使う。
    pub fn is_unset(&self) -> bool {
        self.rules.is_empty() && self.unreadable.is_empty()
    }

    /// 読めなかった要素（書かれたまま）。
    pub fn unreadable(&self) -> &[String] {
        &self.unreadable
    }
}

impl From<Vec<ExcludeRule>> for ExcludeList {
    fn from(rules: Vec<ExcludeRule>) -> Self {
        Self {
            rules,
            unreadable: Vec::new(),
        }
    }
}

impl std::ops::Deref for ExcludeList {
    type Target = Vec<ExcludeRule>;
    fn deref(&self) -> &Vec<ExcludeRule> {
        &self.rules
    }
}

impl std::ops::DerefMut for ExcludeList {
    fn deref_mut(&mut self) -> &mut Vec<ExcludeRule> {
        &mut self.rules
    }
}

/// 読めた除外を先に、読めなかった要素を後に書く（順序は意味を持たない）。
impl Serialize for ExcludeList {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(self.rules.len() + self.unreadable.len()))?;
        for rule in &self.rules {
            seq.serialize_element(rule)?;
        }
        for raw in &self.unreadable {
            seq.serialize_element(raw)?;
        }
        seq.end()
    }
}

/// **読めない要素はその要素だけを走査から外し、要素ごとに種別を stderr に出す**（`//!`）。
/// 文字列でない要素は TOML の型の誤りとして読み込みの失敗になる（今までの不正な設定の扱い）。
impl<'de> Deserialize<'de> for ExcludeList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Vec::<String>::deserialize(deserializer)?;
        let mut list = ExcludeList::default();
        for s in raw {
            match ExcludeRule::parse(&s) {
                Ok(r) => list.rules.push(r),
                Err(e) => {
                    eprintln!(
                        "[config] paths.exclude: kept an unreadable element out of the scan ({})",
                        e.tag()
                    );
                    list.unreadable.push(s);
                }
            }
        }
        Ok(list)
    }
}

/// パスの照合キー: 区切り・末尾の `\` を揃え（[`normalize_scan_path_key`]）、小文字化してから合成する。
/// 走査の根のキーと `path:` のキーはどちらもこれを通す。
pub(crate) fn path_key(path: &str) -> String {
    lower_composed(&normalize_scan_path_key(path))
}

/// 走査中のフォルダの名前を、規則に当てる形へ 1 回だけ用意したもの。
///
/// **ASCII の名前は確保しない**（走査は全ディレクトリでこれを作る）。非 ASCII の名前だけ
/// [`lower_composed`] を 1 回通し、規則の数だけ作り直さない。
pub(crate) struct PreparedName<'a> {
    raw: &'a str,
    /// 非 ASCII の名前の照合キーを `char` に割ったもの。ASCII の名前では `None`。
    composed: Option<Vec<char>>,
}

impl<'a> PreparedName<'a> {
    pub(crate) fn new(name: &'a str) -> Self {
        let composed = (!name.is_ascii()).then(|| lower_composed(name).chars().collect());
        Self {
            raw: name,
            composed,
        }
    }

    /// 照合キー `pattern_key` の glob に当たるか。`*` は 0 文字以上、`?` は 1 文字（照合キーの
    /// `char` 1 つ）に当たる。
    pub(crate) fn matches(&self, pattern_key: &str) -> bool {
        match &self.composed {
            // ASCII の名前の照合キーは ASCII の小文字化と同じ。非 ASCII のリテラルを含むパターンには
            // 当たらない（`?` と `*` は ASCII なので、照合はバイト単位で足りる）。
            None => {
                pattern_key.is_ascii()
                    && glob(
                        pattern_key.as_bytes(),
                        self.raw.as_bytes(),
                        (b'*', b'?'),
                        |p, n| p == n.to_ascii_lowercase(),
                    )
            }
            Some(n) => {
                let p: Vec<char> = pattern_key.chars().collect();
                glob(&p, n, ('*', '?'), |a, b| a == b)
            }
        }
    }

    /// 照合キー（`path:` の木の成分と比べる）。
    pub(crate) fn key(&self) -> String {
        match &self.composed {
            None => self.raw.to_ascii_lowercase(),
            Some(n) => n.iter().collect(),
        }
    }
}

/// `*` と `?` だけの glob。最後の `*` の位置だけを覚えるバックトラックで、最悪でも O(n·m)。
fn glob<T: Copy + PartialEq>(
    p: &[T],
    n: &[T],
    (star, question): (T, T),
    eq: impl Fn(T, T) -> bool,
) -> bool {
    let (mut pi, mut ni) = (0, 0);
    let mut last_star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && p[pi] == star {
            last_star = Some((pi, ni));
            pi += 1;
        } else if pi < p.len() && (p[pi] == question || eq(p[pi], n[ni])) {
            pi += 1;
            ni += 1;
        } else if let Some((sp, sn)) = last_star {
            pi = sp + 1;
            ni = sn + 1;
            last_star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == star)
}

/// よく使う除外の候補の識別子。表示名は設定アプリの `i18n.rs` が引く。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcludePresetId {
    VersionControl,
    NodeModules,
    PythonCache,
    ChromiumCache,
    Temp,
    WindowsUpdateTemp,
}

/// よく使う除外の候補 1 つ（押すと足す除外の組）。
pub struct ExcludePreset {
    pub id: ExcludePresetId,
    pub rules: &'static [&'static str],
}

impl ExcludePreset {
    /// 候補の除外。リテラルはテスト（`presets_parse`）が読めることを保証する。
    pub fn rules(&self) -> Vec<ExcludeRule> {
        self.rules
            .iter()
            .filter_map(|s| ExcludeRule::parse(s).ok())
            .collect()
    }
}

const PRESETS: &[ExcludePreset] = &[
    ExcludePreset {
        id: ExcludePresetId::VersionControl,
        rules: &["name:.git", "name:.svn", "name:.hg"],
    },
    ExcludePreset {
        id: ExcludePresetId::NodeModules,
        rules: &["name:node_modules"],
    },
    ExcludePreset {
        id: ExcludePresetId::PythonCache,
        rules: &["name:__pycache__"],
    },
    ExcludePreset {
        id: ExcludePresetId::ChromiumCache,
        rules: &[
            "name:Cache",
            "name:Code Cache",
            "name:GPUCache",
            "name:CacheStorage",
            "name:IndexedDB",
            "name:Service Worker",
        ],
    },
    ExcludePreset {
        id: ExcludePresetId::Temp,
        rules: &["path:%TEMP%"],
    },
    ExcludePreset {
        id: ExcludePresetId::WindowsUpdateTemp,
        rules: &["path:%WINDIR%\\WinSxS\\Temp"],
    },
];

/// よく使う除外の候補。
pub fn exclude_presets() -> &'static [ExcludePreset] {
    PRESETS
}

/// `current` に、照合キーが `rule` と同じ除外があるか。
pub fn contains_rule(current: &[ExcludeRule], rule: &ExcludeRule) -> bool {
    let key = rule.match_key();
    current
        .iter()
        .any(|r| r.kind() == rule.kind() && r.match_key() == key)
}

/// 候補のうち、`current` に照合キーが同じものが無い除外。空なら「追加済み」。
pub fn missing_preset_rules(preset: &ExcludePreset, current: &[ExcludeRule]) -> Vec<ExcludeRule> {
    preset
        .rules()
        .into_iter()
        .filter(|r| !contains_rule(current, r))
        .collect()
}

#[cfg(test)]
mod tests;
