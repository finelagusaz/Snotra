//! 除外の文字列の形・照合キー・glob・候補のテスト。

use super::*;

fn name(v: &str) -> ExcludeRule {
    ExcludeRule::Name(v.to_string())
}

/// フォルダの名前 `name` が、照合キー `pattern_key` の glob に当たるか。
fn name_matches(pattern_key: &str, name: &str) -> bool {
    PreparedName::new(name).matches(pattern_key)
}

fn path(v: &str) -> ExcludeRule {
    ExcludeRule::Path(v.to_string())
}

#[test]
fn parse_reads_both_kinds_and_trims_the_value() {
    assert_eq!(ExcludeRule::parse("name:.git"), Ok(name(".git")));
    assert_eq!(
        ExcludeRule::parse("name:  Code Cache "),
        Ok(name("Code Cache"))
    );
    assert_eq!(ExcludeRule::parse("path:%TEMP%"), Ok(path("%TEMP%")));
    assert_eq!(ExcludeRule::parse("path:C:\\Temp"), Ok(path("C:\\Temp")));
    assert_eq!(
        ExcludeRule::parse("path:\\\\server\\share\\x"),
        Ok(path("\\\\server\\share\\x"))
    );
}

#[test]
fn parse_rejects_each_malformed_shape() {
    use ExcludeRuleError::*;
    assert_eq!(ExcludeRule::parse(".git"), Err(UnknownKind));
    assert_eq!(ExcludeRule::parse("regex:.*"), Err(UnknownKind));
    // 前置は小文字だけを受ける。
    assert_eq!(ExcludeRule::parse("Name:.git"), Err(UnknownKind));
    assert_eq!(ExcludeRule::parse("name:"), Err(Empty));
    assert_eq!(ExcludeRule::parse("path:   "), Err(Empty));
    assert_eq!(ExcludeRule::parse("name:a\\b"), Err(NameHasSeparator));
    assert_eq!(ExcludeRule::parse("name:a/b"), Err(NameHasSeparator));
    assert_eq!(
        ExcludeRule::parse("path:\\\\?\\C:\\Temp"),
        Err(PathVerbatim)
    );
    assert_eq!(ExcludeRule::parse("path:C:"), Err(PathNotAbsolute));
    assert_eq!(ExcludeRule::parse("path:Temp"), Err(PathNotAbsolute));
}

/// `%` を含む値は展開してからでないと絶対パスか決まらないので、読み込みでは弾かない。
#[test]
fn parse_defers_the_absolute_check_for_a_value_with_a_variable() {
    assert_eq!(ExcludeRule::parse("path:%APPDATA%"), Ok(path("%APPDATA%")));
    assert_eq!(ExcludeRule::parse("path:x%Y%"), Ok(path("x%Y%")));
}

#[test]
fn new_matches_parse_of_the_prefixed_form() {
    assert_eq!(
        ExcludeRule::new(ExcludeKind::Name, " .git "),
        Ok(name(".git"))
    );
    assert_eq!(
        ExcludeRule::new(ExcludeKind::Path, "C:"),
        Err(ExcludeRuleError::PathNotAbsolute)
    );
}

#[test]
fn display_round_trips_through_parse() {
    for s in [
        "name:.git",
        "name:Code Cache",
        "path:%TEMP%",
        "path:C:\\Temp",
    ] {
        let r = ExcludeRule::parse(s).unwrap();
        assert_eq!(r.to_string(), s);
        assert_eq!(ExcludeRule::parse(&r.to_string()), Ok(r));
    }
}

#[test]
fn match_key_folds_case_and_canonical_equivalence() {
    assert_eq!(name("Cache").match_key(), name("cache").match_key());
    // NFD（e + U+0301）と NFC（é）は同じキーになる。
    assert_eq!(
        name("Caf\u{0065}\u{0301}").match_key(),
        name("Caf\u{00e9}").match_key()
    );
    // パスは区切り・末尾の `\`・大文字小文字を揃える。展開はしない。
    assert_eq!(path("C:/Temp/").match_key(), path("c:\\temp").match_key());
    assert_eq!(path("%TEMP%").match_key(), "%temp%");
}

#[test]
fn name_matches_a_literal_ignoring_case() {
    assert!(name_matches(".git", ".git"));
    assert!(name_matches(".git", ".GIT"));
    assert!(!name_matches(".git", ".github"));
    assert!(!name_matches("cache", "Cache2"));
    assert!(name_matches("code cache", "Code Cache"));
}

#[test]
fn name_matches_star_at_each_position() {
    assert!(name_matches("*cache", "GPUCache"));
    assert!(name_matches("cache*", "CacheStorage"));
    assert!(name_matches("c*e", "Cache"));
    assert!(name_matches("*cache*", "npm-cache-x"));
    assert!(!name_matches("*cache", "CacheStorage"));
    assert!(name_matches("*", "anything"));
    assert!(name_matches("a*b*c", "aXXbYYc"));
    assert!(!name_matches("a*b*c", "aXXbYY"));
}

#[test]
fn name_matches_question_mark_as_one_char() {
    assert!(name_matches("ca?he", "Cache"));
    assert!(!name_matches("ca?he", "Cahe"));
    assert!(!name_matches("ca?he", "Caache"));
}

#[test]
fn name_matches_a_non_ascii_name_through_the_same_key() {
    let key = name("Café").match_key();
    assert!(name_matches(&key, "CAF\u{0045}\u{0301}"));
    assert!(name_matches("caf?", "Caf\u{00e9}"));
    // ASCII の名前は非 ASCII のリテラルに当たらない。
    assert!(!name_matches(&key, "Cafe"));
}

/// `İ`（U+0130）は小文字化で 2 つの `char`（`i` + U+0307）になる。`?` は照合キーの `char` 1 つに
/// 当たるので、`?` 1 つでは当たらず 2 つで当たる。利用者の予想とずれうる点を固定しておく。
#[test]
fn question_mark_counts_chars_of_the_lowercased_key() {
    assert!(!name_matches("?", "\u{0130}"));
    assert!(name_matches("??", "\u{0130}"));
}

#[test]
fn presets_parse() {
    for p in exclude_presets() {
        assert_eq!(p.rules().len(), p.rules.len(), "{:?}", p.id);
    }
}

#[test]
fn contains_rule_compares_match_keys() {
    let current = vec![name(".GIT"), path("C:\\Temp\\")];
    assert!(contains_rule(&current, &name(".git")));
    assert!(contains_rule(&current, &path("c:/temp")));
    assert!(!contains_rule(&current, &name(".svn")));
    // 種別が違えば別物。
    assert!(!contains_rule(&current, &path(".git")));
}

#[test]
fn missing_preset_rules_returns_only_the_unregistered() {
    let vcs = exclude_presets()
        .iter()
        .find(|p| p.id == ExcludePresetId::VersionControl)
        .unwrap();
    assert_eq!(missing_preset_rules(vcs, &[]).len(), 3);
    let partial = vec![name(".Git")];
    assert_eq!(
        missing_preset_rules(vcs, &partial),
        vec![name(".svn"), name(".hg")]
    );
    let all = vec![name(".git"), name(".svn"), name(".hg")];
    assert!(missing_preset_rules(vcs, &all).is_empty());
}

#[derive(Deserialize)]
struct Holder {
    #[serde(default, deserialize_with = "deserialize_exclude_rules")]
    exclude: Vec<ExcludeRule>,
}

#[test]
fn deserialize_drops_only_the_unreadable_elements() {
    let h: Holder =
        toml::from_str(r#"exclude = ["name:.git", "regex:.*", "name:", 'path:%TEMP%']"#).unwrap();
    assert_eq!(h.exclude, vec![name(".git"), path("%TEMP%")]);
}

#[test]
fn deserialize_still_rejects_a_non_string_element() {
    assert!(toml::from_str::<Holder>("exclude = [1]").is_err());
}
