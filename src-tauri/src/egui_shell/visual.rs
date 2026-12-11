//! テーマ（config `[visual]` のうち**色・font・padding** + `appearance.show_icons`）の
//! 1 フレーム分の読み取り値と、その純粋な導出（#673）。
//!
//! **`[visual]` 全体ではない。`window_gap` は含まない**——results ウィンドウの配置
//! （`window_coordinator::position_results_below_main`）は main の `update()` と `Moved` リスナーの
//! 両方から呼ばれ、**フレームに閉じない**読みだからである。ゆえに `window_gap` だけは
//! 1 フレーム内で別 lock から読まれうる（`window_gap` と `font_size` を同時に変更した
//! 1 フレームだけ新 gap × 旧行高になりうるが、次フレームで自然に直る cosmetic）。
//!
//! **なぜ束ねるか**: 1 フレームの中でテーマ色（文字色・font_size）と `read_metrics`
//! （font_size・padding）を別々の lock で読むと、その間に `config_watcher` の
//! `apply_config_change` が挟まり、**新しい font_size を旧い行高で描く 1 フレーム**が生じる。
//! 次フレームで自然に直る cosmetic なウィンドウだが、同じ値を 2 度読む構造そのものがウィンドウの原因である。
//!
//! **保持しないこと**: `VisualSnapshot` の寿命は 1 フレームである。`self.` へ持つと config 変更が
//! 反映されなくなる（毎フレーム live-read 方針・#576 / #646）。
//!
//! **色のパーサは 1 本である**（#802）: `egui::Color32::from_hex`（`#RGB` / `#RGBA` /
//! `#RRGGBB` / `#RRGGBBAA` を受理）。tao のネイティブ背景ブラシへの変換は
//! `window_coordinator::native_brush_color` が持つ——**ウィンドウの関心であってテーマ導出の関心ではない**
//! ため、消費者がフレームの外にあるものはここに置かない。
//! パーサを 2 本にすると、受理する形の差（`#FFF` など）で描画色と下地が食い違う（#680）。
//!
//! # 色の役割と、場所 × 要素の対応（#1578）
//!
//! **検索 UI の色の対応の正本はこの節である**（`SPEC.md` §11 は役割と下限だけを持ち、ここを指す）。
//! config の 5 色は、使う場所の名前ではなく役割として読む:
//!
//! | 役割 | キー | 受け持つもの |
//! |---|---|---|
//! | 地（canvas） | `background_color` | 両ウィンドウの背景 |
//! | パネル（surface） | `input_background_color` | 地の上に載るパネル: 入力欄・status 行・スクロールバーのトラック |
//! | 文字（ink） | `text_color` | 主な文字・押せるもの・キャレット・IME の下線・選択中の文字・スクロールバーをつかんでいる間のつまみ |
//! | 控えめな文字（muted ink） | `hint_text_color` | 補助の文字・フォーカス枠・押せない状態・スクロールバーのつまみ |
//! | 選択（selection） | `selected_row_color` | 選ばれているもの: results の選択行・入力欄の文字選択・その弱い形のホバー |
//!
//! | 場所 | 要素 | 色 |
//! |---|---|---|
//! | 両ウィンドウ | 背景 | 地 |
//! | main・入力欄 | 塗り | パネル |
//! | | 入力文字・キャレット・IME の下線・選択中の文字 | 文字（下線の未確定部分は [`IME_INACTIVE_ALPHA`]） |
//! | | hint | 控えめな文字 |
//! | | フォーカス枠 | パネルの上の控えめな文字（[`VisualSnapshot::focus_ring`]） |
//! | | 文字選択の帯 | パネルの上の選択（[`VisualSnapshot::selection_on_surface`]） |
//! | main・status 行 | 塗り / 文字 | パネル / 控えめな文字 |
//! | main・トースト | 本文・押せるボタン / 押せないボタン | 文字 / 控えめな文字 |
//! | results | 選択行 / ホバー | 地の上の選択 / その [`HOVER_ALPHA`] |
//! | | 表示名 / パス | 文字 / 控えめな文字 |
//! | | アイコンの代わりの図形 | フォルダは文字、ファイルは控えめな文字（どちらも [`GLYPH_ALPHA`]） |
//! | | スクロールバー | [`ScrollbarColors`] |
//!
//! **選択は「どこに置くか」で色が変わる。** 選択の色が下の色と同じになりうる（Solarized は
//! 選択行色と入力欄色がどちらも `#073642`）ので、置く場所ごとに
//! `snotra_core::config::contrast::distinct_from` へ通し、コントラスト比が下限に届かないときだけ
//! 文字の側へ寄せる。届いている色は変えない。config もプリセットの値も書き換えない——設定画面の
//! 色見本は、利用者が入れた値のままである。
//!
//! **フォーカス枠も同じ形で寄せる**（#1648）。控えめな文字をパネルの上で
//! `snotra_core::config::contrast::focus_ring_from` へ通す。下限は WCAG 1.4.11 の 3:1 で、選択と
//! 違って文字の色そのものまで寄せてよい（枠線の上には文字が載らない）。判定の相手はパネルだけで、
//! 枠が接する地との比は見ない。hint の文字色は寄せない。
//!
//! **選択色か下の色が半透明（`#RRGGBBAA`）なら寄せない。** `Color32::from_hex` は RGB を alpha で
//! premultiply する。半透明の選択色を寄せると premultiply の前提（RGB が alpha 以下）を崩しうる。
//! 半透明の下の色は、premultiply で暗くなった RGB と、実際に合成されて見える色とが違うので、
//! 比を測っても意味が無い。どちらも利用者が明示した値として、選択色をそのまま使う。フォーカス枠は、
//! 控えめな文字・パネル・文字のどれかが半透明なら寄せない（理由は `focus_ring_on`）。

use std::sync::LazyLock;

use snotra_core::config::VisualConfig;
use snotra_core::config::contrast::{distinct_from, focus_ring_from};

use crate::egui_shell::layout::{self, Metrics};

/// フォールバックの正本（`config.rs` の `default_*`）を **1 度だけ**構築して使い回す。
///
/// `VisualConfig::default()` は色 5 本 + font_family の `String` を毎回ヒープ確保する。
/// `visual_snapshot` は config の read guard 内（`super::read_visual`）で呼ばれるため、呼び出しごとに作ると
/// **lock を握ったまま毎フレーム 6 本確保する**——「guard 内は parse と算術と `&str` 比較
/// まで」という制約（#673）に反する。
static DEFAULT_VISUAL: LazyLock<VisualConfig> = LazyLock::new(VisualConfig::default);

/// AppState 不在時に渡す既定 config（確保ゼロ）。
pub(crate) fn default_visual() -> &'static VisualConfig {
    &DEFAULT_VISUAL
}

/// results の非選択行のホバーが到達する最大色の不透明度（選択色の `gamma_multiply` に掛ける・#724）。
pub(crate) const HOVER_ALPHA: f32 = 0.5;

/// results のアイコンの代わりの図形の不透明度（文字色・控えめな文字色の `linear_multiply` に掛ける）。
pub(crate) const GLYPH_ALPHA: f32 = 0.5;

/// IME 変換中の下線のうち、変換対象でない部分の不透明度（文字色の `linear_multiply` に掛ける）。
/// egui 既定と同じ式であり、下線の 2 本の差が「変換対象の節か」を表す（#1577）。
pub(crate) const IME_INACTIVE_ALPHA: f32 = 0.5;

/// results のスクロールバーの色（#1578）。egui は既定ではつまみとトラックを暗いテーマの灰色で描く。
#[derive(Clone, Copy)]
pub(crate) struct ScrollbarColors {
    /// つまみ（休止中・ホバー中）。控えめな文字色。
    pub handle: egui::Color32,
    /// つまみ（つかんでいる間）。文字色。
    pub handle_active: egui::Color32,
    /// トラック。パネルの色。
    pub track: egui::Color32,
}

/// 1 結果行の描画テーマ。main のバー行・toast 行も同じ型を使う（#673）。
pub(crate) struct RowTheme {
    pub name_color: egui::Color32,
    pub path_color: egui::Color32,
    /// 選択行の帯。地（背景色）の上に置く選択色で、地から見分けられるよう寄せてある
    /// （このファイルの `//!`「色の役割と、場所 × 要素の対応」）。
    pub selection: egui::Color32,
    /// 非選択行のホバーが到達する最大色。`selection` から [`HOVER_ALPHA`] の透明色を導き、
    /// 別の config キーを持たない（#724）。
    pub hover: egui::Color32,
    /// アイコンの代わりの図形（フォルダ）。
    pub glyph_folder: egui::Color32,
    /// アイコンの代わりの図形（ファイル）。
    pub glyph_file: egui::Color32,
    pub name_size: f32,
    pub path_size: f32,
    /// status 行・updater トーストの本文サイズ（#672）。**両者は同じ「バー直下の 1 行」で
    /// あり、揃っていないと別種の UI に見える**（#700）——1 つの値を両方が読むことで揃え続ける。
    pub status_size: f32,
    /// トーストのボタンサイズ。本文より一回り小さい（#700 の意図を比率で保つ）。
    pub button_size: f32,
}

/// 1 フレーム分のテーマ値。main と results の要求の**和集合**である（ウィンドウごとの projection に
/// 分けない——分けると導出式が再び 2 箇所になる・#673）。
pub(crate) struct VisualSnapshot {
    /// **両ウィンドウ**の背景（softbuffer の clear color）と、その下地であるネイティブブラシ。
    /// **main 専用ではない**——results も `set_clear_color` に使い、`DriveResultsInputs` を経て
    /// results ウィンドウのブラシにもなる。`panel_fill` を指す値ではない（この crate は `panel_fill` を書かない・#802）。
    pub background: egui::Color32,
    /// TextEdit / overlay 背景（main のみ使用）。
    pub input_bg: egui::Color32,
    /// 入力欄の文字選択の帯（main の `visuals.selection.bg_fill`）。パネル（入力欄背景色）の上に置く
    /// 選択色で、パネルから見分けられるよう寄せてある。results の選択行は `row.selection` を使う。
    pub selection_on_surface: egui::Color32,
    /// ヒント文字色（main の overlay）。行の path 色は `row.path_color` を使う。
    pub hint: egui::Color32,
    /// 入力欄のフォーカス枠。パネル（入力欄背景色）の上に置く控えめな文字で、パネルから
    /// 見分けられるよう寄せてある（このファイルの `//!`）。hint の文字色は `hint` のまま。
    pub focus_ring: egui::Color32,
    /// 行テーマ（main のバー・toast、results の各行）。
    pub row: RowTheme,
    /// results のスクロールバー。
    pub scrollbar: ScrollbarColors,
    /// 行高・バー高・toast 高・バー内余白。
    pub metrics: Metrics,
    /// アイコン枠を描くか（results のみ使用）。
    pub show_icons: bool,
    /// 引数の `applied_font_family` と異なるときだけ `Some`。呼び出し側は Some のときだけ
    /// `font_stack::configure_japanese_font` を呼び、自身の `applied_font_family` を更新する。
    pub font_family_changed: Option<String>,
}

/// `VisualConfig` から 1 フレーム分の値を導く**純関数**（lock を持たない・テスト対象）。
///
/// フォールバックは `VisualConfig::default()` が正本である（リテラルを再手打ちしない・
/// `read_metrics` と同方針）。hex の parse に失敗した色だけが既定色へ落ちる。
pub(crate) fn visual_snapshot(
    v: &VisualConfig,
    show_icons: bool,
    applied_font_family: &str,
) -> VisualSnapshot {
    let d = &*DEFAULT_VISUAL;
    let text = hex_or(&v.text_color, &d.text_color);
    let hint = hex_or(&v.hint_text_color, &d.hint_text_color);
    let selection = hex_or(&v.selected_row_color, &d.selected_row_color);
    let background = hex_or(&v.background_color, &d.background_color);
    let input_bg = hex_or(&v.input_background_color, &d.input_background_color);
    let row_selection = selection_on(selection, background, text);
    VisualSnapshot {
        background,
        input_bg,
        selection_on_surface: selection_on(selection, input_bg, text),
        hint,
        focus_ring: focus_ring_on(hint, input_bg, text),
        scrollbar: ScrollbarColors {
            handle: hint,
            handle_active: text,
            track: input_bg,
        },
        row: RowTheme {
            name_color: text,
            path_color: hint,
            selection: row_selection,
            hover: row_selection.gamma_multiply(HOVER_ALPHA),
            glyph_folder: text.linear_multiply(GLYPH_ALPHA),
            glyph_file: hint.linear_multiply(GLYPH_ALPHA),
            name_size: v.font_size as f32,
            // 正本は layout（行高が同じ係数で積算するため。二重定義は行高と描画の不一致）。
            path_size: layout::path_size(v.font_size) as f32,
            status_size: layout::status_size(v.font_size) as f32,
            button_size: (layout::status_size(v.font_size) as f32 * 0.92).max(10.0),
        },
        // 導出式を書き写さない——行高の正本は Metrics::from_config である。
        metrics: Metrics::from_config(v.font_size, v.row_padding, v.bar_padding),
        show_icons,
        font_family_changed: (v.font_family != applied_font_family).then(|| v.font_family.clone()),
    }
}

/// `under` の上に置く選択色。下の色から見分けられないときだけ文字色 `text` の側へ寄せる
/// （判定と寄せ方の正本は `snotra_core::config::contrast::distinct_from`）。選択色か下の色が
/// 半透明なら寄せない（このファイルの `//!`）。文字の alpha は見ない——寄せる向きにしか使わない。
fn selection_on(
    selection: egui::Color32,
    under: egui::Color32,
    text: egui::Color32,
) -> egui::Color32 {
    if !selection.is_opaque() || !under.is_opaque() {
        return selection;
    }
    let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
    let [r, g, b] = distinct_from(rgb(selection), rgb(under), rgb(text));
    egui::Color32::from_rgb(r, g, b)
}

/// パネル `under` の上に置くフォーカス枠。控えめな文字 `ring` がパネルから見分けられないときだけ
/// 文字色 `text` の側へ寄せる（判定と寄せ方の正本は
/// `snotra_core::config::contrast::focus_ring_from`）。3 色のどれかが半透明なら寄せない。
/// [`selection_on`] と違って文字の alpha も見る——寄せきった端点が文字の色そのものになるので、
/// premultiply で暗くなった文字の RGB を枠に描いてしまう。
fn focus_ring_on(ring: egui::Color32, under: egui::Color32, text: egui::Color32) -> egui::Color32 {
    if !ring.is_opaque() || !under.is_opaque() || !text.is_opaque() {
        return ring;
    }
    let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
    let [r, g, b] = focus_ring_from(rgb(ring), rgb(under), rgb(text));
    egui::Color32::from_rgb(r, g, b)
}

/// IME 変換中の下線のうち、変換対象でない部分の色（[`IME_INACTIVE_ALPHA`]）。
pub(crate) fn ime_inactive_underline(text: egui::Color32) -> egui::Color32 {
    text.linear_multiply(IME_INACTIVE_ALPHA)
}

/// 背景色 hex を `Color32` へ。**フォールバックの正本は `VisualConfig::default()`** であり、
/// `#282828` のリテラルをここへ再手打ちしない（`hex_or` の doc と同方針）。
pub(crate) fn background_color(hex: &str) -> egui::Color32 {
    hex_or(hex, &DEFAULT_VISUAL.background_color)
}

/// `#RRGGBB` 等を `Color32` へ。parse 失敗時は既定値（の parse 結果）へ落ちる。
/// 既定値まで parse に失敗することは無い（`config.rs` の `default_*` は妥当な 6 桁 hex）が、
/// release は `panic="abort"` ゆえ unwrap しない——最後は黒へ落とす。
fn hex_or(s: &str, default_hex: &str) -> egui::Color32 {
    egui::Color32::from_hex(s)
        .or_else(|_| egui::Color32::from_hex(default_hex))
        .unwrap_or(egui::Color32::BLACK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> VisualConfig {
        VisualConfig::default()
    }

    /// **この型が束ねる理由の不変条件**（#673）: 1 つの snapshot の中で、
    /// 行高（metrics）と文字サイズ（row）が**同じ font_size** から導かれる。別々に lock を
    /// 取ると、間に config 適用が挟まって新 font を旧行高で描く 1 フレームが生じうる。
    #[test]
    fn metrics_and_row_sizes_derive_from_the_same_font_size() {
        let mut v = cfg();
        v.font_size = 24;
        let s = visual_snapshot(&v, true, &v.font_family);
        assert_eq!(s.row.name_size, 24.0);
        assert_eq!(s.row.path_size, layout::path_size(24) as f32);
        assert_eq!(s.row.status_size, layout::status_size(24) as f32);
        let m = Metrics::from_config(24, v.row_padding, v.bar_padding);
        assert_eq!(s.metrics.row_height, m.row_height);
        assert_eq!(s.metrics.bar_height, m.bar_height);
    }

    /// 妥当な hex は期待どおりの色になり、parse 失敗は既定色へ落ちる（既定リテラルの
    /// 再手打ちを持たない・#673）。
    #[test]
    fn hex_parses_valid_and_falls_back_to_config_default() {
        let mut v = cfg();
        v.text_color = "#E0E0E0".into();
        let ok = visual_snapshot(&v, true, "");
        assert_eq!(ok.row.name_color, egui::Color32::from_rgb(0xE0, 0xE0, 0xE0));

        v.text_color = "not-a-color".into();
        let bad = visual_snapshot(&v, true, "");
        let d = VisualConfig::default();
        assert_eq!(
            bad.row.name_color,
            egui::Color32::from_hex(&d.text_color).unwrap()
        );
    }

    /// #724: ホバー色は別の config キーを持たず、同じフレームの（地の上の）選択色から
    /// [`HOVER_ALPHA`] の透明色を導く。非既定色を使い、既定値の手打ちや egui の既定色へ偶然一致しても
    /// 通らないようにする。選択色は地から十分離れているので寄せられず、config の値のまま残る。
    #[test]
    fn hover_color_derives_from_selected_row_color_at_half_opacity() {
        let mut v = cfg();
        v.selected_row_color = "#804020".into();

        let snapshot = visual_snapshot(&v, true, &v.font_family);
        let selected = egui::Color32::from_rgb(0x80, 0x40, 0x20);

        assert_eq!(snapshot.row.selection, selected);
        assert_eq!(snapshot.row.hover, selected.gamma_multiply(HOVER_ALPHA));
    }

    fn rgb(c: egui::Color32) -> [u8; 3] {
        [c.r(), c.g(), c.b()]
    }

    /// #1578: 選択色が下の色と同じ（Solarized の選択行色 = 入力欄色）でも、置く場所ごとに見分けられる
    /// 色へ寄せる。入力欄の文字選択はパネルの上、results の選択行は地の上で測る。ホバーは寄せた後の
    /// 選択色から導く。
    #[test]
    fn selection_is_lifted_off_the_surface_it_sits_on() {
        use snotra_core::config::contrast::{MIN_SELECTION_CONTRAST, contrast_ratio};
        let mut v = cfg();
        v.background_color = "#002b36".into();
        v.input_background_color = "#073642".into();
        v.selected_row_color = "#073642".into();
        v.text_color = "#839496".into();

        let s = visual_snapshot(&v, true, &v.font_family);
        assert!(
            contrast_ratio(rgb(s.selection_on_surface), rgb(s.input_bg)) >= MIN_SELECTION_CONTRAST
        );
        assert!(contrast_ratio(rgb(s.row.selection), rgb(s.background)) >= MIN_SELECTION_CONTRAST);
        assert_eq!(s.row.hover, s.row.selection.gamma_multiply(HOVER_ALPHA));
        // 置く場所ごとに、その場所の色で寄せている（片側だけ別の場所で測る取り違えを、比だけでは
        // 見逃す——寄せすぎた色でも下限は満たすため）。
        let (sel, text) = ([0x07, 0x36, 0x42], [0x83, 0x94, 0x96]);
        assert_eq!(
            rgb(s.selection_on_surface),
            distinct_from(sel, rgb(s.input_bg), text)
        );
        assert_eq!(
            rgb(s.row.selection),
            distinct_from(sel, rgb(s.background), text)
        );
    }

    /// #1578: 下の色から見分けられる選択色は動かさない（既定の Obsidian では、地の上でもパネルの上でも
    /// config の値のまま）。
    #[test]
    fn selection_that_already_stands_out_is_left_as_configured() {
        let v = cfg();
        let s = visual_snapshot(&v, true, &v.font_family);
        let configured = egui::Color32::from_hex(&v.selected_row_color).unwrap();
        assert_eq!(s.selection_on_surface, configured);
        assert_eq!(s.row.selection, configured);
    }

    /// #1648: フォーカス枠は、控えめな文字をパネルの上で `focus_ring_from` へ通した色である。
    /// hint の文字色は config の値のまま残る（枠のために寄せた色を `hint` に詰める取り違えを捕まえる）。
    #[test]
    fn focus_ring_is_lifted_off_the_panel_and_hint_is_left_as_configured() {
        use snotra_core::config::contrast::{MIN_FOCUS_RING_CONTRAST, contrast_ratio};
        let mut v = cfg();
        v.input_background_color = "#073642".into();
        v.hint_text_color = "#586e75".into();
        v.text_color = "#839496".into();

        let s = visual_snapshot(&v, true, &v.font_family);
        let (hint, panel, text) = ([0x58, 0x6E, 0x75], [0x07, 0x36, 0x42], [0x83, 0x94, 0x96]);
        assert_eq!(rgb(s.focus_ring), focus_ring_from(hint, panel, text));
        assert!(contrast_ratio(rgb(s.focus_ring), panel) >= MIN_FOCUS_RING_CONTRAST);
        assert_ne!(
            rgb(s.focus_ring),
            hint,
            "検査の前提: このテーマでは枠を寄せる"
        );
        assert_eq!(rgb(s.hint), hint, "hint の文字色まで寄せている");
        assert_eq!(rgb(s.row.path_color), hint);
        assert_eq!(rgb(s.scrollbar.handle), hint);
    }

    /// #1648: パネルから 3:1 で見分けられる控えめな文字は動かさない（Paper）。
    #[test]
    fn focus_ring_that_already_stands_out_is_left_as_configured() {
        let mut v = cfg();
        v.input_background_color = "#f2f2f2".into();
        v.hint_text_color = "#666666".into();
        v.text_color = "#111111".into();
        let s = visual_snapshot(&v, true, &v.font_family);
        assert_eq!(s.focus_ring, s.hint);
    }

    /// #1648: 控えめな文字・パネル・文字のどれかが半透明なら、枠は控えめな文字のまま（`focus_ring_on`）。
    ///
    /// fixture は Solarized の 3 色（不透明なら寄せる組）で、1 色ずつ alpha `F0` にする。どの場合も、
    /// ガードが無ければ寄せる（控えめな文字・パネルが `F0` でも、premultiply 後の比は 3 に届かない）。
    #[test]
    fn focus_ring_with_a_translucent_color_is_passed_through() {
        // 1 件目で止めず、素通しにならなかった組をすべて並べる（どの色のガードが外れたかを示す）。
        let lifted: Vec<_> = [
            ("#586e75F0", "#073642", "#839496"),
            ("#586e75", "#073642F0", "#839496"),
            ("#586e75", "#073642", "#839496F0"),
        ]
        .into_iter()
        .filter(|&(hint, panel, text)| {
            let mut v = cfg();
            v.hint_text_color = hint.into();
            v.input_background_color = panel.into();
            v.text_color = text.into();
            let s = visual_snapshot(&v, true, &v.font_family);
            s.focus_ring != egui::Color32::from_hex(hint).unwrap()
        })
        .collect();
        assert!(lifted.is_empty(), "半透明なのに寄せた組: {lifted:?}");
    }

    /// #1578: 半透明の選択色は寄せない（premultiply 済みの RGB を動かすと前提が崩れうる・`//!`）。
    /// 下の色は不透明なので、下の色の判定ではなく選択色の判定で素通しになる。
    #[test]
    fn translucent_selection_is_passed_through() {
        let mut v = cfg();
        v.background_color = "#073642".into();
        v.input_background_color = "#073642".into();
        v.selected_row_color = "#07364280".into();
        let s = visual_snapshot(&v, true, &v.font_family);
        let configured = egui::Color32::from_hex("#07364280").unwrap();
        assert_eq!(s.selection_on_surface, configured);
        assert_eq!(s.row.selection, configured);
    }

    /// #1578: 下の色が半透明なら寄せない（premultiply で暗くなった RGB は、見える色ではない・`//!`）。
    /// 選択色は不透明で、下の色と同じ RGB にしてある。
    ///
    /// **alpha は `F0` でなければならない。** premultiply は RGB を alpha 倍に暗くするので、alpha が
    /// 小さいと、ガードが無くても暗くなった下の色との比が下限に届き、もともと寄せない——その
    /// fixture では、ガードを消しても通る（`80` で比 1.36。alpha 151 以下で 1.3 を超える）。`F0` では
    /// 比が約 1.04 で、ガードを消すと寄せるので落ちる。
    #[test]
    fn selection_on_a_translucent_surface_is_passed_through() {
        let mut v = cfg();
        v.background_color = "#073642F0".into();
        v.input_background_color = "#073642F0".into();
        v.selected_row_color = "#073642".into();
        let s = visual_snapshot(&v, true, &v.font_family);
        let configured = egui::Color32::from_rgb(0x07, 0x36, 0x42);
        assert_eq!(s.selection_on_surface, configured);
        assert_eq!(s.row.selection, configured);
    }

    /// #1578: スクロールバーとアイコンの代わりの図形は、役割の色から導く（egui 既定へ委ねない）。
    #[test]
    fn scrollbar_and_glyphs_derive_from_role_colors() {
        let mut v = cfg();
        v.text_color = "#30A060".into();
        v.hint_text_color = "#1020F0".into();
        v.input_background_color = "#803020".into();
        let s = visual_snapshot(&v, true, &v.font_family);
        let text = egui::Color32::from_rgb(0x30, 0xA0, 0x60);
        let hint = egui::Color32::from_rgb(0x10, 0x20, 0xF0);
        assert_eq!(s.scrollbar.handle, hint);
        assert_eq!(s.scrollbar.handle_active, text);
        assert_eq!(s.scrollbar.track, egui::Color32::from_rgb(0x80, 0x30, 0x20));
        assert_eq!(s.row.glyph_folder, text.linear_multiply(GLYPH_ALPHA));
        assert_eq!(s.row.glyph_file, hint.linear_multiply(GLYPH_ALPHA));
    }

    /// font_family は変化フレームだけ clone する（毎フレームの String 確保を避ける）。
    #[test]
    fn font_family_reported_only_when_changed() {
        let v = cfg();
        let same = visual_snapshot(&v, true, &v.font_family);
        assert!(same.font_family_changed.is_none());
        let diff = visual_snapshot(&v, true, "Other");
        assert_eq!(
            diff.font_family_changed.as_deref(),
            Some(v.font_family.as_str())
        );
    }

    /// 背景色の parse は **1 本**（`Color32::from_hex`）で、`#RGB` も通る（#680）。
    /// `#FFF` で下地だけ既定色へ落ちる非対称を作らない。
    #[test]
    fn background_color_accepts_short_hex_and_falls_back_to_config_default() {
        assert_eq!(background_color("#FFF"), egui::Color32::WHITE);
        assert_eq!(
            background_color("#4A2B5C"),
            egui::Color32::from_rgb(0x4A, 0x2B, 0x5C)
        );
        assert_eq!(background_color("#ffffff"), egui::Color32::WHITE);
        // 不正形はいずれも既定色へ落ちる。**リテラルを再手打ちせず既定から導く**。
        let fallback = egui::Color32::from_hex(&VisualConfig::default().background_color).unwrap();
        for bad in ["282828", "#28282", "#gggggg", "", "#", "not-a-color"] {
            assert_eq!(background_color(bad), fallback, "input: {bad:?}");
        }
    }

    /// **`#RRGGBBAA` の alpha は「無視」されない**——`Color32::from_hex` は 8 桁 / 4 桁を
    /// `from_rgba_unmultiplied` へ通し、そこで **RGB が alpha で premultiply される**（実測:
    /// `#FF000080` → `#80_00_00_80`。alpha 自体は保持される）。
    ///
    /// **入力は必ず config 経路（hex 文字列）から与える。** `from_rgba_premultiplied` で
    /// fixture を作ると premultiply 段で検出されず、この命題を検証できない
    /// （`AGENTS.md`「検証の作法」・#482 / #471）。
    #[test]
    fn background_color_premultiplies_alpha_rather_than_ignoring_it() {
        assert_eq!(
            background_color("#FF000080"),
            egui::Color32::from_rgba_premultiplied(0x80, 0x00, 0x00, 0x80)
        );
        // alpha 0 は RGB ごと 0 へ潰れる——`#FF000000` は赤ではなく**黒**になる
        assert_eq!(background_color("#FF000000"), egui::Color32::TRANSPARENT);
    }
}
