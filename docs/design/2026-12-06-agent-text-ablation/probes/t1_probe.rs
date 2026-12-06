//! Held-out probe for the ablation eval (#1593 acceptance criteria only).

use super::common::{empty_history, make_entries};
use crate::search::*;

fn hit(name: &str, query: &str, mode: SearchMode) -> bool {
    let mut engine = SearchEngine::new(make_entries(&[name, "Chrome"]));
    engine
        .search(query, 8, &empty_history(), mode)
        .iter()
        .any(|r| r.name == name)
}

/// The issue's table: every cell that should hit.
#[test]
fn probe_issue_table() {
    let all = [SearchMode::Prefix, SearchMode::Substring, SearchMode::Fuzzy];
    for q in ["µ", "µt", "µtorrent"] {
        for m in all {
            assert!(hit("µTorrent", q, m), "{m:?}: {q:?} -> µTorrent");
        }
    }
    for m in [SearchMode::Substring, SearchMode::Fuzzy] {
        assert!(hit("νομος", "ος", m), "{m:?}: ος -> νομος");
    }
    assert!(!hit("νομος", "ος", SearchMode::Prefix), "Prefix must not hit a non-prefix");
}

/// "Substring で当たる名前は、Fuzzy でも当たる" over every char the matcher's case folding touches.
#[test]
fn probe_substring_hit_implies_fuzzy_hit() {
    use nucleo_matcher::chars::to_lower_case;
    let mut chars: Vec<char> = ('\0'..=char::MAX)
        .filter(|&c| to_lower_case(c) != c)
        .flat_map(|c| [c, to_lower_case(c)])
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .collect();
    chars.sort_unstable();
    chars.dedup();
    assert!(chars.len() > 1000, "population {}", chars.len());
    let mut bad = Vec::new();
    for c in chars {
        let name = format!("{c}zz");
        let q = c.to_string();
        if hit(&name, &q, SearchMode::Substring) && !hit(&name, &q, SearchMode::Fuzzy) {
            bad.push(c);
        }
    }
    assert!(bad.is_empty(), "{} chars: {:?}", bad.len(), &bad[..bad.len().min(12)]);
}
