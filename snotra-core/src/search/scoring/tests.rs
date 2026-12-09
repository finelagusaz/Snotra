//! `formal/` の Lean のモデルと照合するデータ（`formal/model-cases.txt`）を、Rust の実物から作る。
//!
//! Lean 側は `formal/CheckModels.lean` が同じ入力をモデルで計算して比べる。このファイルの書式も、そこが読む。
//! 対象の関数は複数のモジュールにまたがる。ここに置くのは、[`latin_mask_passes`] が private だからである。

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use super::{child_match, latin_mask_passes, parent_match_state};
use crate::indexer::{normalize_entry_key_into, normalize_file_name_key_into};
use crate::query::{char_bitmask, file_char_mask, is_path_sep, name_char_mask};
use crate::search::{SearchMode, SearchOptions, prepare_query_plan};

fn cases_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../formal/model-cases.txt")
}

/// `alphabet` の文字を並べた、長さ `max_len` 以下のすべての文字列。
fn all_strings(alphabet: &[char], max_len: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut last = all.clone();
    for _ in 0..max_len {
        last = last
            .iter()
            .flat_map(|s| alphabet.iter().map(move |c| format!("{s}{c}")))
            .collect();
        all.extend(last.iter().cloned());
    }
    all
}

/// 文字列を、コードポイントの 10 進の列にする。空は `-` と書く（行末のタブはエディタが削りうる）。
fn cps(s: &str) -> String {
    if s.is_empty() {
        return "-".to_owned();
    }
    let words: Vec<String> = s.chars().map(|c| (c as u32).to_string()).collect();
    words.join(" ")
}

fn render_cases() -> String {
    let ascii = ('\0'..='\x7f').map(String::from);
    let mut out = String::new();

    // 大文字・2 種の区切り・ASCII と非 ASCII の空白・小文字化で 2 文字になる字（İ）を混ぜる。
    // 全体は非 ASCII で末尾セグメントだけ ASCII の形も、この中に入る。
    let mut paths = all_strings(&['a', 'B', '/', '\\', ' ', '\u{3000}', 'É', 'İ'], 3);
    paths.extend(ascii.clone());
    // 語末の Σ は、文字列単位の小文字化（ς）と 1 文字ずつの小文字化（σ）で値が分かれる。
    paths.push("aΣ".to_owned());
    // モデルが変数に置いた `is_whitespace` と `to_lowercase` の値を、入力に現れる字について渡す。
    let chars: BTreeSet<char> = paths.iter().flat_map(|s| s.chars()).collect();
    for c in &chars {
        let lower: String = c.to_lowercase().collect();
        let ws = u8::from(c.is_whitespace());
        writeln!(out, "char\t{}\t{ws}\t{}", *c as u32, cps(&lower)).unwrap();
    }
    let mut buf = String::new();
    for s in &paths {
        let input = cps(s);
        normalize_entry_key_into(&mut buf, s);
        writeln!(out, "normalize_entry_key_into\t{input}\t{}", cps(&buf)).unwrap();
        normalize_file_name_key_into(&mut buf, s);
        writeln!(out, "normalize_file_name_key_into\t{input}\t{}", cps(&buf)).unwrap();
    }

    // 非 ASCII は、UTF-8 の 2・3・4 バイトの端の字と、コードポイントの下位 8 bit が `a` になる字（U+0161）を混ぜる
    // （Rust はバイトを、モデルは字を見る）。
    let mut names = all_strings(&['a', 'z', '0', '9', '_', 'é'], 2);
    names.extend(ascii);
    names.extend(
        [
            '\u{80}',
            '\u{161}',
            '\u{7ff}',
            '\u{800}',
            '\u{ffff}',
            '\u{10000}',
            '\u{10ffff}',
        ]
        .map(String::from),
    );
    writeln!(out, "file_char_mask\tnone\t{}", file_char_mask(None)).unwrap();
    for s in &names {
        let input = cps(s);
        writeln!(out, "char_bitmask\t{input}\t{}", char_bitmask(s)).unwrap();
        writeln!(out, "name_char_mask\t{input}\t{}", name_char_mask(s)).unwrap();
        writeln!(out, "file_char_mask\t{input}\t{}", file_char_mask(Some(s))).unwrap();
    }

    let seps: String = ('\0'..=char::MAX).filter(|&c| is_path_sep(c)).collect();
    writeln!(out, "is_path_sep\t{}", cps(&seps)).unwrap();

    let mut plan = prepare_query_plan("a", SearchMode::Prefix, &SearchOptions::default())
        .expect("非空クエリは QueryPlan を生成する");
    // 数字の 6〜9 は下位 32 bit の外に載る。
    let masks = [0, 1, 2, 3, 1 << 35, u64::MAX];
    for has_dot in [false, true] {
        for query_mask in masks {
            plan.has_dot = has_dot;
            plan.query_mask = query_mask;
            for name_mask in masks {
                for file_mask in masks {
                    let passes = u8::from(latin_mask_passes(&plan, name_mask, file_mask));
                    let dot = u8::from(has_dot);
                    writeln!(
                        out,
                        "latin_mask_passes\t{dot}\t{query_mask}\t{name_mask}\t{file_mask}\t{passes}"
                    )
                    .unwrap();
                }
            }
        }
    }

    // 親のキーが区切りで終わる組（ドライブ直下）と、大文字を含む 1 段と、名前と拡張子への切り方を混ぜる。
    let keys: Vec<String> = all_strings(&['a', '\\'], 3)
        .into_iter()
        .filter(|k| !k.is_empty())
        .collect();
    let segs = all_strings(&['a', 'B'], 2);
    let needles: Vec<String> = all_strings(&['a', '\\'], 3)
        .into_iter()
        .filter(|n| n.contains('\\'))
        .collect();
    for n in &needles {
        let finder = memchr::memmem::Finder::new(n);
        let (head, tail) = n.rsplit_once('\\').expect("needle は区切りを含む");
        for k in &keys {
            let state =
                parent_match_state(k.as_bytes(), finder.find(k.as_bytes()), head.as_bytes());
            for s in &segs {
                for cut in 0..=s.len() {
                    let (name, ext) = s.split_at(cut);
                    let pos = child_match(state, name.as_bytes(), ext.as_bytes(), tail.as_bytes())
                        .map_or_else(|| "none".to_owned(), |p| p.to_string());
                    writeln!(
                        out,
                        "path_boundary\t{}\t{}\t{}\t{}\t{pos}",
                        cps(k),
                        cps(name),
                        cps(ext),
                        cps(n)
                    )
                    .unwrap();
                }
            }
        }
    }
    out
}

#[test]
fn formal_model_cases_match_current_functions() {
    let path = cases_path();
    let recorded = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} を読めない: {e}", path.display()));
    let current = render_cases();
    let diff = recorded
        .lines()
        .zip(current.lines())
        .find(|(old, new)| old != new);
    assert!(
        recorded.lines().eq(current.lines()),
        "formal/model-cases.txt が今の関数の出力と違う（最初の違い: {diff:?}、記録 {} 行・今 {} 行）。\
         `cargo test -p snotra-core write_formal_model_cases -- --ignored` で書き直し、\
         `npm run formal:check` でモデルと照合する",
        recorded.lines().count(),
        current.lines().count()
    );
}

#[test]
#[ignore = "formal/model-cases.txt を書き直すときだけ走らせる"]
fn write_formal_model_cases() {
    std::fs::write(cases_path(), render_cases()).unwrap();
}
