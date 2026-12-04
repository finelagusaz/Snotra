//! 実験の記録（cargo はこのファイルをコンパイルしない）: Lean の定理が要求した仮定を、Rust の実物で測ったテスト。
//!
//! 走らせ方: `snotra-core/src/search/tests/` へ置き、同ディレクトリの `mod.rs` に `mod lean_premises;` を足す。
//! Linux で走らせるときは `snotra-core/src/indexer/scan.rs` の Windows 専用 API（3 か所）を `cfg(windows)` で
//! 包む必要がある。Linux では `Path::file_name` が `\` を区切りにしないので、パスは `/` 区切りで書いてある。
//! 関数名は `premise_` で始めない（`premise_` は formal の検知器の名前で、G-formal-links がどの Lean の仮定からも
//! 名指されていない `premise_` を赤にする）。
use super::common::empty_history;
use crate::indexer::AppEntry;
use crate::query::{contains_path_sep, normalize_for_match};
use crate::search::*;
use nucleo_matcher::Utf32String;

const SEPS: [char; 3] = ['\\', '/', '\u{00a5}'];

fn all_chars() -> impl Iterator<Item = char> {
    (0..=0x10FFFF_u32).filter_map(char::from_u32)
}

fn u32_chars(s: &str) -> Vec<char> {
    match Utf32String::from(s) {
        Utf32String::Ascii(b) => b.chars().collect(),
        Utf32String::Unicode(v) => v.to_vec(),
    }
}

/// T2 (U2): needle の変換（`Utf32String::from`）は区切りを残すか。
#[test]
fn experiment_premise_u2_needle_keeps_separator() {
    let mut raw_fail = Vec::new();
    let mut reachable = Vec::new();
    for c in all_chars() {
        for s in SEPS {
            let q = format!("{c}{s}");
            if !u32_chars(&q).iter().any(|x| SEPS.contains(x)) {
                raw_fail.push((c, s));
            }
            // 製品の経路: needle は normalize_for_match の後。
            let nq = normalize_for_match(&q);
            if contains_path_sep(&nq) && !u32_chars(&nq).iter().any(|x| SEPS.contains(x)) {
                reachable.push((c, s, nq.into_owned()));
            }
        }
    }
    eprintln!("U2 raw failures: {}", raw_fail.len());
    eprintln!("U2 failures after normalize_for_match: {}", reachable.len());
    for (c, s, nq) in reachable.iter().take(12) {
        eprintln!("  U+{:04X} + {s:?} -> norm {:?} -> needle {:?}", *c as u32, nq, u32_chars(nq));
    }
    let mut firsts: Vec<u32> = reachable.iter().map(|(c, _, _)| *c as u32).collect();
    firsts.dedup();
    eprintln!("  distinct first chars: {} {:X?}", firsts.len(), &firsts[..firsts.len().min(40)]);
}

/// T2 (Z2): ignore_case の小文字化（nucleo の to_lower_case）が区切りを作らないか。
#[test]
fn experiment_premise_z2_case_fold_does_not_create_separator() {
    let bad: Vec<char> = all_chars()
        .filter(|&d| SEPS.contains(&nucleo_matcher::chars::to_lower_case(d)) && !SEPS.contains(&d))
        .collect();
    eprintln!("Z2 failures: {} {:X?}", bad.len(), bad.iter().map(|c| *c as u32).collect::<Vec<_>>());
}

/// T1 (A)〜(F): 標準ライブラリの to_lowercase / is_whitespace。
#[test]
fn premises_t1() {
    let (mut a, mut c_, mut d, mut e) = (0, 0, 0, 0);
    for c in all_chars() {
        let low: Vec<char> = c.to_lowercase().collect();
        if c.is_ascii() && c != '/' && low != vec![c.to_ascii_lowercase()] { a += 1; }
        if c != '/' && c != '\\' && low.contains(&'\\') { c_ += 1; }
        if c.is_whitespace() && !low.iter().all(|x| x.is_whitespace()) { d += 1; }
        if !c.is_whitespace() && (low.is_empty() || low.iter().any(|x| x.is_whitespace())) { e += 1; }
    }
    let b = '\\'.to_lowercase().collect::<Vec<_>>() == vec!['\\'];
    let f = !'\\'.is_whitespace() && !'/'.is_whitespace();
    eprintln!("T1: A fail={a} B ok={b} C fail={c_} D fail={d} E fail={e} F ok={f}");
}

/// U2 の破れが製品の検索結果を変えるか（skip が効く索引と効かない索引の差分）。
#[test]
fn u2_end_to_end_differential() {
    let entry = |n: &str, p: &str| AppEntry { name: n.into(), target_path: p.into(), is_folder: false };
    for c in ['\u{0600}', '\u{0605}', '\u{110BD}', '\u{0D4E}'] {
        let name = format!("{c}abc");
        let query = format!("{c}/");
        // A: どの名前も区切りを含まない → skip_name が効く
        let mut a = SearchEngine::new(vec![entry(&name, "D:/x/y.exe")]);
        // B: 区切りを含む名前が 1 件ある → skip_name は効かない（全件で照合）
        let mut b = SearchEngine::new(vec![entry(&name, "D:/x/y.exe"), entry("p\\q", "E:/z/w.exe")]);
        for mode in [SearchMode::Fuzzy, SearchMode::Substring, SearchMode::Prefix] {
            let ra: Vec<String> = a.search(&query, 8, &empty_history(), mode).into_iter().map(|r| r.name).collect();
            let rb: Vec<String> = b.search(&query, 8, &empty_history(), mode).into_iter().map(|r| r.name).collect();
            eprintln!("U+{:04X} {mode:?}: flagA={} flagB={} A(skip)={:?} B(no skip)={:?}", c as u32, a.any_name_has_path_sep, b.any_name_has_path_sep, ra, rb);
        }
    }
}

