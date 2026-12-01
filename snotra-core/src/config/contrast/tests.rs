//! コントラスト比と、選択の帯を下の色から見分けられる色へ寄せる派生。

use super::*;

const BLACK: [u8; 3] = [0, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];

/// WCAG 2 の定義どおりの端点: 黒と白で 21、同色で 1。引数の順序によらない。
#[test]
fn contrast_ratio_matches_wcag_endpoints_and_is_symmetric() {
    assert!((contrast_ratio(BLACK, WHITE) - 21.0).abs() < 0.01);
    assert!((contrast_ratio(WHITE, BLACK) - 21.0).abs() < 0.01);
    assert!((contrast_ratio([0x07, 0x36, 0x42], [0x07, 0x36, 0x42]) - 1.0).abs() < 1e-6);
    // 中間の値も 1 つ固定する（WCAG の参照値: #777777 と白で 4.48）。
    assert!((contrast_ratio([0x77, 0x77, 0x77], WHITE) - 4.48).abs() < 0.01);
}

/// 下限を満たす色は 1 ビットも変えない（見えているテーマの色を動かさない）。
#[test]
fn distinct_from_keeps_colors_that_already_meet_the_floor() {
    // Obsidian の選択行色と入力欄色（比 1.45）。
    let fill = [0x50, 0x50, 0x50];
    let under = [0x38, 0x38, 0x38];
    assert!(contrast_ratio(fill, under) >= MIN_SELECTION_CONTRAST);
    assert_eq!(distinct_from(fill, under, [0xE0, 0xE0, 0xE0]), fill);
}

/// 帯と下の色が同じ色（Solarized の選択行色と入力欄色）でも、文字の側へ寄せて下限に届く。
/// 寄せる量は最小限にとどめ、文字が帯の上で読める余地を残す。
#[test]
fn distinct_from_lifts_a_fill_equal_to_its_surface_toward_the_text() {
    let surface = [0x07, 0x36, 0x42];
    let text = [0x83, 0x94, 0x96];
    let out = distinct_from(surface, surface, text);
    let ratio = contrast_ratio(out, surface);
    assert!(ratio >= MIN_SELECTION_CONTRAST, "比 {ratio}");
    // 必要以上に寄せていない: 返した色は、下限に届く最初の刻みである（1 刻み手前では届かない）。
    let k = (1..=MIX_STEPS)
        .find(|&k| mix(surface, text, f32::from(k) / f32::from(MIX_STEPS)) == out)
        .expect("返した色が寄せる刻みのどれでもない");
    let before = mix(surface, text, f32::from(k - 1) / f32::from(MIX_STEPS));
    assert!(
        contrast_ratio(before, surface) < MIN_SELECTION_CONTRAST,
        "寄せすぎ: {k} 刻みより手前で届いている"
    );
    // 文字の側へ動いている（各チャネルが surface と text の間にある）。
    for i in 0..3 {
        let (lo, hi) = (surface[i].min(text[i]), surface[i].max(text[i]));
        assert!((lo..=hi).contains(&out[i]), "チャネル {i} が {out:?}");
    }
    // 帯の上の文字は読める（寄せる量の上限が効いている）。
    assert!(contrast_ratio(text, out) >= 3.0);
}

/// 3 色が同じという退化した入力でも、panic せずに値を返す（毎フレーム呼ばれるので落ちてはならない）。
#[test]
fn distinct_from_returns_a_value_for_degenerate_input() {
    let c = [0x40, 0x40, 0x40];
    assert_eq!(distinct_from(c, c, c), c);
}

/// 届かないときは、寄せる量の上限で止まる（帯を文字と同じ色にしない）。
#[test]
fn distinct_from_stops_at_the_mix_cap_when_the_floor_is_unreachable() {
    let under = [0x40, 0x40, 0x40];
    let text = [0x48, 0x48, 0x48];
    let out = distinct_from(under, under, text);
    assert_ne!(out, text, "上限を越えて文字の色まで寄せている");
    assert!(
        contrast_ratio(out, under) > 1.0,
        "試した中で最大の比を返していない"
    );
}

/// 保証の範囲（`distinct_from` の doc）: 文字が下の色に対して 4.5:1 以上あれば、帯がどんな色でも
/// 下限に届く。3 色すべてを回すのは粗い格子だけで、帯と下の色が同じ形は細かい格子で別に当てる
/// （細かい格子で 3 色すべてを回すと debug ビルドで遅い）。
///
/// 前提の値を 4.0 にすると、この格子で落ちる（帯 `[170, 0, 170]`・下の色 `[0, 85, 255]`・
/// 文字 `[0, 255, 85]`。比 4.12）。
#[test]
fn distinct_from_reaches_the_floor_whenever_text_contrasts_at_4_5_to_1() {
    let coarse: Vec<[u8; 3]> = grid(85);
    let fine: Vec<[u8; 3]> = grid(51);
    let mut checked = 0usize;
    let mut check = |fill: [u8; 3], under: [u8; 3], toward: [u8; 3]| {
        if contrast_ratio(toward, under) < 4.5 {
            return;
        }
        let out = distinct_from(fill, under, toward);
        assert!(
            contrast_ratio(out, under) >= MIN_SELECTION_CONTRAST,
            "fill {fill:?} under {under:?} toward {toward:?} → {out:?}"
        );
        checked += 1;
    };
    for &fill in &coarse {
        for &under in &coarse {
            for &toward in &coarse {
                check(fill, under, toward);
            }
        }
    }
    for &under in &fine {
        for &toward in &fine {
            check(under, under, toward);
        }
    }
    // 前提（比 4.5 以上）で全点が弾かれて空虚に通っていないこと。
    assert!(checked > 10_000, "検査した組が {checked} 件しかない");
}

fn grid(step: usize) -> Vec<[u8; 3]> {
    let vals: Vec<u8> = (0..=255usize).step_by(step).map(|v| v as u8).collect();
    let mut out = Vec::new();
    for &r in &vals {
        for &g in &vals {
            for &b in &vals {
                out.push([r, g, b]);
            }
        }
    }
    out
}
