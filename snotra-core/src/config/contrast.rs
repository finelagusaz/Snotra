//! テーマ色の見分けやすさ（WCAG 2 のコントラスト比）と、下の色から見分けられる色へ寄せる派生。
//! 寄せる対象は選択の帯（[`distinct_from`]・#1578）とフォーカス枠（[`focus_ring_from`]・#1648）で、
//! 下限と寄せる割合の上限だけが違う。
//!
//! **ここに置く理由**: 派生を使うのは検索 UI（`src-tauri` の `egui_shell::visual`）で、
//! 4 つのプリセットの値を持つのは設定画面（`snotra-settings` の `tabs::visual`）である。
//! 2 つは互いに依存しないので、両方が依存するこの crate に置き、設定画面のテストが
//! プリセットそのものに同じ関数を当てる。
//!
//! **hex を解かない。** 呼び出し側が `egui::Color32::from_hex` で解いた RGB を渡す
//! （色のパーサは 1 本・#802 / #680）。この crate は egui に依存しない。
//!
//! **確保しない・panic しない。** 検索 UI は config の read guard の中で毎フレーム呼ぶ。

#[cfg(test)]
mod tests;

/// 選択の帯と、その下の色とのコントラスト比の下限（#1578）。
///
/// 値は 4 プリセットの実測から決めた: 下限を割っていたのは Solarized（選択/地 1.15・選択/パネル 1.00）と
/// Monokai のパネル（1.19）だけで、ほかは 1.37 以上ある。下限を満たす色は [`distinct_from`] が
/// 変えないので、この値を上げると、いま見えているテーマの色まで動く。
pub const MIN_SELECTION_CONTRAST: f32 = 1.3;

/// [`distinct_from`] が `toward` へ寄せる割合の上限。
///
/// 帯の上には `toward`（選択中の文字の色）が載る。寄せきると帯と文字が同じ色になって読めなく
/// なるので、半分で止める。フォーカス枠（[`focus_ring_from`]）の上には何も載らないので、
/// この上限は当てない。
const MAX_MIX: f32 = 0.5;

/// 寄せる割合の刻みの細かさ（`1 / MIX_STEPS` ずつ試す）。
const MIX_STEPS: u8 = 32;

/// フォーカス枠と、その下の色（パネル）とのコントラスト比の下限（#1648）。WCAG 1.4.11
/// （非テキストのコントラスト）の 3:1 である。
pub const MIN_FOCUS_RING_CONTRAST: f32 = 3.0;

/// 2 色の WCAG 2 のコントラスト比（1.0〜21.0）。引数の順序によらない。
pub fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// WCAG 2 の相対輝度（sRGB の各チャネルを linear へ戻して重み付けで足す）。
fn relative_luminance([r, g, b]: [u8; 3]) -> f32 {
    fn linear(c: u8) -> f32 {
        let c = f32::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// `from` から `to` へ、sRGB の値の上で割合 `t` だけ寄せる（四捨五入）。
fn mix(from: [u8; 3], to: [u8; 3], t: f32) -> [u8; 3] {
    let ch = |i: usize| {
        let (a, b) = (f32::from(from[i]), f32::from(to[i]));
        // 0..=255 の 2 点の内分なので範囲を出ない。
        (a + (b - a) * t).round() as u8
    };
    [ch(0), ch(1), ch(2)]
}

/// `fill`（選択の帯）を、下の色 `under` から見分けられる色にして返す。
///
/// `fill` と `under` のコントラスト比が [`MIN_SELECTION_CONTRAST`] 以上なら、`fill` をそのまま返す
/// （見えているテーマの色を変えない）。届かないときは、`fill` を `toward`（帯の上に載る文字の色）へ
/// sRGB の値の上で線形に寄せ、下限に最初に届いた色を返す。寄せる割合は [`MAX_MIX`] までで、
/// それでも届かなければ、試した中でコントラスト比が最大の色を返す。
///
/// **保証の範囲**: `toward` と `under` のコントラスト比が 4.5 以上（WCAG の本文の AA）あれば、
/// `fill` が何色でも下限に届く。確かめたのは `tests` の格子の上だけで、格子の間の色は測っていない
/// （格子を細かくすると、届かない組の比の最大は 4.30・4.39・4.42 と 4.5 の手前で止まった）。
/// 文字が下の色に対して 4.5:1 に満たないテーマでは、届かないことがある。
pub fn distinct_from(fill: [u8; 3], under: [u8; 3], toward: [u8; 3]) -> [u8; 3] {
    let max_k = (MAX_MIX * f32::from(MIX_STEPS)) as u8;
    lift(fill, under, toward, MIN_SELECTION_CONTRAST, max_k)
}

/// フォーカス枠の色 `ring` を、下の色 `under`（パネル）から見分けられる色にして返す（#1648）。
///
/// 比が [`MIN_FOCUS_RING_CONTRAST`] 以上なら `ring` をそのまま返す。届かないときは、`ring` を
/// `toward`（文字の色）へ [`distinct_from`] と同じ刻みで寄せ、下限に最初に届いた色を返す。
/// 寄せる割合の上限は 1（`toward` そのものまで）で、それでも届かなければ、試した中で比が最大の
/// 色を返す。
///
/// **保証の範囲**: `toward` と `under` の比が下限以上なら、`ring` が何色でも届く（寄せきった
/// 端点が `toward` そのものなので）。
pub fn focus_ring_from(ring: [u8; 3], under: [u8; 3], toward: [u8; 3]) -> [u8; 3] {
    lift(ring, under, toward, MIN_FOCUS_RING_CONTRAST, MIX_STEPS)
}

/// `fill` が `under` に対して比 `floor` に届かなければ、`toward` へ `1 / MIX_STEPS` ずつ `max_k`
/// 刻みまで寄せ、最初に届いた色を返す。届かなければ、試した中で比が最大の色を返す。
fn lift(fill: [u8; 3], under: [u8; 3], toward: [u8; 3], floor: f32, max_k: u8) -> [u8; 3] {
    let mut best = fill;
    let mut best_ratio = contrast_ratio(fill, under);
    if best_ratio >= floor {
        return fill;
    }
    for k in 1..=max_k {
        let candidate = mix(fill, toward, f32::from(k) / f32::from(MIX_STEPS));
        let ratio = contrast_ratio(candidate, under);
        if ratio >= floor {
            return candidate;
        }
        if ratio > best_ratio {
            best = candidate;
            best_ratio = ratio;
        }
    }
    best
}
