//! `query::to_kana` と wana_kana 5.0.0 の `to_hiragana` の差分照合（#1637）。
//!
//! `to_kana` は、直前の字と合成できない半角の濁点・半濁点（U+FF9E・U+FF9F）で `to_hiragana` が
//! 戻らない欠陥を回避している。この照合は次を確かめる。
//!
//! - `to_kana` は全入力で戻る（パニックしない）。
//! - `to_hiragana` が戻る入力では、`to_kana` の出力が 1 字も変わらない。kana の列は `index.bin` に
//!   保存されるので、ここがずれると保存済みの列の意味が変わる。
//! - `to_kana` が写している、印と合成できる字の集合が、wana_kana の変換の木とずれない
//!   （ずれると、差かパニックが出る）。
//!
//! オラクルの「戻らない」は debug の overflow のパニックで観測する。release ではオラクルが無限ループ
//! するので、テストは debug でだけ回す。パニックのフックを差し替えるので、ほかのテストと
//! プロセスを分けるためにこのファイルに置く。

use std::panic::{self, AssertUnwindSafe};
use std::sync::Mutex;

use snotra_core::query::to_kana;
use wana_kana::ConvertJapanese;

/// パニックのフックを差し替える区間を、このファイルのテストどうしで重ねない。
static HOOK: Mutex<()> = Mutex::new(());

/// パニックの出力を黙らせて `f` を回し、フックを戻す。
fn with_silent_panics<T>(f: impl FnOnce() -> T) -> T {
    let _guard = HOOK.lock().unwrap_or_else(|e| e.into_inner());
    let prev = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let out = f();
    panic::set_hook(prev);
    out
}

fn oracle(s: &str) -> Option<String> {
    panic::catch_unwind(AssertUnwindSafe(|| s.to_hiragana())).ok()
}

/// 字母: 半角カナの全字と、wana_kana の分岐を変える字類の代表。
fn alphabet() -> Vec<char> {
    let mut chars: Vec<char> = (0xFF61u32..=0xFF9F).filter_map(char::from_u32).collect();
    chars.extend("akntsuyo.!-' ーカガあ漢゛\\/1\u{E000}\u{E001}Āā“".chars());
    chars
}

/// `alphabet` から `len` 字の列をすべて回す。
fn for_each_string(alphabet: &[char], len: usize, mut f: impl FnMut(&str)) {
    let mut idx = vec![0usize; len];
    let mut buf = String::new();
    loop {
        buf.clear();
        buf.extend(idx.iter().map(|&k| alphabet[k]));
        f(&buf);
        let mut p = len;
        loop {
            if p == 0 {
                return;
            }
            p -= 1;
            idx[p] += 1;
            if idx[p] < alphabet.len() {
                break;
            }
            idx[p] = 0;
        }
    }
}

#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "オラクルの「戻らない」は debug の overflow でしか観測できない"
)]
fn to_kana_matches_wana_kana_wherever_it_returns() {
    let full = alphabet();
    let sub: Vec<char> = "ｶﾊｳﾜﾞﾟｱｰan. ーカ漢\u{E000}".chars().collect();
    let mut failures = Vec::new();
    let mut checked = 0usize;
    let mut oracle_hangs = 0usize;
    with_silent_panics(|| {
        let mut check = |s: &str| {
            checked += 1;
            let expected = oracle(s);
            if expected.is_none() {
                oracle_hangs += 1;
            }
            let actual = panic::catch_unwind(AssertUnwindSafe(|| to_kana(s))).ok();
            match (expected, actual) {
                (_, None) => failures.push(format!("{s:?}: to_kana がパニックした")),
                (Some(e), Some(a)) if e != a => {
                    failures.push(format!("{s:?}: to_hiragana {e:?} / to_kana {a:?}"))
                }
                _ => {}
            }
        };
        for len in 1..=2 {
            for_each_string(&full, len, &mut check);
        }
        for_each_string(&sub, 3, &mut check);
    });
    assert!(
        oracle_hangs > 0,
        "オラクルが全入力で戻った。wana_kana が上流の修正を含むなら、\
         raw_wana_kana_still_fails_on_a_lone_halfwidth_dakuten の doc に従って回避を外す"
    );
    assert!(
        failures.is_empty(),
        "{} / {checked} 件が食い違った（先頭 20 件）:\n{}",
        failures.len(),
        failures
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// 回避の撤去条件の検知器。wana_kana を上流の修正（PSeitz/wana_kana_rust#26）を含む版へ上げると、
/// 生の `to_hiragana` が単独の `ﾞ` で戻るようになり、このテストが赤くなる。そのとき `to_kana` の
/// 回避ごと外す。
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "release では to_hiragana が戻らず、パニックしない"
)]
fn raw_wana_kana_still_fails_on_a_lone_halfwidth_dakuten() {
    let result = with_silent_panics(|| oracle("\u{FF9E}"));
    assert_eq!(
        result, None,
        "wana_kana の to_hiragana が単独の半角濁点で戻った。to_kana の回避を外す"
    );
}
