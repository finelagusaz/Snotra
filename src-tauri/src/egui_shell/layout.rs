//! egui 検索ウィンドウの純粋レイアウト/タイミングヘルパー（#532）。ウィンドウ高さ算出・
//! results ウィンドウの可視性の導出（SPEC §8.6 の 4 連言）・幾何（上端 y・バー矩形）・
//! 検索 debounce の判定・**表示幅に合わせたテキストの中間省略**（`truncate_middle_chars` /
//! `fit_middle_by_measure`・#870）・検索 UI の角丸と余白の導出（下の 2 つの文法）を Win32 非依存で
//! 持つ。ユニットテスト対象。
//!
//! **`egui` へ問うのは行高の丸め規則ただ 1 つである**（`GuiRounding`・`results_window_height`）。
//! egui に依存しない形は「egui が行をどう積むか」を**写して持つ**ことでしか成り立たず、
//! 実際に 1/32 の丸めを写し忘れてウィンドウと中身がずれた（#945）。
//! 規則は写さず SSOT へ問う（`AGENTS.md`「検証の作法」の「照合は SSOT に対して行う」）。
//!
//! # 角丸の文法
//!
//! 検索 UI（main / results）の角丸は、次の 2 つの規則から導く（#1580）。どの形の角丸も、
//! この節が正本である（`SPEC.md` §11 が指す）。
//!
//! - **入れ子**: 外側の形の中に置く形は、外側と同心にする。半径は `外側 − 余白` で、外側の
//!   半分を下限にする（[`nested_corner_radius`]）。縁に触れる形は、余白 0 の場合に当たる
//! - **ピル**（両端が半円の形）: 細い形は、半径を短辺の半分にする（[`pill_corner_radius`]）
//!
//! | 形 | 規則 | 外側 | 余白 | 半径（既定） |
//! |---|---|---|---|---|
//! | 入力欄の枠（`view.rs`） | 入れ子 | ウィンドウ | 面の余白（[`surface_inset`]） | 4（[`input_corner_radius`]） |
//! | status 行（`view.rs`） | 入れ子 | ウィンドウ | 面の余白（左右と下） | 4（同上） |
//! | トーストのボタン（`view.rs`） | 入れ子 | ウィンドウ（行に塗りの面が無い） | 面の余白（右。status 行の塗りの右端に揃える） | 4（同上） |
//! | 選択とホバーの帯（`results_view.rs`） | 入れ子 | ウィンドウ | 0 | 8（[`RESULT_ROW_CORNER_RADIUS`]） |
//! | アイコンの代わりの図形（`results_view.rs`） | 入れ子 | 行の帯 | 面の余白（図形はアイコン枠いっぱいで、枠の左端は面の線） | 4 |
//! | スクロールバーのつまみとトラック（`results_view.rs`） | ピル | — | 縁から [`scrollbar_edge_inset`] | 幅の半分（5） |
//!
//! スクロールバーは両方の規則に従う。縁から離す余白を `角の半径 − 幅/2` にすると、幅いっぱいの
//! ときにピルの半円がウィンドウの角と同心になる（[`scrollbar_edge_inset`]）。
//!
//! ウィンドウの角は DWM が描く（[`WINDOW_CORNER_RADIUS`]）。egui の文字選択の帯とキャレットは
//! 角丸を持たず、この文法の対象外である（文字の一部として描かれる）。
//!
//! # 余白と文字の位置の文法
//!
//! 検索 UI（main / results）の余白と文字の位置は、2 つの間隔の段と、そこから引く縦の線
//! （揃える列）から導く（#1582）。どの余白と文字の位置も、この節が正本である（`SPEC.md` §11 が指す）。
//!
//! 間隔の段:
//!
//! - **面の余白**（surface inset）: `bar_inset` を整数 px へ丸めた値（[`surface_inset`]。既定 7）。
//!   ウィンドウの縁から面まで、面と面の間、アイコン枠と文字の間の距離である。`bar_padding` に追従する
//! - **文字の余白**（text inset）: 面の端から、その面に置く文字までの距離（[`TEXT_INSET`]。4）。
//!   入力欄の `TextEdit` の左右の margin と同じ値である
//!
//! 縦の線（左右対称。右は右の縁から同じ距離）:
//!
//! | 線 | 位置（既定） | 置くもの |
//! |---|---|---|
//! | 縁 | 0 | results の選択・ホバーの帯 |
//! | 面の線 | 面の余白（7） | 入力欄の枠・status 行の塗り・トーストのボタン群の右端・results のアイコン枠の左端 |
//! | 文字の線（[`text_column`]） | 面の余白 + 文字の余白（11） | 入力欄・status 行・トーストの本文の左端、アイコンなしの results の文字の左端、results の文字の右の限界 |
//! | アイコンの後の文字の線（[`result_text_left`]） | 面の余白 + アイコン枠 + 面の余白（28） | アイコンありの results の文字の左端 |
//!
//! **main と results の文字の列を揃える。** results ウィンドウは main と同じ x・同じ幅に置かれる
//! （`window_coordinator.rs` の `position_results_below_main`）ので、上下の 2 つのウィンドウで
//! 文字の線が同じ画面の列になる。アイコンありの results は、アイコン枠の分だけ文字が右にあり、
//! アイコン枠の左端が面の線に揃う。
//!
//! 縦（横の線）は面ごとに決まる。バー行の入力欄は行の上下から面の余白の位置にあり、
//! 中身の高さは [`field_height`] である。トーストのボタンも同じ高さで同じ位置に置く。トースト行は
//! バー行の直下にあるので、入力欄の下端からボタンの上端までは面の余白の 2 倍になる（status 行の
//! 塗りは上を縮めず、入力欄との隙間が面の余白 1 つ分である。ボタンの下端は status 行の塗りの下端と揃う）。
//! ボタンの幅は文字幅に左右の文字の余白を足した値で、ボタンどうしの間隔とボタン群と本文の間は
//! 面の余白である。
//!
//! 固定 px として残すもの（`SPEC.md` §11 が許す余白・アイコン枠・境界線の太さ）は、
//! [`TEXT_INSET`]・アイコン枠（[`ICON_FRAME_SIZE`]。14）・アイコンのテクスチャの一辺
//! （`crate::icon::ICON_SIZE`。16。枠より 1px ずつはみ出す）・`TextEdit` の縦の margin（2）・
//! 枠線の太さ（1）である。
//!
//! 受容する残余:
//!
//! - `bar_padding` が 0〜1 だと面の余白が 0 になる。トーストのボタンどうしが接し、ボタンの高さが
//!   行の高さに等しくなり、ボタンの文字がボタンの高さを超えうる。アイコンは 1px ウィンドウの外へ出て、
//!   文字と 1px 重なる。入力欄もウィンドウの縁に接する設定であり、この文法どおりの帰結である
//! - results の文字の右の限界は、幅いっぱいのスクロールバーのつまみと 2px 重なる。スクロールバーは
//!   行の幅を減らさず（floating）、休止中は透明なので、重なりが見えるのはつまみが出ている間だけである

use egui::emath::GuiRounding as _;
use std::time::{Duration, Instant};

/// path 行のフォントサイズ(#646)。view.rs `RowTheme::path_size` と同係数——
/// 正本はここ(layout の Metrics が同じ値で行高を積算するため。二重定義は行高と描画の
/// 不一致バグになる)。
pub fn path_size(font_size: u32) -> f64 {
    (font_size as f64 * 0.78).max(9.0)
}

/// status 行・updater トーストの文字サイズ（#672）。SPEC §11 の規範「文字サイズに固定値を
/// 書かない・補助要素は `font_size` からの比率で導く」の適用。
///
/// **係数がパス行（0.78）と違うのは意図である。** パスは行の副次情報だが、status 行と
/// トーストは**その行の主メッセージ**であり、読ませる必要がある。0.87 は既定
/// `font_size = 15` で 13.05px となり、13px と実質同じ見た目になる——既定設定の利用者の
/// 見た目を 13px 固定のときから変えない値である（#672）。
pub fn status_size(font_size: u32) -> f64 {
    (font_size as f64 * 0.87).max(11.0)
}

/// 行高・バー高・toast 高の算出値(#646)。config `visual` から毎フレーム導出し
/// キャッシュしない(font_size と同じ live-read 方針)。
pub struct Metrics {
    /// font_size + bar_padding。既定(15+28)=43、font 24 で 52 を再現。
    pub bar_height: f64,
    /// 2 行表示(#646)の積算: font_size + path_size + row_padding + 4。下限 24。公称の文字サイズで積む
    /// ので、egui が置く 2 行（行送りを含む）より低いことがある。描画は 2 行の間に行間を置かず、
    /// 字形のインクで縦中央に置いて収める（#1578・`results_view.rs` の `draw_result_row`）。
    pub row_height: f64,
    /// bar_height と同値(§20.3 の toast 行)。
    pub toast_height: f64,
    /// バー帯の内側に取る**四辺一様**の余白(#646・実機目視で追加)。入力欄はこの余白の
    /// 内側いっぱい(高さ [`field_height`]。余白は [`surface_inset`] で整数 px へ丸めて使う)を占めるため、上下左右の見た目の枠が
    /// 等しくなる。`bar_padding / 4` は「font_size に対する入力欄の内部余白」も同値に保つ
    /// 導出(既定 28/4=7 のとき font 15 で欄高 29・font 24 で欄高 38——どちらも文字の上下に 7)。
    pub bar_inset: f64,
}

impl Metrics {
    pub fn from_config(font_size: u32, row_padding: u32, bar_padding: u32) -> Self {
        let f = font_size as f64;
        let bar_height = f + bar_padding as f64;
        let row_height = (f + path_size(font_size) + row_padding as f64 + 4.0).max(24.0);
        Self {
            bar_height,
            row_height,
            toast_height: bar_height,
            bar_inset: bar_padding as f64 / 4.0,
        }
    }
}

/// Windows 11 の DWM が `DWMWCP_ROUND` のウィンドウへ描く角丸の半径（論理 px）。
///
/// DWM の値であって Snotra が選んだ値ではない（Microsoft の設計資料が top-level ウィンドウの
/// 角丸を 8px と定め、DPI に比例する）。egui の論理 px も DPI に比例するので、論理 px のまま
/// 比べてよい。Windows 10 では角丸が無いが、そこでも入力欄の角丸はこの値から導く（受容する残余）。
pub const WINDOW_CORNER_RADIUS: f64 = 8.0;

/// results の行の帯（選択・ホバー）の角丸の半径（#1578）。
///
/// 帯は results ウィンドウの左右の縁まで届く。入れ子の規則で、外側はウィンドウ・余白は 0
/// なので、ウィンドウと同じ値になる（[`nested_corner_radius`]。当て方の表はこのモジュールの
/// `//!`「角丸の文法」）。先頭・末尾の行の帯はウィンドウの角に重なり、そこで角の形が一致する。
pub const RESULT_ROW_CORNER_RADIUS: f64 = WINDOW_CORNER_RADIUS;

/// 入れ子の角丸: 外側の形の中に `inset` だけ離して置く形の角丸の半径（#1580）。
///
/// **幾何学どおりの同心は `外側の半径 − 余白` である**——外の角と内の角が同じ中心を持つので、
/// 角でも余白の幅が辺と同じになる。ただし余白が外側の半径に近いと、ほぼ直角になる（入力欄の
/// 既定の余白 7 では `8 − 7 = 1`）。半径が小さい角は、柔らかい外の角の中で尖って見える。そこで
/// **外側の半径の半分を下限にする**（錯視の補正）。角の余白は辺より少し広がるが、目は角の形の
/// 揃いのほうを強く拾う。
///
/// 余白が 0 なら外側と一致する。負の余白は 0 として扱う（外側より大きな角にしない）。
pub fn nested_corner_radius(outer: f64, inset: f64) -> f64 {
    let concentric = outer - inset.max(0.0);
    concentric.max(outer / 2.0)
}

/// ピルの角丸: 細い形の両端を半円にする半径（#1580）。短辺の半分である。
pub fn pill_corner_radius(short_side: f64) -> f64 {
    short_side / 2.0
}

/// results のスクロールバーを縁から離す余白（#1580）。
///
/// 幅いっぱいのとき、ピルの半円の中心は縁から `余白 + 幅/2` にある。それをウィンドウの角の
/// 中心（縁から [`WINDOW_CORNER_RADIUS`]）と一致させる値なので、半円はウィンドウの角と同心に
/// なり、角でも余白が辺と同じになる（既定の幅 10 なら 3）。入れ子とピルの 2 つの規則が、
/// この値でぶつからない。幅が角の直径を超えると同心にはできないので、0 で止める。
pub fn scrollbar_edge_inset(bar_width: f64) -> f64 {
    (WINDOW_CORNER_RADIUS - pill_corner_radius(bar_width)).max(0.0)
}

/// 検索入力欄の角丸の半径。入れ子の規則で、外側はウィンドウ・余白は `bar_inset` である
/// （[`nested_corner_radius`]）。
///
/// `bar_inset` は config の `bar_padding` から導かれるので、余白が狭い設定では下限より
/// 同心の値が勝つ（余白 2 なら 6）。余白は整数 px へ丸めてから使う——入力欄の外側の `Frame` が
/// 余白を同じく丸めて置くため。
///
/// **status 行の角丸もこの値を使う**（入力欄と同じ余白で置く同じ塗りの面なので、角の形を揃える）。
pub fn input_corner_radius(bar_inset: f64) -> u8 {
    nested_corner_radius(WINDOW_CORNER_RADIUS, surface_inset(bar_inset)).round() as u8
}

/// 面の余白（surface inset）: `bar_inset` を整数 px へ丸めた値（#1582）。ウィンドウの縁から面
/// まで・面と面の間・アイコン枠と文字の間の距離である（当て方はこのモジュールの `//!`
/// 「余白と文字の位置の文法」）。
///
/// **同じ線に揃えるものは、すべてこの関数を通す。** 入力欄の外側の `Frame` は余白を整数の
/// margin で置くので、丸めない値で引いた位置は、`bar_inset` が小数のとき（`bar_padding` 30 →
/// 7.5）入力欄の枠と 1px ずれる。
pub fn surface_inset(bar_inset: f64) -> f64 {
    bar_inset.round()
}

/// 文字の余白（text inset）: 面の端から、その面に置く文字までの距離（#1582）。
///
/// 入力欄の `TextEdit` の左右の margin と同じ値で、`view.rs` の `SEARCH_INPUT_MARGIN` は
/// この定数から作る。固定 px なのは、文字と面の端の間の余白は設定で変える量ではなく、
/// `TextEdit` の margin も固定だからである（`SPEC.md` §11 は余白に固定 px を許す）。
pub const TEXT_INSET: f64 = 4.0;

/// 文字の線: ウィンドウの縁から、面の中の文字までの距離（`面の余白 + 文字の余白`。既定 11）。
/// main の入力欄・status 行・トーストの本文と、アイコンなしの results の文字が、この線に揃う。
/// results の文字の右の限界も、右の縁から同じ距離である（#1582）。
pub fn text_column(bar_inset: f64) -> f64 {
    surface_inset(bar_inset) + TEXT_INSET
}

/// results のアイコン枠の一辺（#1582）。アイコンの代わりの図形はこの大きさで描く。
///
/// アイコンのテクスチャ（`crate::icon::ICON_SIZE`。16）は枠より 1px ずつはみ出す。テクスチャを
/// 枠へ縮めると補間でぼやけるので、縮めない。
pub const ICON_FRAME_SIZE: f64 = 14.0;

/// results の行の左端から、アイコン枠の中心までの距離（#1582）。枠の左端を面の線
/// （[`surface_inset`]）に置く。既定で 14。
pub fn icon_frame_center_x(bar_inset: f64) -> f64 {
    surface_inset(bar_inset) + ICON_FRAME_SIZE / 2.0
}

/// results の行の左端から、文字の左端までの距離（#1582）。
///
/// アイコンなしは文字の線（[`text_column`]）で、main の文字の列に揃う。アイコンありは、
/// アイコン枠の右端から面の余白だけ離す（既定 `7 + 14 + 7 = 28`）。
pub fn result_text_left(bar_inset: f64, show_icons: bool) -> f64 {
    if show_icons {
        let inset = surface_inset(bar_inset);
        inset + ICON_FRAME_SIZE + inset
    } else {
        text_column(bar_inset)
    }
}

/// 入力欄の中身の高さ: バーの高さから、上下の面の余白を引いた値（#1582）。下限 1。
///
/// トーストのボタンの高さもこの値にする（同じ高さの面を、行の上下から面の余白の位置に置く）。
pub fn field_height(bar_height: f64, bar_inset: f64) -> f64 {
    (bar_height - 2.0 * surface_inset(bar_inset)).max(1.0)
}

/// **main ウィンドウの** scale factor。`ResultsScale` と取り違えられないための newtype。
///
/// **フィールドは private である。** `pub f64` にすると呼び出し側で
/// `MainScale(results_scale)` と書けてしまい、型は付いても拘束にならない——構築を
/// 「ウィンドウが手元にある場所」へ閉じることが要点で、生成子は `window_coordinator::main_scale`
/// （main のハンドルから読む）だけである。
///
/// **なぜ要るか**: 物理 px への切り上げ（`results_height_phys`）のために results ウィンドウの
/// scale も読むので、同型の `f64` が 2 種類並ぶ。**doc の申し合わせではなく型で分ける**（#945）。
/// マルチモニターで main と results が別 DPI に跨れば、両者は実際に異なる値になる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MainScale(f64);

/// **results ウィンドウの** scale factor（`MainScale` の対）。生成子は `ResultsWindow::set_size`
/// （自ウィンドウのハンドルから読む）だけである。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResultsScale(f64);

impl MainScale {
    /// ウィンドウから読んだ値を包む。**呼ぶのは main のハンドルを持つ場所だけである**
    /// （`window_coordinator::main_scale`）。
    pub fn new(scale: f64) -> Self {
        Self(scale)
    }
}

impl ResultsScale {
    /// ウィンドウから読んだ値を包む。**呼ぶのは results のハンドルを持つ場所だけである**
    /// （`ResultsWindow::set_size`）。
    pub fn new(scale: f64) -> Self {
        Self(scale)
    }
}

/// main ウィンドウの高さ(#646)。bar(+status/toast)のみで結果に伸縮しない。
///
/// `status_height`: indexing 案内・起動中・一時通知の行(#700)。**入力欄に重ねず独立した行を
/// 占める**——重ね描きは「編集できるのに文字が見えない」状態を作り、実際に編集不能と報告された
/// (#700)。`toast_height`: updater toast の行(§20.3)。
///
/// 両者は独立に積む。同時成立時にどちらかを畳むと、畳んだ側の情報が黙って消える。
pub fn main_window_height(
    bar_height: f64,
    status_height: Option<f64>,
    toast_height: Option<f64>,
) -> f64 {
    bar_height + status_height.unwrap_or(0.0) + toast_height.unwrap_or(0.0)
}

/// 結果ウィンドウの高さ（#835）。**`max_results` 分の固定高**。**件数を入力に持たない**
/// ——候補が少なくてもウィンドウは縮まない（実件数フィットを採らない理由は
/// `SPEC.md`「4.5 最大列挙数」）。
///
/// **`0.0` は「hide せよ」の契約値である。** 返すのは `max_results == 0` のときだけで
/// （`config.toml` の手編集でのみ到達する・`ResultsInputs::max_results` の doc）、
/// `present_results` はこれを連言④の偽として読む。**0 を作ってはならないし、消しても
/// ならない**——この契約の正本はここである（#835）。
///
/// **作業領域の下端で抑えない**（#835）。収まらない分は画面外へはみ出す。
/// ウィンドウの大きさが表示位置で変わらないことを優先した人間裁定であり、その帰結（最下端では
/// 1 行も見えないことがある）は `SPEC.md` §4.5 が受容すると明示している。
///
/// **返すのは「egui が実際に積む高さ」である。** `row_height` を **egui の丸め規則へ通してから**
/// 件数を掛ける——egui は UI 座標を `GUI_ROUNDING`（1/32）の倍数へ丸めるため、素の
/// `row_height` を掛けた値は中身の高さと一致しない（`row_height = 34.92` の行は 34.90625 で
/// 積まれる）。**掛ける前に丸めるのが要点である**: 丸めてから掛ければ誤差は乗らないが、
/// 掛けてから丸めると 1 行あたりの誤差が件数倍に育つ。
///
/// **余りを持たない（丸め済み行高の整数倍ちょうど）。** これが成り立つのは `results_view` が
/// `item_spacing.y = 0` を敷いて**行ピッチを行高に一致させている**からであり、両者は対である
/// （片方だけ変えると最終行が切れるか、`max_results + 1` 行目の頭が覗く）。**ウィンドウ高へ
/// 余白の定数を足さない**——「ウィンドウの高さ = `ScrollArea` の高さ」であり、`ScrollArea` は
/// 与えられた高さいっぱいに行を積むので、足した分は余白にならず `max_results + 1` 行目の頭が
/// 覗く場所になる（#945）。
///
/// **これは論理 px であり、これだけでは足りない。** 物理 px へ落とす段で切り捨てが起きると
/// 最終行が再び切れる——変換は `results_height_phys` が担う（同関数の doc）。
pub fn results_window_height(max_results: u32, row_height: f64) -> f64 {
    if results_area_collapsed(max_results) {
        return 0.0; // hide の契約値。**丸めより前に返す**（`ceil` 側も 0 を保つ）
    }
    let drawn_row = f64::from((row_height as f32).round_ui());
    f64::from(max_results) * drawn_row
}

/// 連言④（`SPEC.md`「4.5 最大列挙数」）が偽になる条件——`results` が行を描く高さを持たないか。
///
/// **起動側のゲートもこの述語を見る**（#1106）。中身は [`results_window_height`] が `0.0`
/// （= hide の契約値。正本は同関数の doc）を返す条件そのもので、同関数がこれを呼ぶ
/// ——**判定が 1 つしかないので、片方だけ変わる将来が無い**。#1077 が連言③で「表示側と
/// 同じ述語を呼ぶ（同義の別式を作らない）」としたのと同じ形である。
///
/// **`row_height` を引数に持たない。** [`results_window_height`] の第 2 引数へ production で
/// 届く値は `Metrics::row_height` だけであり、そこには下限 24.0 の床がある。**この 2 つは
/// 測られ方が違う**——床は `metrics_row_floor_is_24` が測るが、**「届く値がそれだけである」
/// のは規範であって、どのテストも測っていない**（`ResultsInputs` を組み立てる箇所を増やせば
/// 破れる）。同値そのものは `results_area_collapsed_matches_the_zero_height_contract` が
/// 代表的な行高について測る。
pub fn results_area_collapsed(max_results: u32) -> bool {
    max_results == 0
}

/// `icon_prefetch_range` が可視ぶんの上下へ何画面ぶん先読みするか。
///
/// **この係数は config キーにしない。** `Config::icon_cache_cap` が派生値なのは
/// 「上限 ≥ ワーキングセット」という**不等式を検証なしで構造的に成立させる**ためだが
/// （同メソッドの doc）、先読みマージンに保つべき不等式は無い——「大きくすれば体感が良く
/// 費用が増える」だけのレイテンシ／費用のチューニング定数である。設定可能にすると
/// 「マージンだけ大きくして 200 件へ戻す」設定を作れてしまい、絞った意味が無くなる。
/// 名前付き定数にする作法は `snotra_core::config` の `ICON_CACHE_RETENTION_FACTOR` と同型。
const ICON_PREFETCH_SCREENS: usize = 1;

/// アイコン抽出を積むべき行の範囲——viewport に見えている行に、上下
/// `ICON_PREFETCH_SCREENS` 画面ぶんの先読みマージンを足したもの。
/// `total_rows` でクランプ済みの半開区間を返す。
///
/// **これは「描く行」ではない。** 行の描画は `results_list_ui` が `snapshot.rows` 全件に
/// 対して行い（仮想化しない——`show_rows` にすると描画されない行の `scroll_to_me` が
/// 発火せず、世代交代フレームで選択行へ戻れなくなる）、テクスチャの保持も全件のままである
/// （テクスチャのメモリ境界〔#532〕は 16x16 テクスチャ数百 KB の話で、そこは支配項ではない）。
/// **絞るのは抽出だけである。**
///
/// **理由は測ってある**（2026-08-06・release・`icon::tests::icon_pipeline_cost_probe`・
/// 既定 scan paths の 133 件）: `SHGetFileInfoW` → GDI の区間が 1 件あたり p50 **3048us** を
/// 占め、PNG encode（114us）・decode（12us）は合計しても 0.5% に届かない。133 件を rayon 並列で
/// 一括抽出した実時間は **87.8ms**。`snapshot.rows` は `visible_rows`（既定 8）ではなく
/// `effective_result_limit`（既定 **200**・設定次第で 1000）ゆえ、絞らなければ 1 回の settle が
/// この規模を丸ごと払う——画面に出る 8 個のために全件シェルへ問い合わせることになる。
/// **支配項は呼び出し回数であり、呼び出し 1 回の中身ではない。**
///
pub fn icon_prefetch_range(
    offset_y: f32,
    viewport_h: f32,
    row_height: f32,
    total_rows: usize,
) -> std::ops::Range<usize> {
    if !row_height.is_finite() {
        return 0..total_rows;
    }
    // **ピッチは egui が実際に積む値へ丸めてから使う**（正本は `results_window_height` の
    // `drawn_row`）——素の `row_height` で割ると、行の積み方と index のマッピングが僅かにずれる。
    // 丸めた結果が 0 以下になる病的な入力もここで弾く（除算が壊れる）。
    // なお `results_list_ui` は `item_spacing.y = 0.0` を敷いてピッチ = 行高を構造的に真に
    // しているが、この関数は呼ばれ方に依存しない。
    let pitch = row_height.round_ui();
    if pitch <= 0.0 {
        return 0..total_rows;
    }
    // 非有限・異常値は `max(0.0)`（NaN を 0 にする）と飽和 cast、そして `min(total_rows)` の
    // 3 段で吸収する——`is_finite` の分岐を別に置く必要はない。
    // 端数の行も見えている（+1）。`viewport_h = 0` でも最低 1 行は積む。
    let rows_in_view = ((viewport_h.max(0.0) / pitch).ceil() as usize)
        .saturating_add(1)
        .min(total_rows);
    let first = ((offset_y.max(0.0) / pitch).floor() as usize).min(total_rows);
    let margin = rows_in_view.saturating_mul(ICON_PREFETCH_SCREENS);
    let start = first.saturating_sub(margin);
    let end = first
        .saturating_add(rows_in_view)
        .saturating_add(margin)
        .min(total_rows);
    start..end
}

/// 計測用。マージしない。[`icon_prefetch_range`] から先読みの分と余分の 1 行を除いた、見えている行。
pub(crate) fn icon_visible_range(
    offset_y: f32,
    viewport_h: f32,
    row_height: f32,
    total_rows: usize,
) -> std::ops::Range<usize> {
    let pitch = row_height.round_ui();
    if !row_height.is_finite() || pitch <= 0.0 {
        return 0..total_rows;
    }
    let top = offset_y.max(0.0) / pitch;
    // 丸めの誤差で、見えていない次の行まで数えない。
    let bottom = top + viewport_h.max(0.0) / pitch - 0.05;
    let first = (top.floor() as usize).min(total_rows);
    let end = (bottom.max(0.0).ceil() as usize).clamp(first, total_rows);
    first..end
}

/// results ウィンドウの**物理**高さ（#945）。論理高を**切り上げて**物理 px にする。
///
/// **`round` ではなく `ceil` である。** ウィンドウの物理高は整数 px、論理高は連続量であり、
/// `round` は半分の確率で下へ丸められて最終行を削る。実測では font_size 8..48 × 件数 1..50 ×
/// scale 5 種の **10,250 通り中 3,702 件（36%）で最終行が切れていた**（最悪 1.125pt）。
/// `ceil` にすると**任意の scale で切れが 0 になる**（カスタムスケーリングの 1.1・1.37 でも）。
///
/// **切れを消す代償は余りである。** 最大 0.97pt（scale 1.0）で、scale が上がるほど小さい
/// （2.0 で 0.47pt）。最小の行高 24pt の 4% 未満ゆえ `max_results + 1` 行目は覗かない。
///
/// **egui と tao の格子は揃えられない。** 一元化の条件は「1 物理 px が 1/32 の整数個」だが、
/// これが成り立つのは scale が 2 の冪のときだけで、1.25 では 25.6 個・1.5 では 21.33 個に
/// なる（実測）。`row_height` を 4pt の倍数へ量子化すれば 25% 刻みの scale では揃うが、
/// カスタムスケーリングで破れるうえ font_size 14 と 15 が同じ行高に落ちる。ゆえに
/// **格子を揃えるのではなく、最後に丸める 1 点をここに定めて必ず切り上げる**——直列な丸めでは
/// 最終段が全体を支配するため、上流の格子が噛み合わなくてもこれで足りる。
/// **`ResultsScale` を要求する。** 生の `f64` を取ると main の scale を渡せてしまい、
/// マルチモニターで別 DPI に跨ったときウィンドウが誤った大きさになる（`MainScale` の doc）。
pub fn results_height_phys(logical_height: f64, scale: ResultsScale) -> u32 {
    (logical_height * scale.0).ceil().max(0.0) as u32
}

/// results ウィンドウの**物理**サイズ（幅, 高さ）。`ResultsWindow::set_size` が渡す唯一の口である。
///
/// **幅と高さで丸めが違うのは意図である。** 高さは `ceil`（`results_height_phys`——切り捨てが
/// 最終行を削る）、幅は `round`（行の描画に影響せず、`ceil` にするとウィンドウが 1px ずつ育つ）。
///
/// **この関数があるのは `ResultsScale` の中身を呼び出し側へ漏らさないためである。** 生の `f64`
/// を取り出せる口を作ると、そこで `MainScale` の値を包み直せてしまい、newtype で分けた意味が
/// 消える（`MainScale` の doc）。ウィンドウ側は「論理サイズと自ウィンドウの scale を渡す」だけでよい。
pub fn results_size_phys(
    width_logical: f64,
    height_logical: f64,
    scale: ResultsScale,
) -> (u32, u32) {
    let width = (width_logical * scale.0).round().max(0.0) as u32;
    (width, results_height_phys(height_logical, scale))
}

/// ウィンドウの外形に含まれる**不可視枠**の厚み（物理 px）。
///
/// Windows は装飾を消したウィンドウにも不可視枠を持たせる。`GetWindowRect`（tauri の
/// `outer_position` / `outer_size` が返す座標系）はこの枠を**含み**、`DwmGetWindowAttribute`
/// の `DWMWA_EXTENDED_FRAME_BOUNDS` は含まない。ゆえに外形どうしを突き合わせて隙間を作ると、
/// 枠の厚みがそのまま**見た目の隙間**へ乗る。
///
/// **上辺が 0 であることを前提にしてはならない。** DPI 125% の機体では上 0 / 下 8 / 左右 8 と
/// 実測したが、それは観測値であって述語ではない——[`results_top_y`] の呼び出し元は両辺とも
/// ウィンドウから読む。
///
/// **`window_coordinator::FrameGeom` の `inset_h`（外形 − 内形）とは別の量である。** 同じ機体で
/// こちらは 8、あちらの doc が記録する実測は 10 で、混ぜれば 2 px ずれる。内形（クライアント
/// 領域）と拡張フレーム境界は別々の矩形であり、一致を測ったことは無い。
///
/// **差し引けば外形どうしは重なる。** その帯のマウス入力を main が受ける件は受容する残余で、
/// 正本は `window_coordinator::position_results_below_main` の「受容する残余」節である。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InvisibleBorders {
    /// main ウィンドウの**下辺**の厚み。
    pub main_bottom: i32,
    /// results ウィンドウの**上辺**の厚み。
    pub results_top: i32,
}

/// results ウィンドウの上端の**物理** y（#752）。`window_coordinator::position_results_below_main`
/// の算術部（#749）。
///
/// **隙間は見えるものどうしの間隔である**（`SPEC.md`「11. ビジュアル」の
/// 「`window_gap`（既定 4px・`[visual]` の config キー・live-read）だけ離して配置し」）。ゆえに `main_y + main_height_phys` が指す外形の下端を
/// そのまま基準にせず、[`InvisibleBorders`] の分を両側から差し引く。差し引かないと、
/// 見た目の隙間は DPI 125% で 13 物理 px になり、意図した 5 物理 px の 2 倍を超える（実測・#1208）。
///
/// **算出と適用（`set_position`）を分けるために出したのではない**——ここへ出すのは**式を
/// テスト可能にするため**であり、`window_coordinator` 側は Win32 を 1 回だけ読んでこの式を呼ぶ薄い
/// ラッパーのままである。消費者は 2 つ（毎フレームの drive と `Moved` リスナー）で、
/// どちらも同じラッパーを通る。
///
/// `main_scale` は **main ウィンドウの** scale である。`ResultsWindow::set_size` は高さを物理 px で
/// 指定するために **results ウィンドウの** scale を読む（同関数の doc）が、
/// 両者は `MainScale` / `ResultsScale` に分かれており、**取り違えはコンパイルが通らない**（#945）
/// （実測: 双方向で `expected MainScale, found ResultsScale` / その逆）。ここが要求するのは
/// **main の** scale である。**マルチモニターで main と results が別 DPI のモニターに跨るとき、
/// 両者は実際に異なる値になる**——型で分けたのはその状況で黙って誤らないためである。
pub fn results_top_y(
    main_y: i32,
    main_height_phys: u32,
    gap_logical: u32,
    main_scale: MainScale,
    borders: InvisibleBorders,
) -> i32 {
    main_y + main_height_phys as i32 - borders.main_bottom
        + (f64::from(gap_logical) * main_scale.0).round() as i32
        - borders.results_top
}

/// 論理 px を物理 px へ直す（#878）。**丸め規則の唯一の置き場である。**
///
/// **規則は `f64::round`（0 から遠ざかる丸め）でなければならない**——`set_size` に渡した
/// `LogicalSize` を tao/dpi が物理へ戻すときの変換が `dpi::Pixel::from_f64`（= `f64::round`）
/// であり、ここが違えば **show が置く位置と、ウィンドウが実際に占める矩形がずれる**（#755 / #801 と
/// 同じ観測形の 1 px スナップ）。
///
/// **上流への依存はこの doc 1 か所に集約してある。** `dpi` が銀行家丸めへ変われば、直すのは
/// ここだけである——**同じ物理バー高を 2 通りに導出すると**、一致は偶然に依る（#878）。
///
/// **[`results_top_y`] の gap 換算は式が逐語で同じだが、ここへ束ねていない**（`/dry-check`
/// で「維持」と判定・#878）。あちらはウィンドウの矩形と一致する必要が無く、**上流が丸め規則を
/// 変えたときに追随しなければならないのはこちらだけ**である——片方だけが変わる将来が
/// 挙がる以上、式が同じでも概念は別である。
pub fn logical_to_phys(logical: f64, main_scale: MainScale) -> i32 {
    (logical * main_scale.0).round() as i32
}

/// バー矩形の**物理**高さ（#738）。可視中の位置クランプの材料である。
///
/// **実高（status 行・toast 行を含む高さ）ではない。** 実高でクランプすると toast が消えて
/// ウィンドウが縮んだときに位置が戻らず、hide が `read_placement_relative` 経由でそのずれを
/// 永続化する（#755 / #801 で実際に起きた失敗）。「バーの位置はユーザーが決め、行の出没では
/// 動かさない」（人間裁定・`SPEC.md` §4.7）の帰結でもあり、**`show_egui_main` が位置決めの
/// 1 手目で畳む高さと同じ導出である**——書き手が 2 人でも材料は 1 つに保つ（#877 と同型）。
///
/// **返すのは content 高さである。** 非クライアント領域の分は
/// `window_coordinator::read_frame_geom` が読んだ差分を、クランプ経路（`read_bar_anchor`）と
/// show 経路（`derive_bar_rect_phys`）が同じ形で足す（#878）。
///
/// **丸め規則は [`logical_to_phys`] が持つ**——上流（`dpi` crate）への依存の説明はあちらにある。
pub fn bar_rect_height_phys(bar_height_logical: f64, main_scale: MainScale) -> i32 {
    logical_to_phys(bar_height_logical, main_scale)
}

/// バー矩形の中心（物理座標・#738）。クランプと hide 保存の**基準モニター**を決めるために使う。
///
/// **ウィンドウ全体の矩形から基準モニターを決めてはならない**——理由の正本は
/// `monitor::point_monitor_work_area` の doc。
///
/// `bar_outer_height_phys` は**非クライアント分を足した後**の高さである
/// （`bar_rect_height_phys` の戻り値そのものではない）。合成は
/// `window_coordinator::read_bar_anchor` が 1 か所で行う。
pub fn bar_rect_center(x: i32, y: i32, width_phys: u32, bar_outer_height_phys: i32) -> (i32, i32) {
    (x + (width_phys / 2) as i32, y + bar_outer_height_phys / 2)
}

/// ウィンドウの再サイズが要るか（#749）。`set_size` は Win32 呼び出しゆえ、同値のフレームで撃たない
/// ためのデルタガードである。
///
/// **correctness のフラグではない**——results の可視性は `ResultsWindow` の `visible` が持つ
/// （意図的な分割・#671）。ここが誤って `false` を返してもウィンドウが消えることはなく、
/// 直近に適用したサイズのまま残るだけである。
///
/// 許容 `0.5` は論理 px の丸め差を吸収する値である（#646・#749）。引数は `(幅, 高さ)`——`set_size(width, height)` の引数順と揃える。
///
/// 消費者は 2 つある（**状態は共有しない。式だけを共有する**）: `ResultsWindow::set_size`
/// （memo はウィンドウの所有型が持つ）と `view.rs` の main ウィンドウガード（memo は view が持つ——main の高さの
/// 導出が show 経路（`show_egui_main`）と共有される事実の正本は `window_coordinator.rs` の `//!`。
/// ここでの結論は**memo は共有しない**ことだけである）。`main_size` を
/// results の導出へ入れないという #752 の**結論**は今も真である
/// （#752 が「意図的な 2 導出」とした部分は #755 / #801 で反転した）。
pub fn size_delta_exceeds(prev: (f64, f64), next: (f64, f64)) -> bool {
    (next.0 - prev.0).abs() > 0.5 || (next.1 - prev.1).abs() > 0.5
}

/// SPEC §8.6「検索結果ウィンドウの可視性（従属軸）」の 4 連言を、**生の入力から**受け取る
/// （#752）。
///
/// **融合した bool を受け取らない。** 連言②「結果が空でない」と③「通常結果を隠していない」を
/// 1 つの bool へ潰すと、テストが「0 件だから隠れた」と「carve-out だから隠れた」を
/// **区別できない**（#752）。
#[derive(Debug, Clone, Copy)]
pub struct ResultsInputs {
    /// 連言①: main が可視か（`window_coordinator::read_main_visible` が窓の実状態から読む）。
    pub main_visible: bool,
    /// 連言③: 通常結果を隠すか（`search_state::plain_results_hidden` の結果）。
    /// **クリック逆流の消費より前に読んだ値**を渡す（`present_results` の doc）。
    pub plain_hidden: bool,
    /// 連言②の材料: 現在の結果件数。**クリック逆流の消費より後に読む**（同上）。
    pub result_count: usize,
    /// 連言④を②から独立させる唯一の入力（`appearance.effective_visible_rows()`）。
    /// **0 は到達可能である**——本体の config 適用経路は `Config::validate()` を通らず、
    /// 設定 UI の `1..=50` clamp は `config.toml` の手編集を止めない。
    ///
    /// **`plain_hidden` / `result_count` と同じく読み点の制約を持つ**（#1106）——ただし理由は
    /// フレーム内の前後ではなく、**起動側のゲートと同じ 1 回の読みでなければならない**こと
    /// である。正本は [`crate::egui_shell::window_coordinator::DriveResultsInputs`] の doc
    /// （**あちらでの名前は `visible_rows`**、型は `FrameVisibleRows` である——この struct は
    /// 生の `u32` を受け取るので、フィールド名も型も一致しない）。
    pub max_results: u32,
    pub row_height: f64,
}

/// results ウィンドウの見せ方の決定（#752）。**driver はこの高さをそのまま `set_size` へ渡す**
/// ——作業領域では調整しない（#835・`results_window_height` の doc）。
///
/// `{ visible: bool, height: f64 }` の struct にはしない。`visible: true, height: 0.0` という
/// 不正状態が構築でき、「高さ 0 は hide」という契約（`results_window_height` の doc）と
/// 矛盾するためである。先例は `search_state::EscapeOutcome` と `lifecycle::BlurAction::Rearm`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResultsPresentation {
    Hidden,
    Visible { desired_height: f64 },
}

/// 4 連言を導く（#752）。判定式の正本はここ 1 か所である。
///
/// **`main_visible` を条件に含めるのが要石である**（#671）。main を hide しても
/// `state.results()` は消えない（reset は show 側の `reset_pending` 消費でしか起きない）ため、
/// 結果は hidden 中も残る。hidden 中に main の update() が 1 フレームでも走ると
/// （`config-applied` / `indexing-*` / updater 完了の `wake_main` 自体は main の可視性を
/// 見ない）、results だけが最前面に取り残される。
///
/// **並行性は条件に入らない。** 可視性を変える関数はイベントループスレッドへ閉じており、
/// この判定と `ResultsWindow::show` のあいだに hide が割り込む並びは**構築できない**。
/// **閉じ込めの範囲と、その外側に残るものの正本は `window_coordinator::hide_egui_main` の doc である。**
/// **「hidden 中は update() が走らない」という命題には依存しない**（機構は tao/OS 層の配送
/// 抑止と #697 で実測済みだが、この判定はそれに依存せず成立する）。
///
/// **読み点の非対称は呼び出し側の責務である**（#752）。同一フレーム内で、③ `plain_hidden`
/// はクリック逆流の消費**前**に、②の材料 `result_count` は消費**後**に読む。間に挟まる
/// `start_launch` が `set_results(Vec::new())` を撃つため、行クリック起動フレームでは②が
/// false になってウィンドウが隠れる。**読み点を前へ寄せてはならない**——起動直後に古い行が 1 フレーム
/// 描かれる。`cargo test` では落ちない種類の回帰である。
/// **`plain_results_hidden` を前後で 2 回読んでもならない**——`indexing` は `AtomicBool` の
/// live-read で、同一フレーム内でも値が変わりうる。**その `indexing` については構造が担う**
/// （#1077）: `view.rs` が 1 フレーム 1 回だけ読み、
/// [`crate::egui_shell::FrameIndexing`] として配る。**この型は `window_coordinator` の外では
/// 構築できない**ので、別の値から作った `indexing` を渡す経路はコンパイルが通らない。
/// **残り 2 入力（`view_kind` / `instant_rows`）は依然として規範である**——それらは
/// `on_enter` の前後で正当に変わるため凍結できず、読み点を動かさないことでしか守れない。
///
/// **②と④は完全に独立している**（#835）。高さが件数を入力に持たないため、「0 件だから
/// 高さ 0、ゆえに hide」という代行は成り立たない——②は `result_count > 0` として連言に
/// 直接現れる。④が偽になるのは `max_results == 0` のときだけである（#835）。
pub fn present_results(i: ResultsInputs) -> ResultsPresentation {
    let desired_height = results_window_height(i.max_results, i.row_height);
    if i.main_visible && !i.plain_hidden && i.result_count > 0 && desired_height > 0.0 {
        ResultsPresentation::Visible { desired_height }
    } else {
        ResultsPresentation::Hidden
    }
}

/// フレームの開始時刻を 1 つだけ持ち、前フレームからの間隔を返す（#1004）。
/// **間隔は合否ではなく内訳である**——判定に使うのはフレームの所要時間の側で、このランタイムはイベント駆動ゆえ健全でも間隔は debounce 幅・打鍵間隔まで開く（docs/superpowers/specs/2026-08-10-search-worker-design.md（docs/superpowers/ は削除済み。aa370a74 の版で読める） の §3.3 が正本）。
#[derive(Default)]
pub struct FrameTimer {
    last_began: Option<Instant>,
}

impl FrameTimer {
    pub fn begin(&mut self, now: Instant) -> Option<Duration> {
        let interval = self.last_began.map(|prev| now.duration_since(prev));
        self.last_began = Some(now);
        interval
    }
}

/// 打鍵 debounce（#532）。時刻は driver が注入する（純粋・テスト可能）。
///
/// 2 つの時間を持つ（#1599）。**発行の間隔**（`interval`）は、検索をどれだけ詰めて出すかを決める。
/// 最後の入力から発行の間隔が過ぎたら、予約した trailing を撃ち（その前に次の入力が来たら、その入力の leading が代わる）、
/// 次の入力はまた leading になれる。
/// 次の入力が leading になるかは入力の時刻で決まり、間にフレームが走ったかには依らない。
/// **armed の窓**（`armed_for`）は、[`Self::is_armed`] が真である長さで、最後の入力から数える。
/// armed の読み手（`LauncherController::is_search_armed` と `search_debounce.is_armed()` の呼び出し点）は
/// 打鍵の続きを窓の長さで測っているので、発行を詰めてもこの長さは変えないために分けてある。
/// - on_input: 入力フレーム。前の入力からの経過を受け取る。leading なら true を返し、以後 armed。
/// - poll: 各フレーム。発行の間隔を過ぎたら trailing を撃ち（予約していれば）、armed の窓を過ぎたら disarm する。
pub struct Debouncer {
    interval: Duration,
    armed_for: Duration,
    leading: bool,
    state: DebounceState,
}

/// [`Debouncer`] の状態。armed とは、`Idle` 以外の 3 状態を指す。
#[derive(Clone, Copy, PartialEq, Eq)]
enum DebounceState {
    Idle,
    /// leading を撃った後、入力が無い。発行の間隔を過ぎても trailing を撃たない——leading が既に
    /// 同じクエリで検索している（#1443）。
    LeadingOnly,
    /// 発行の間隔の内に、leading を撃たなかった入力があった。発行の間隔を過ぎたら trailing を撃つ。
    TrailingPending,
    /// 発行の間隔は過ぎ、armed の窓だけが残っている。撃つものは無く、次の入力は leading になる。
    Quiet,
}

impl Debouncer {
    /// `armed_for` が `interval` より短ければ `interval` に揃える（armed の窓は発行の間隔を含む）。
    pub fn new(interval: Duration, armed_for: Duration, leading: bool) -> Self {
        Self {
            interval,
            armed_for: armed_for.max(interval),
            leading,
            state: DebounceState::Idle,
        }
    }

    /// 次に状態が変わるまでの残り。呼び出し側が repaint の deadline を再要求するために使う
    /// （coalescing 対策・#532）。armed でなければ `None`。
    pub fn next_deadline(&self, elapsed_since_input: Duration) -> Option<Duration> {
        let until = match self.state {
            DebounceState::Idle => return None,
            DebounceState::LeadingOnly | DebounceState::TrailingPending => self.interval,
            DebounceState::Quiet => self.armed_for,
        };
        Some(until.saturating_sub(elapsed_since_input))
    }

    /// armed のままか（最後の入力から armed の窓の内か）。
    pub fn is_armed(&self) -> bool {
        self.state != DebounceState::Idle
    }

    /// 入力があったフレームで呼ぶ。`elapsed_since_prev_input` は前の入力からの経過である。leading 有効で、
    /// 前の入力から発行の間隔が過ぎていれば（間に `poll` が走ったかに依らず）、または armed でなければ
    /// true（＝今すぐ検索）。leading を撃たなかった入力は、trailing を予約する。
    #[must_use = "leading 発火の信号を落とすとバースト先頭の検索が飛ぶ（#934）"]
    pub fn on_input(&mut self, elapsed_since_prev_input: Duration) -> bool {
        // 発行の間隔の判定は、渡された前の入力からの経過で行う。間に `poll` が走らなかったら、ここで代わりに進める
        // （予約していた trailing は撃たない——この入力が、より新しいクエリで撃つ）。
        if matches!(
            self.state,
            DebounceState::LeadingOnly | DebounceState::TrailingPending
        ) && elapsed_since_prev_input >= self.interval
        {
            self.state = DebounceState::Quiet;
        }
        let fire_leading =
            self.leading && matches!(self.state, DebounceState::Idle | DebounceState::Quiet);
        self.state = if fire_leading {
            DebounceState::LeadingOnly
        } else {
            DebounceState::TrailingPending
        };
        fire_leading
    }

    /// 入力の無いフレームで呼ぶ。前回入力からの経過が発行の間隔以上なら、trailing を予約していた
    /// ときだけ true（trailing 発火）を返す。経過が armed の窓以上なら disarm する（同じ呼び出しで
    /// 両方を過ぎていれば両方が起きる）。
    #[must_use = "trailing 発火の信号を落とすと、予約は既に消えているのでこのバーストの最終クエリでは検索が走らない（次の打鍵が予約し直すまで戻らない・#934）"]
    pub fn poll(&mut self, elapsed_since_input: Duration) -> bool {
        let mut fired = false;
        if matches!(
            self.state,
            DebounceState::LeadingOnly | DebounceState::TrailingPending
        ) && elapsed_since_input >= self.interval
        {
            fired = self.state == DebounceState::TrailingPending;
            self.state = DebounceState::Quiet;
        }
        if self.state == DebounceState::Quiet && elapsed_since_input >= self.armed_for {
            self.state = DebounceState::Idle;
        }
        fired
    }

    /// armed を解除し予約済み trailing を取り消す（#532）。
    /// instant/command モード突入時に driver が呼ぶ——モード外で予約された検索が
    /// モード中に遅延発火する経路を塞ぐ（run_search は再導出ゆえ実害は無いが無駄撃ちを消す）。
    pub fn cancel(&mut self) {
        self.state = DebounceState::Idle;
    }
}

/// 中間省略を行う最小の文字数。**`results_view::truncate_middle` が元から持っていた
/// `max_chars < 4` ガードとの parity で 4 に固定する**——値を動かすと結果行の見え方が変わる
/// （3 でも `a…z` は構成できるので、4 は「構成可能性」ではなく parity が根拠である）。
///
/// **これ未満では `truncate_middle_chars` が原文を返す**ため、「`max_chars` を減らしたのに
/// 幅が跳ね上がる」非単調な段ができる。`fit_middle_by_measure` の二分探索が探索範囲を
/// ここで打ち切るのは、その段を踏まないためである。
pub const MIN_MIDDLE_KEEP: usize = 4;

/// `s` を `max_chars` 字におよそ収める中間省略（`C:\a\…\app.exe`）。head と tail を等分し、
/// 間に `…`（U+2026）を挟む。
///
/// **`results_view::truncate_middle` の中核でもある**（px ベースの API はあちらが持ち、
/// 文字数への換算だけをあちらが行う）。head/tail 分割の実装を 2 本並べないための集約。
///
/// release は `panic="abort"` ゆえ、`max_chars < MIN_MIDDLE_KEEP` ガードと空文字境界で
/// 範囲外アクセスを避ける。
pub fn truncate_middle_chars(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < MIN_MIDDLE_KEEP {
        return s.to_string();
    }
    let keep = max_chars - 1; // '…' の分
    let head = keep / 2;
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// `dir` を中間省略し、`measure` の返す実幅が `avail_px` に収まる**最長**の候補を返す（#870）。
///
/// `measure` は「候補を書式へ埋めた文字列（＝ hint 全体）の実幅」を返す。**固定部
/// （接頭辞・接尾辞）の幅を別に推定しなくて済む**のがこの注入の要点で、
/// 接尾辞の実幅を別に推定する設計は
/// これで消える。CJK も呼び出し側のフォント実寸に乗る。
///
/// **1 件でも収まる候補があれば、返す候補は必ず実測で収まっている**——収まった候補だけを
/// `best` へ記録するため、幅が `max_chars` に対して僅かに非単調でも（`…` が消した 2 字より
/// 広い場合）、収まらない候補を返さない。平均文字幅で 1 回割る近似はこの保証を持たず、
/// 溢れれば egui の末尾省略が leaf を削る＝ #870 の症状へ戻る。
///
/// **唯一の例外**は 1 件も収まらないときで、`MIN_MIDDLE_KEEP` 字版（`best` の初期値・実測を
/// 通っていない）を返す。これ以上短くできないためで、以降は egui 側の末尾省略に委ねる。この carve-out は
/// `fit_middle_narrow_avail_falls_back_to_min_keep` が予算超過ごと固定している。
///
/// 測定回数は `1 + ceil(log2(n))`（128 字で 8 回）。egui の galley キャッシュにより
/// 定常フレームではハッシュ引きになる。
pub fn fit_middle_by_measure(
    dir: &str,
    avail_px: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> String {
    if measure(dir) <= avail_px {
        return dir.to_string();
    }
    let n = dir.chars().count();
    if n <= MIN_MIDDLE_KEEP {
        return dir.to_string();
    }
    let mut best = truncate_middle_chars(dir, MIN_MIDDLE_KEEP);
    let (mut lo, mut hi) = (MIN_MIDDLE_KEEP, n - 1);
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cand = truncate_middle_chars(dir, mid);
        if measure(&cand) <= avail_px {
            best = cand;
            lo = mid + 1;
        } else {
            // mid >= MIN_MIDDLE_KEEP(=4) ゆえ underflow しない
            hi = mid - 1;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 抽出範囲が**結果全件ではなく viewport 近傍に収まる**こと——この検査が落ちるときは
    /// 「画面に出る 8 個のために 200 回シェルへ問い合わせる」状態へ戻っている
    /// （実測 105ms／settle・`icon_prefetch_range` の doc）。
    #[test]
    fn icon_prefetch_range_is_bounded_by_viewport_not_row_count() {
        // 既定相当: 行高 34、可視 8 行ぶんの viewport（272px）、結果 200 件、先頭。
        let r = icon_prefetch_range(0.0, 272.0, 34.0, 200);
        assert_eq!(r.start, 0, "先頭ではマージンで下へ出ない");
        assert!(
            r.len() <= 20,
            "可視 8 行＋上下マージンに収まる（実際 {} 件）",
            r.len()
        );
        assert!(r.len() >= 8, "可視行は必ず含む（実際 {} 件）", r.len());
    }

    #[test]
    fn icon_prefetch_range_follows_scroll_and_clamps_to_total() {
        // 中ほどまでスクロール（100 行目付近）: 範囲もそこへ移り、先頭は含まない。
        let mid = icon_prefetch_range(34.0 * 100.0, 272.0, 34.0, 200);
        assert!(mid.start > 0, "スクロール後は先頭を積まない");
        assert!(mid.contains(&100), "可視行 100 を含む");
        // 末尾: total で切り、範囲外へはみ出さない（スライス添字に使うため必須）。
        let end = icon_prefetch_range(34.0 * 195.0, 272.0, 34.0, 200);
        assert!(end.end <= 200, "total を超えない");
        assert!(end.contains(&195), "可視行 195 を含む");
    }

    #[test]
    fn icon_prefetch_range_degenerate_inputs_stay_valid() {
        // 0 件・非有限・行高 0 のいずれでも空か全件を返し、`start <= end` を破らない
        // （スライス添字に使うため、ここが崩れると release では panic=abort になる）。
        for r in [
            icon_prefetch_range(0.0, 272.0, 34.0, 0),
            icon_prefetch_range(f32::NAN, 272.0, 34.0, 50),
            icon_prefetch_range(0.0, f32::INFINITY, 34.0, 50),
            icon_prefetch_range(0.0, 272.0, 0.0, 50),
            icon_prefetch_range(-100.0, 272.0, -34.0, 50),
        ] {
            assert!(r.start <= r.end, "start <= end");
            assert!(r.end <= 50, "total を超えない");
        }
    }

    #[test]
    fn icon_visible_range_covers_only_rows_on_screen() {
        assert_eq!(icon_visible_range(0.0, 272.0, 34.0, 200), 0..8);
        assert_eq!(icon_visible_range(17.0, 272.0, 34.0, 200), 0..9);
        assert_eq!(icon_visible_range(34.0 * 195.0, 272.0, 34.0, 200), 195..200);
        for r in [
            icon_visible_range(0.0, 272.0, 34.0, 0),
            icon_visible_range(f32::NAN, 272.0, 34.0, 50),
            icon_visible_range(0.0, f32::INFINITY, 34.0, 50),
            icon_visible_range(0.0, 0.0, 34.0, 50),
            icon_visible_range(9999.0, 272.0, 34.0, 50),
        ] {
            assert!(r.start <= r.end && r.end <= 50, "{r:?}");
        }
    }

    /// #672: **文字サイズが font_size に連動する**こと自体を固定する（SPEC §11 の規範
    /// 「文字サイズに固定値を書かない」）。固定値へ戻す変更はここで落ちる。
    #[test]
    fn aux_text_sizes_scale_with_font_size() {
        // 既定 font_size=15 で 13px と実質同じ（既定設定の見た目を変えない）。
        assert!(
            (status_size(15) - 13.05).abs() < 0.01,
            "既定で 13px 相当を保つ"
        );
        // font_size を上げれば追従する（固定値なら 15 と 24 で同値になり、ここが落ちる）。
        assert!(status_size(24) > status_size(15), "font_size に連動する");
        assert!((status_size(24) - 20.88).abs() < 0.01);
        // 補助要素どうしの序列: パス行 < status 行 < 主要素（font_size 等倍）。
        assert!(
            path_size(15) < status_size(15),
            "パス行より大きい（行の主メッセージゆえ）"
        );
        assert!(status_size(15) < 15.0, "主要素より小さい");
        // 極小 font_size でも読める下限を持つ（path_size の 9.0 と同型の防御）。
        assert_eq!(status_size(1), 11.0);
    }

    #[test]
    fn leading_fires_on_burst_start_then_trailing() {
        let mut d = Debouncer::new(Duration::from_millis(50), Duration::from_millis(50), true);
        assert!(d.on_input(Duration::ZERO), "バースト先頭は leading 発火");
        assert!(!d.on_input(Duration::ZERO), "連打中は leading 抑止");
        assert!(
            !d.poll(Duration::from_millis(30)),
            "50ms 未満は trailing 抑止"
        );
        assert!(
            d.poll(Duration::from_millis(50)),
            "50ms 経過で trailing 発火"
        );
        assert!(!d.is_armed(), "trailing 発火後は disarm");
        assert!(
            d.on_input(Duration::ZERO),
            "disarm 後の入力は次のバーストの leading"
        );
    }

    #[test]
    fn no_leading_mode_only_trailing() {
        let mut d = Debouncer::new(Duration::from_millis(30), Duration::from_millis(30), false);
        assert!(!d.on_input(Duration::ZERO), "leading なしは即時発火しない");
        assert!(d.poll(Duration::from_millis(30)), "trailing のみ発火");
    }

    #[test]
    fn cancel_disarms_pending_trailing() {
        let mut d = Debouncer::new(Duration::from_millis(50), Duration::from_millis(50), true);
        assert!(
            d.on_input(Duration::ZERO),
            "leading 有効の初回はバースト先頭"
        );
        assert!(d.is_armed());
        d.cancel();
        assert!(!d.is_armed());
        assert!(
            !d.poll(Duration::from_millis(100)),
            "cancel 後は trailing 発火しない"
        );
        // cancel 後の次入力はバースト先頭扱い（leading 再発火）
        assert!(d.on_input(Duration::ZERO));
    }

    /// 回帰テスト: leading だけで終わったバーストでは trailing を発火しない（#1443）。leading が
    /// 既に同じクエリで検索しているので、入力の無い trailing は同じ検索の撃ち直しになる。
    ///
    /// **trailing を撃たなくても今までどおり disarm しなければならない**——偽を返しても armed を
    /// 落とさない実装は、repaint の残余の再要求が止まらず、`is_unsettled` も真のまま固まる。
    /// ゆえに `is_armed()` の偽と、次の入力が leading になることまで表明する。
    #[test]
    fn leading_only_burst_does_not_fire_trailing() {
        let mut d = Debouncer::new(Duration::from_millis(50), Duration::from_millis(50), true);
        assert!(d.on_input(Duration::ZERO), "バースト先頭は leading 発火");
        assert!(d.is_armed(), "leading の後も armed");
        assert!(
            !d.poll(Duration::from_millis(30)),
            "interval 未満は発火しない"
        );
        assert!(d.is_armed());
        assert!(
            !d.poll(Duration::from_millis(50)),
            "leading の後に入力が無ければ trailing は発火しない"
        );
        assert!(!d.is_armed(), "trailing を撃たなくても disarm する");
        assert!(
            d.on_input(Duration::ZERO),
            "disarm 後の入力は次のバーストの leading"
        );
    }

    /// 発行の間隔と armed の窓は別の時間である（#1599）。発行の間隔を過ぎた後の入力は、armed の
    /// 窓の内でも leading で撃つ——続けて打つ間も、打鍵ごとに待たずに検索を出すため。
    #[test]
    fn input_after_fire_interval_leads_even_while_armed() {
        let mut d = Debouncer::new(Duration::from_millis(15), Duration::from_millis(50), true);
        assert!(d.on_input(Duration::ZERO), "バースト先頭は leading");
        assert!(
            !d.poll(Duration::from_millis(20)),
            "leading だけなら撃たない"
        );
        assert!(d.is_armed(), "発行の間隔を過ぎても armed の窓の内は armed");
        assert!(
            d.on_input(Duration::from_millis(20)),
            "発行の間隔を過ぎた入力は、armed の窓の内でも leading"
        );
        assert!(
            !d.on_input(Duration::from_millis(5)),
            "発行の間隔の内の入力は leading しない"
        );
    }

    /// leading の判定は前の打鍵からの経過で行う（#1599）。前の打鍵から発行の間隔が過ぎていれば、その間に
    /// `poll` が一度も走らなくても leading で撃つ——フレームの配送が打鍵より遅れる機体（60 Hz など）でも
    /// 続けて打つ間の検索を待たせないため。予約していた trailing は、より新しいクエリの leading が代わる。
    #[test]
    fn input_after_fire_interval_leads_without_poll() {
        let mut d = Debouncer::new(Duration::from_millis(15), Duration::from_millis(50), true);
        assert!(d.on_input(Duration::ZERO), "バースト先頭は leading");
        assert!(
            d.on_input(Duration::from_millis(20)),
            "poll が走らなくても、発行の間隔を過ぎた入力は leading"
        );
        assert!(
            !d.on_input(Duration::from_millis(10)),
            "発行の間隔の内は trailing を予約"
        );
        assert!(
            d.on_input(Duration::from_millis(15)),
            "trailing の予約があっても、発行の間隔を過ぎた入力は leading で代わる"
        );
        assert!(
            !d.poll(Duration::from_millis(15)),
            "leading が代わったので trailing は撃たない"
        );
        assert!(d.is_armed(), "armed の窓の内");
    }

    /// armed の窓は、発行の間隔とは別に、最後の入力から窓の長さまで続く（#1599）。アイコンの
    /// ゲート・Enter の flush・folder 突入が読む armed は、この窓である。
    #[test]
    fn armed_window_outlasts_fire_interval() {
        let mut d = Debouncer::new(Duration::from_millis(15), Duration::from_millis(50), true);
        assert!(d.on_input(Duration::ZERO));
        assert!(!d.on_input(Duration::ZERO), "trailing を予約する");
        assert!(
            !d.poll(Duration::from_millis(10)),
            "発行の間隔の内は撃たない"
        );
        assert!(
            d.poll(Duration::from_millis(15)),
            "発行の間隔で trailing を撃つ"
        );
        assert!(d.is_armed(), "trailing の後も armed の窓の内は armed");
        assert!(!d.poll(Duration::from_millis(30)), "trailing は 1 回だけ");
        assert!(d.is_armed());
        assert!(!d.poll(Duration::from_millis(50)), "窓の終わりでは撃たない");
        assert!(!d.is_armed(), "armed の窓を過ぎたら disarm");
    }

    /// 1 回の `poll` で発行の間隔と armed の窓を両方過ぎたら、trailing を 1 回撃って disarm まで
    /// 進む（フレームが来なかった間に両方の期限が過ぎた場合）。
    #[test]
    fn poll_past_both_deadlines_fires_once_and_disarms() {
        let mut d = Debouncer::new(Duration::from_millis(15), Duration::from_millis(50), true);
        assert!(d.on_input(Duration::ZERO));
        assert!(!d.on_input(Duration::ZERO));
        assert!(
            d.poll(Duration::from_millis(60)),
            "予約した trailing を撃つ"
        );
        assert!(!d.is_armed(), "同じ poll で窓も過ぎていれば disarm");
    }

    /// `cancel` は、発行の間隔を過ぎて armed の窓だけが残った状態からも disarm する。
    #[test]
    fn cancel_disarms_remaining_armed_window() {
        let mut d = Debouncer::new(Duration::from_millis(15), Duration::from_millis(50), true);
        assert!(d.on_input(Duration::ZERO));
        assert!(!d.poll(Duration::from_millis(20)));
        assert!(d.is_armed());
        d.cancel();
        assert!(!d.is_armed());
        assert_eq!(d.next_deadline(Duration::from_millis(20)), None);
    }

    /// 次に状態が変わる期限（repaint の再要求に使う）: 発行の間隔の内はその終わりまで、
    /// armed の窓だけが残るときは窓の終わりまで、disarm したら無い。
    #[test]
    fn next_deadline_tracks_the_nearer_state_change() {
        let mut d = Debouncer::new(Duration::from_millis(15), Duration::from_millis(50), true);
        assert_eq!(d.next_deadline(Duration::ZERO), None, "Idle には期限が無い");
        assert!(d.on_input(Duration::ZERO));
        assert_eq!(
            d.next_deadline(Duration::from_millis(5)),
            Some(Duration::from_millis(10)),
            "発行の間隔の終わりまで"
        );
        assert!(!d.poll(Duration::from_millis(20)));
        assert_eq!(
            d.next_deadline(Duration::from_millis(20)),
            Some(Duration::from_millis(30)),
            "armed の窓の終わりまで"
        );
    }

    /// #646: bar_padding=28 は font 24 で 52px をピクセル再現する(後方互換の要)。
    #[test]
    fn metrics_bar_reproduces_current_at_font24() {
        let m = Metrics::from_config(24, 6, 28);
        assert_eq!(m.bar_height, 52.0);
        assert_eq!(m.toast_height, 52.0);
    }

    /// #646: row_height は 2 行積算(name 行 + path 行 + 4 + row_padding)。
    #[test]
    fn metrics_row_is_two_line_sum() {
        let m = Metrics::from_config(15, 6, 28);
        assert_eq!(m.bar_height, 43.0);
        // path_size = max(15*0.78, 9) = 11.7 → 15 + 11.7 + 6 + 4 = 36.7
        assert!((m.row_height - 36.7).abs() < 1e-9, "row={}", m.row_height);
    }

    /// 連言④の述語が、`results_window_height` の「`0.0` を返す条件」と**同値である**ことを測る（#1106）。
    ///
    /// **この同値が、述語から `row_height` を落とせる根拠である。** production で高さの第 2 引数へ
    /// 届く値は `Metrics::row_height` だけで、そこには床 24.0 がある（`metrics_row_floor_is_24`）。
    ///
    /// **これが崩れると失うもの**: 起動側のゲート（`launcher_controller` の
    /// `activate_or_execute` / `shift_activate`）はこの述語を見るので、表示と起動の判定が割れる。
    /// 実害は 2026-08-16 に実機で測った——`visible_rows = 0` の使い捨てプロファイルで
    /// `egui_results:show` が 0 件・results ウィンドウが OS 実測でも不可視のまま `egui_launch` が出た
    /// （対照の `visible_rows = 8` では show → launch が正常に並ぶ）。
    #[test]
    fn results_area_collapsed_matches_the_zero_height_contract() {
        let row = Metrics::from_config(15, 6, 28).row_height;
        assert!(results_area_collapsed(0));
        assert_eq!(results_window_height(0, row), 0.0);
        // 設定 UI が許す範囲（1..=50）の全件で、述語と高さが同じ向きを向く
        for n in 1u32..=50 {
            assert!(!results_area_collapsed(n), "max_results={n}");
            assert!(results_window_height(n, row) > 0.0, "max_results={n}");
        }
    }

    /// #646: 下限 24(アイコン 16px + 余白)。8 + 9 + 0 + 4 = 21 → 24 へ床上げ。
    #[test]
    fn metrics_row_floor_is_24() {
        assert_eq!(Metrics::from_config(8, 0, 28).row_height, 24.0);
    }

    /// path_size は RowTheme と同係数(0.78・下限 9)。
    #[test]
    fn path_size_matches_row_theme_coefficient() {
        assert_eq!(path_size(8), 9.0);
        assert!((path_size(15) - 11.7).abs() < 1e-9);
    }

    /// #646: バー内の一様余白。入力欄は帯の内側いっぱい（[`field_height`]）を占める。
    #[test]
    fn bar_inset_leaves_symmetric_room_for_field() {
        let m = Metrics::from_config(15, 6, 28);
        assert_eq!(m.bar_inset, 7.0);
        assert_eq!(field_height(m.bar_height, m.bar_inset), 29.0); // 文字 15 + 上下 7 ずつ
        // font 24（52px バー）でも内部余白は同値に保たれる
        let big = Metrics::from_config(24, 6, 28);
        assert_eq!(big.bar_inset, 7.0);
        assert_eq!(field_height(big.bar_height, big.bar_inset), 38.0);
    }

    /// #1582: 既定（`bar_padding` 28 → 面の余白 7）の縦の線。main の文字の列は 11、アイコンなしの
    /// results の文字も同じ 11 に揃う。アイコンありは枠の中心 14・文字 28 で、#1582 より前の値のまま。
    #[test]
    fn default_vertical_lines() {
        let inset = Metrics::from_config(15, 6, 28).bar_inset;
        assert_eq!(surface_inset(inset), 7.0);
        assert_eq!(text_column(inset), 11.0);
        assert_eq!(icon_frame_center_x(inset), 14.0);
        assert_eq!(result_text_left(inset, true), 28.0);
        assert_eq!(result_text_left(inset, false), 11.0);
    }

    /// #1582: アイコンなしの results の文字は、どの `bar_padding` でも main の文字の列に揃う。
    /// 面の余白は整数 px へ丸める（入力欄の `Frame` と同じ丸め）。
    #[test]
    fn vertical_lines_follow_bar_padding() {
        // (bar_padding, 面の余白, 文字の列, 枠の中心, アイコンありの文字)
        let cases = [
            (0, 0.0, 4.0, 7.0, 14.0),
            (2, 1.0, 5.0, 8.0, 16.0),
            (10, 3.0, 7.0, 10.0, 20.0),
            (30, 8.0, 12.0, 15.0, 30.0),
            (100, 25.0, 29.0, 32.0, 64.0),
        ];
        for (padding, surface, text, center, icon_text) in cases {
            let inset = Metrics::from_config(15, 6, padding).bar_inset;
            assert_eq!(surface_inset(inset), surface, "bar_padding {padding}");
            assert_eq!(text_column(inset), text, "bar_padding {padding}");
            assert_eq!(icon_frame_center_x(inset), center, "bar_padding {padding}");
            assert_eq!(
                result_text_left(inset, true),
                icon_text,
                "bar_padding {padding}"
            );
            assert_eq!(
                result_text_left(inset, false),
                text_column(inset),
                "bar_padding {padding}: アイコンなしの results の文字が main の列からずれた"
            );
        }
    }

    /// #1582: 入力欄の中身の高さは、丸めた面の余白で引く（`Frame` が置く余白と同じ値）。
    /// 余白が小数（`bar_padding` 30 → 7.5）でも、余白 8 と中身の高さの和がバーの高さに一致する。
    #[test]
    fn field_height_uses_the_rounded_surface_inset() {
        let m = Metrics::from_config(15, 6, 30);
        assert_eq!(m.bar_inset, 7.5);
        assert_eq!(field_height(m.bar_height, m.bar_inset), 45.0 - 16.0);
        assert_eq!(
            field_height(m.bar_height, m.bar_inset) + 2.0 * surface_inset(m.bar_inset),
            m.bar_height
        );
        // 面の余白 0 では行の高さそのもの。
        let flat = Metrics::from_config(15, 6, 0);
        assert_eq!(field_height(flat.bar_height, flat.bar_inset), 15.0);
        // 下限 1（余白が行より厚い異常値でも負の高さを返さない）。
        assert_eq!(field_height(10.0, 20.0), 1.0);
    }

    /// 入力欄の角丸: 既定の余白では錯視補正の下限（外側の半径の半分）が効き、狭い余白では
    /// 同心の値が勝ち、余白 0 では外側と一致する。
    #[test]
    fn input_corner_radius_is_concentric_with_optical_floor() {
        let default_inset = Metrics::from_config(15, 6, 28).bar_inset;
        assert_eq!(input_corner_radius(default_inset), 4);
        assert_eq!(input_corner_radius(2.0), 6);
        assert_eq!(input_corner_radius(0.0), 8);
        assert_eq!(input_corner_radius(30.0), 4);
        // 余白は Frame と同じく整数 px へ丸めてから使う（2.5 → 3 → 8 − 3 = 5）。
        assert_eq!(input_corner_radius(2.5), 5);
    }

    /// 入れ子の角丸: 同心（`外側 − 余白`）に、外側の半分の下限を掛ける。余白 0 は外側と一致し、
    /// 負の余白は 0 として扱う（外側より大きな角にしない）。
    #[test]
    fn nested_corner_radius_is_concentric_with_half_floor() {
        assert_eq!(nested_corner_radius(8.0, 2.0), 6.0);
        assert_eq!(nested_corner_radius(8.0, 0.0), 8.0);
        assert_eq!(nested_corner_radius(8.0, 7.0), 4.0);
        assert_eq!(nested_corner_radius(8.0, 30.0), 4.0);
        assert_eq!(nested_corner_radius(8.0, -1.0), 8.0);
        assert_eq!(nested_corner_radius(4.0, 1.0), 3.0);
    }

    #[test]
    fn pill_corner_radius_is_half_the_short_side() {
        assert_eq!(pill_corner_radius(10.0), 5.0);
        assert_eq!(pill_corner_radius(2.0), 1.0);
    }

    /// スクロールバーの縁からの余白は、幅いっぱいのピルの半円をウィンドウの角と同心にする値で
    /// ある: 半円の中心は縁から `余白 + 幅/2` にあり、それが角の中心（縁から角の半径）と一致する。
    #[test]
    fn scrollbar_edge_inset_makes_the_pill_concentric_with_the_window() {
        assert_eq!(scrollbar_edge_inset(10.0), 3.0);
        for w in [2.0, 6.0, 10.0, 16.0] {
            assert_eq!(
                scrollbar_edge_inset(w) + pill_corner_radius(w),
                WINDOW_CORNER_RADIUS,
                "幅 {w}"
            );
        }
        // 幅が角の直径を超えると同心にできない。余白は負にせず 0 で止める。
        assert_eq!(scrollbar_edge_inset(20.0), 0.0);
    }

    /// #646: main ウィンドウは bar(+status/toast)のみで、結果による伸縮をしない。
    /// #700: status 行（indexing 案内・一時通知）は入力欄を覆わず独立した行を占める。
    #[test]
    fn main_height_is_bar_plus_optional_status_and_toast() {
        assert_eq!(main_window_height(43.0, None, None), 43.0);
        assert_eq!(main_window_height(43.0, None, Some(43.0)), 86.0);
        // status 行だけ（indexing 中・updater toast 無し）。
        assert_eq!(main_window_height(43.0, Some(43.0), None), 86.0);
        // 両方（indexing 中に更新 toast が出た）: 独立に積む——どちらも隠さない。
        assert_eq!(main_window_height(43.0, Some(43.0), Some(43.0)), 129.0);
    }

    /// #835: 結果ウィンドウは **`max_results` 分の固定高**。**件数では変わらない**
    /// （実件数フィットを採らない・`SPEC.md`「4.5 最大列挙数」）。
    ///
    /// **`row_height` の整数倍ちょうどであること**（余りを持たないこと）も測る——`results_view`
    /// が `item_spacing.y = 0` で行ピッチを `row_height` に揃えているため、余りは余白ではなく
    /// 「`max_results + 1` 行目の頭が覗く場所」になる。ここへ定数を足し戻す変更が落ちる。
    #[test]
    fn results_height_is_fixed_at_max_results_regardless_of_count() {
        let row = 37.0;
        // 既定 visible_rows = 8。件数を入力に持たないので、1 件でも 20 件でもこの高さである。
        assert_eq!(results_window_height(8, row), 8.0 * row);
        // 高さが連動するのは**設定値**であって件数ではない。
        assert_eq!(results_window_height(1, row), row);
        // 余りゼロ（行ピッチ = 丸め済み行高との対）。**割る相手は素の値ではなく丸め済みの
        // 行高である**——egui は 34.92 の行を 34.90625 で積むので、素の値で割ると整数に
        // ならない。ここを素の値で書くと、`results_window_height` の要（掛ける前に丸める）が測れなくなる。
        let drawn = f64::from((34.92_f32).round_ui());
        for &n in &[1u32, 5, 8, 20, 50] {
            let rows = results_window_height(n, 34.92) / drawn;
            assert!(
                (rows - f64::from(n)).abs() < 1e-9,
                "n={n} で {rows} 行分の高さになった（整数倍でない＝余りが出ている）"
            );
        }
        // **掛ける前に丸める**こと自体を固定する。掛けてから丸める実装は 1 行あたりの
        // 誤差が件数倍に育ち、n=50 でここが落ちる。
        for &n in &[1u32, 8, 50] {
            assert!(
                (results_window_height(n, 34.92) - f64::from(n) * drawn).abs() < 1e-9,
                "n={n}: 丸めてから掛けていない"
            );
        }
        // **`max_results = 0` は 0.0**——`config.toml` の手編集で到達可能な値であり
        // （`ResultsInputs::max_results` の doc）、0.0 は `present_results` が hide と読む
        // 契約値である。ここを落とすと 8px のスリットウィンドウが出る。
        assert_eq!(results_window_height(0, row), 0.0);
    }

    /// #945: 物理 px は**切り上げ**る。`round` だと半分の確率で下へ丸められて最終行を削る。
    ///
    /// **全域で切れが 0 になることを測る**——font_size 8..48 × 件数 1..50 × scale（標準の
    /// 25% 刻みに加え、Windows のカスタムスケーリングで到達する 1.1 / 1.37 も）。`ceil` を
    /// `round` へ戻すとここが落ちる。
    #[test]
    fn results_height_phys_never_clips_the_last_row() {
        let mut worst_slack = 0.0_f64;
        for f in 8_u32..=48 {
            let rh = Metrics::from_config(f, 6, 28).row_height;
            for n in 1_u32..=50 {
                for &scale in &[1.0_f64, 1.1, 1.25, 1.37, 1.5, 1.75, 2.0, 2.5, 3.0] {
                    let logical = results_window_height(n, rh);
                    let phys = results_height_phys(logical, ResultsScale::new(scale));
                    // ウィンドウが egui へ渡す高さ（`runtime.rs` は物理 / scale を screen_rect にする）
                    let screen = f64::from(phys as f32 / scale as f32);
                    let slack = screen - logical;
                    assert!(
                        slack >= -1e-6,
                        "font={f} n={n} scale={scale}: {} 切れる（ウィンドウ {screen} < 中身 {logical}）",
                        -slack
                    );
                    worst_slack = worst_slack.max(slack);
                }
            }
        }
        // 余りは 1 行分より十分小さい（`max_results + 1` 行目が覗かない）。最小の行高は 24。
        assert!(worst_slack < 1.0, "余りが大きすぎる: {worst_slack}");
    }

    /// hide の契約値（0.0）は丸めても物理変換しても 0 のままである。
    #[test]
    fn results_height_zero_survives_rounding_and_conversion() {
        assert_eq!(results_window_height(0, 34.92), 0.0);
        for &scale in &[1.0_f64, 1.25, 2.0] {
            assert_eq!(results_height_phys(0.0, ResultsScale::new(scale)), 0);
        }
    }

    /// #878: 丸め規則は `f64::round`（0 から遠ざかる丸め）である。
    ///
    /// **`dpi::Pixel::from_f64` と同じ規則でなければならない**——`set_size` に渡した論理値を
    /// tao/dpi が物理へ戻すときの変換がそれであり、違えば show が置く位置とウィンドウの実矩形がずれる。
    /// `.trunc()` や銀行家丸めへ替えると 0.5 の 3 例が落ちる。
    #[test]
    fn logical_to_phys_rounds_half_away_from_zero() {
        // **.5 ではない端数**: `trunc` なら 43 になるので切り捨てを弾く。
        // **銀行家丸めはここを通す**（43.6 は境界ではないため）——それを弾くのは次の 3 行である。
        assert_eq!(logical_to_phys(43.6, MainScale::new(1.0)), 44);
        // **.5 ちょうどの 3 例**: いずれも銀行家丸め（偶数へ）なら 1 小さくなって落ちる。
        assert_eq!(logical_to_phys(34.0, MainScale::new(1.25)), 43); // 42.5 → 43（偶数丸めなら 42）
        assert_eq!(logical_to_phys(43.0, MainScale::new(1.5)), 65); // 64.5 → 65（偶数丸めなら 64）
        assert_eq!(logical_to_phys(1.0, MainScale::new(2.5)), 3); // 2.5 → 3（偶数丸めなら 2）
        // 端数なし・恒等
        assert_eq!(logical_to_phys(600.0, MainScale::new(1.0)), 600);
        assert_eq!(logical_to_phys(0.0, MainScale::new(1.25)), 0);
    }

    /// #738: 論理 px × scale の四捨五入。**動機（なぜ実高ではなくバー高か）は関数 doc**。
    #[test]
    fn bar_rect_height_phys_converts_logical_to_physical() {
        assert_eq!(bar_rect_height_phys(43.0, MainScale::new(1.0)), 43);
        assert_eq!(bar_rect_height_phys(43.0, MainScale::new(1.5)), 65); // 64.5 → 四捨五入で 65
        assert_eq!(bar_rect_height_phys(43.0, MainScale::new(2.0)), 86);
        assert_eq!(bar_rect_height_phys(43.0, MainScale::new(1.25)), 54); // 53.75 → 54
    }

    /// #738: 与えられた矩形の中点。**なぜウィンドウ全体の矩形ではないかは
    /// `monitor::point_monitor_work_area` の doc**。
    #[test]
    fn bar_rect_center_is_midpoint_of_given_rect() {
        // 幅 600・バー高 43 のウィンドウが (100, 200) にある
        assert_eq!(bar_rect_center(100, 200, 600, 43), (400, 221));
        // 奇数幅は切り捨て（整数除算）
        assert_eq!(bar_rect_center(0, 0, 601, 43), (300, 21));
        // 負原点モニター（プライマリの左に置かれた副モニター）
        assert_eq!(bar_rect_center(-1920, -100, 600, 43), (-1620, -79));
    }

    /// #749: 許容 0.5 の境界。**ちょうど 0.5 は撃たない**（`>` であって `>=` ではない）。
    #[test]
    fn size_delta_exceeds_only_past_half_pixel() {
        assert!(!size_delta_exceeds((600.0, 300.0), (600.0, 300.0))); // 同値
        assert!(!size_delta_exceeds((600.0, 300.0), (600.0, 300.5))); // ちょうど境界
        assert!(size_delta_exceeds((600.0, 300.0), (600.0, 300.51))); // 境界の外
        // 負方向も同じ閾値で撃つ（`abs()` を落とすとここが落ちる）。
        assert!(size_delta_exceeds((600.0, 300.0), (600.0, 299.4)));
        assert!(!size_delta_exceeds((600.0, 300.0), (600.0, 299.5)));
    }

    /// #749: 幅と高さの**両方**を見る。片軸を落とすと、幅の live-reload か
    /// 行高の追従のどちらかが黙って効かなくなる。
    #[test]
    fn size_delta_exceeds_watches_both_axes() {
        assert!(size_delta_exceeds((600.0, 300.0), (700.0, 300.0))); // 幅だけ
        assert!(size_delta_exceeds((600.0, 300.0), (600.0, 400.0))); // 高さだけ
    }

    /// 真理値表を読みやすくするための入力組み立て。`row_height` は固定でよい
    /// （連言④の真偽を動かすのは `result_count` と `max_results` である）。
    fn inputs(main_visible: bool, plain_hidden: bool, count: usize, max: u32) -> ResultsInputs {
        ResultsInputs {
            main_visible,
            plain_hidden,
            result_count: count,
            max_results: max,
            row_height: 37.0,
        }
    }

    /// #752: SPEC §8.6「検索結果ウィンドウの可視性（従属軸）」の 4 連言の真理値表。
    ///
    /// 連言は ①`main_visible` ②結果が空でない ③通常結果を隠していない ④ウィンドウ高さ > 0。
    /// **②と③を区別できることがこの表の眼目である**（#752）——両者を 1 つの bool へ潰すと、
    /// 「0 件で隠れた」と「carve-out で隠れた」を固定できない。
    ///
    /// ④を偽にできる唯一の入力は `max_results = 0`（到達可能・`ResultsInputs::max_results`
    /// の doc）。
    ///
    /// **16 行すべてが到達可能である**（#835）。④は `max_results` だけで決まるため、
    /// `result_count = 0 ∧ max_results > 0` が「②false ∧ ④true」の 4 行を埋める——**②と④が
    /// 完全に独立しているので、測る側もその 4 行を持つ**（#835）。
    #[test]
    fn present_results_truth_table_distinguishes_all_four_conjuncts() {
        use ResultsPresentation::{Hidden, Visible};
        let h = 8.0 * 37.0; // results_window_height(8, 37.0)——件数 3 でも 8 行分

        // ①true ③true（plain_hidden = false）
        assert_eq!(
            present_results(inputs(true, false, 3, 8)),
            Visible { desired_height: h }
        ); // ②t ④t: 唯一の可視
        assert_eq!(present_results(inputs(true, false, 3, 0)), Hidden); // ②t ④f（max_results=0）
        assert_eq!(present_results(inputs(true, false, 0, 8)), Hidden); // ②f ④t（#835 で到達可能）
        assert_eq!(present_results(inputs(true, false, 0, 0)), Hidden); // ②f ④f
        // ①true ③false（carve-out で隠す）
        assert_eq!(present_results(inputs(true, true, 3, 8)), Hidden); // ②t ④t だが③で隠れる
        assert_eq!(present_results(inputs(true, true, 3, 0)), Hidden);
        assert_eq!(present_results(inputs(true, true, 0, 8)), Hidden);
        assert_eq!(present_results(inputs(true, true, 0, 0)), Hidden);
        // ①false ③true — 要石: main hidden なら行があっても出さない
        assert_eq!(present_results(inputs(false, false, 3, 8)), Hidden);
        assert_eq!(present_results(inputs(false, false, 3, 0)), Hidden);
        assert_eq!(present_results(inputs(false, false, 0, 8)), Hidden);
        assert_eq!(present_results(inputs(false, false, 0, 0)), Hidden);
        // ①false ③false
        assert_eq!(present_results(inputs(false, true, 3, 8)), Hidden);
        assert_eq!(present_results(inputs(false, true, 3, 0)), Hidden);
        assert_eq!(present_results(inputs(false, true, 0, 8)), Hidden);
        assert_eq!(present_results(inputs(false, true, 0, 0)), Hidden);
    }

    /// #835: 件数が変わっても高さが変わらないことを、判定の出力側で固定する。
    ///
    /// **上の真理値表は「可視か否か」を測るもので、高さの不変は測っていない**——真理値表の
    /// 可視行は 1 つだけなので、そこが `h` と一致することは「ある件数で正しい」しか言わない。
    /// 件数によらず一定であること（#835）はここが担う。
    #[test]
    fn present_results_height_does_not_move_with_result_count() {
        let h = 8.0 * 37.0;
        for &count in &[1usize, 2, 3, 7, 8, 20, 200] {
            assert_eq!(
                present_results(inputs(true, false, count, 8)),
                ResultsPresentation::Visible { desired_height: h },
                "件数 {count} で高さが動いた"
            );
        }
    }

    /// #671: main が hidden の間は、結果が残っていても results を出さない。
    /// これを落とすと「main は隠れたまま results だけが最前面に残る」。
    ///
    /// 上の真理値表にも同じ行があるが、**この命題は名前で追跡する価値がある**ため独立に残す
    /// ——表から 1 行落ちても、名前付きのこれが落ちる。
    #[test]
    fn results_hidden_while_main_is_hidden_even_with_rows() {
        assert_eq!(
            present_results(inputs(false, false, 3, 8)),
            ResultsPresentation::Hidden
        );
        // 対照: main が可視なら同じ入力で出る（要石が効いているのは①だけだと示す）
        assert!(matches!(
            present_results(inputs(true, false, 3, 8)),
            ResultsPresentation::Visible { .. }
        ));
    }

    // `present_results` と同じ式をテストローカルに書いて直積で突き合わせる等価グリッドは
    // 置かない——実装と同じ式を 2 度書くだけのトートロジーになる（#697「トートロジーテスト削除」・
    // #835）。網羅性は上の真理値表（16 行・全行が到達可能）が、高さの不変は
    // `present_results_height_does_not_move_with_result_count` が担う。

    /// #752: 上端 = main の下端 + gap（論理 → 物理へ換算して四捨五入）。
    ///
    /// **`.round()` の境界を通す入力を必ず含める。** `gap × scale` が整数になる組み合わせ
    /// （gap ∈ {0,4,16} × scale ∈ {1.0,1.5,2.0} など）だけでは、丸めを**一度も検査しない**
    /// テストになる。Rust の `f64::round` は half を 0 から遠い側へ丸める。
    #[test]
    fn results_top_y_rounds_gap_at_half_boundary() {
        let none = InvisibleBorders::default();
        // scale 1.0: 換算なし
        assert_eq!(results_top_y(100, 43, 4, MainScale::new(1.0), none), 147);
        // 積がちょうど x.5（丸めの境界）
        assert_eq!(results_top_y(0, 0, 3, MainScale::new(1.5), none), 5); // 4.5 → 5
        assert_eq!(results_top_y(0, 0, 1, MainScale::new(1.5), none), 2); // 1.5 → 2
        assert_eq!(results_top_y(0, 0, 3, MainScale::new(0.5), none), 2); // 1.5 → 2
        // x.5 未満は切り捨て側へ
        assert_eq!(results_top_y(0, 0, 2, MainScale::new(1.2), none), 2); // 2.4 → 2
        // 高 DPI
        assert_eq!(results_top_y(100, 43, 4, MainScale::new(2.0), none), 151);
        // main が負座標のモニターにいる（マルチモニターで左/上に並べた配置）
        assert_eq!(
            results_top_y(-1080, 43, 4, MainScale::new(1.0), none),
            -1033
        );
    }

    /// 不可視枠は**両側から**差し引く（見た目の隙間を `window_gap` に一致させる）。
    ///
    /// **上辺 0 を前提にした片側だけの補正では通らない入力を含める。** 実測した機体は
    /// main 下 8 / results 上 0 だったが、その組だけを検査すると `results_top` を無視する
    /// 実装が緑のまま通る——**測った値がたまたま 0 である辺こそ、独立に効くことを示す**。
    #[test]
    fn results_top_y_subtracts_invisible_borders_on_both_sides() {
        let scale = MainScale::new(1.25);
        // 実測した機体（DPI 125%・main 下 8 / results 上 0）。外形の下端 542 に対し
        // 見える下端は 534 で、そこから gap 5 物理 px 下が results の外形上端になる。
        assert_eq!(
            results_top_y(
                478,
                64,
                4,
                scale,
                InvisibleBorders {
                    main_bottom: 8,
                    results_top: 0,
                }
            ),
            539
        );
        // results 側にだけ枠がある機体（main 側を 0 にしても results 側が効く）
        assert_eq!(
            results_top_y(
                478,
                64,
                4,
                scale,
                InvisibleBorders {
                    main_bottom: 0,
                    results_top: 6,
                }
            ),
            541
        );
        // 両側に枠がある機体
        assert_eq!(
            results_top_y(
                478,
                64,
                4,
                scale,
                InvisibleBorders {
                    main_bottom: 8,
                    results_top: 6,
                }
            ),
            533
        );
    }

    // ---- 中間省略（#870） --------------------------------------------------

    /// フェイク測定: ASCII 10px / 非 ASCII 20px + 固定部（接頭辞・接尾辞）30px。
    ///
    /// **実 galley を持ち込まずにアルゴリズムそのものを固定する**のがこの注入の狙いである。
    /// `…`（U+2026）も非 ASCII ＝ 20px として数えるので、「2 字消して `…` を 1 つ足す」段で
    /// 幅が増えも減りもしない——単調性の境界をちょうど踏む値になっている。
    fn fake_measure(candidate: &str) -> f32 {
        30.0 + candidate
            .chars()
            .map(|c| if c.is_ascii() { 10.0 } else { 20.0 })
            .sum::<f32>()
    }

    const DEEP_BASE: &str = "C:\\tmp\\snotra836\\snotra836-entry\\very-long-directory-name-for-truncation\\second-level-also-long\\third-level-segment";

    /// #870: 収まるパスは 1 文字も変えない。
    #[test]
    fn fit_middle_leaves_short_dir_untouched() {
        assert_eq!(
            fit_middle_by_measure("C:\\Toolbox\\ghost-launcher", 600.0, fake_measure),
            "C:\\Toolbox\\ghost-launcher"
        );
        // 縮めようがない長さ（n <= MIN_MIDDLE_KEEP）は幅に関係なく原文
        assert_eq!(fit_middle_by_measure("C:\\", 0.0, fake_measure), "C:\\");
        assert_eq!(fit_middle_by_measure("", 0.0, fake_measure), "");
    }

    /// #870: 省略しても先頭（ドライブ）と末尾（leaf）の両方が残る。
    /// egui 既定の**末尾**省略では leaf が消える——#870 の症状そのもの。
    #[test]
    fn fit_middle_keeps_head_and_tail() {
        let dir = format!("{DEEP_BASE}\\LEAF-IS-HERE");
        let out = fit_middle_by_measure(&dir, 600.0, fake_measure);
        assert!(out.starts_with("C:\\"), "先頭が残る: {out}");
        assert!(out.ends_with("LEAF-IS-HERE"), "leaf が残る: {out}");
        assert!(out.contains('…'), "中間が省略されている: {out}");
    }

    /// 返した候補は**必ず実測で収まっている**（`best` に収まった候補だけを記録する構造の核心）。
    /// 平均文字幅で 1 回割る近似では、ここが保証されず egui の末尾省略へ落ちる。
    #[test]
    fn fit_middle_result_actually_fits() {
        let dir = format!("{DEEP_BASE}\\LEAF-IS-HERE");
        for avail in [120.0_f32, 200.0, 333.0, 600.0, 900.0] {
            let out = fit_middle_by_measure(&dir, avail, fake_measure);
            assert!(
                fake_measure(&out) <= avail,
                "avail={avail} で収まる: {out} ({}px)",
                fake_measure(&out)
            );
        }
    }

    /// #870 の症状そのもの: 同じ親の下の 2 つの leaf が**相異なる表示**になる。
    /// 実測では第 3 階層と LEAF 到達のキャプチャが SHA256 で完全一致していた。
    #[test]
    fn fit_middle_distinguishes_sibling_dirs() {
        let a = fit_middle_by_measure(&format!("{DEEP_BASE}\\LEAF-IS-HERE"), 600.0, fake_measure);
        let b = fit_middle_by_measure(&format!("{DEEP_BASE}\\LEAF-ELSEWHERE"), 600.0, fake_measure);
        assert_ne!(a, b, "兄弟ディレクトリが同一表示にならない");
        // 親（第 3 階層）自身とも区別が付く
        let parent = fit_middle_by_measure(DEEP_BASE, 600.0, fake_measure);
        assert_ne!(a, parent);
        assert_ne!(b, parent);
    }

    /// **二分探索の正当性の根拠**: `MIN_MIDDLE_KEEP` 以上で幅が単調非減少であること。
    /// `truncate_middle_chars` は `max_chars < MIN_MIDDLE_KEEP` で原文を返す＝そこだけ幅が
    /// 跳ねるため、探索範囲を `[MIN_MIDDLE_KEEP, n-1]` に閉じる根拠でもある（`n` 自体は
    /// 第 1 段の `measure(dir) <= avail_px` が既に落としている）。
    #[test]
    fn truncate_middle_chars_width_is_monotonic_above_min_keep() {
        for dir in [
            &format!("{DEEP_BASE}\\LEAF-IS-HERE") as &str,
            "C:\\ユーザー\\ドキュメント\\プロジェクト\\成果物",
            "C:\\a\\bb\\ccc\\dddd\\eeeee",
        ] {
            let n = dir.chars().count();
            let mut prev = f32::NEG_INFINITY;
            for keep in MIN_MIDDLE_KEEP..=n {
                let w = fake_measure(&truncate_middle_chars(dir, keep));
                assert!(w >= prev, "keep={keep} で幅が減った: {w} < {prev} ({dir})");
                prev = w;
            }
        }
    }

    /// `MIN_MIDDLE_KEEP` 未満は原文（`…` を挟む余地が無い）。範囲外アクセスも起こさない
    /// ——release は `panic="abort"` ゆえ境界は落とせない。
    #[test]
    fn truncate_middle_chars_returns_source_below_min_keep() {
        for keep in 0..MIN_MIDDLE_KEEP {
            assert_eq!(truncate_middle_chars("C:\\abc\\def", keep), "C:\\abc\\def");
            assert_eq!(truncate_middle_chars("", keep), "");
        }
        // 文字数ちょうど・それ以上でも原文
        assert_eq!(truncate_middle_chars("abcde", 5), "abcde");
        assert_eq!(truncate_middle_chars("abcde", 99), "abcde");
    }

    /// CJK 混在でも**フォントの実寸に乗る**（測定を注入する設計の要点）。平均文字幅を
    /// Latin 想定で置く実装は CJK を過小評価して under-truncate する（#632 の方針を継承）。
    ///
    /// **leaf 全体が残るのは予算の半分に収まるときだけである**（head/tail 等分）。予算が
    /// 足りなければ leaf も途中から削れるが、**残るのは leaf の末尾**であって先頭ではない
    /// ——egui 既定の末尾省略（leaf の先頭だけが残る）と逆であり、兄弟ディレクトリを
    /// 区別できるのはこの向きゆえである。
    #[test]
    fn fit_middle_handles_cjk() {
        let dir = "C:\\ユーザー\\ドキュメント\\プロジェクト\\進行中\\最終成果物フォルダ";
        // 予算が足りるとき: leaf 全体が残る
        let wide = fit_middle_by_measure(dir, 360.0, fake_measure);
        assert!(fake_measure(&wide) <= 360.0, "収まる: {wide}");
        assert!(wide.contains('…'), "省略されている: {wide}");
        assert!(
            wide.ends_with("最終成果物フォルダ"),
            "leaf 全体が残る: {wide}"
        );
        // 予算が足りないとき: leaf の**末尾**が残る（先頭ではない）
        let narrow = fit_middle_by_measure(dir, 300.0, fake_measure);
        assert!(fake_measure(&narrow) <= 300.0, "収まる: {narrow}");
        let tail = narrow.rsplit('…').next().unwrap();
        assert!(!tail.is_empty(), "末尾側が空でない: {narrow}");
        assert!(dir.ends_with(tail), "残った末尾は dir の接尾辞: {narrow}");
    }

    /// 極端に狭い幅でも panic せず最短候補を返す（以降は egui の末尾省略へ委ねる）。
    ///
    /// **`fit_middle_by_measure` の doc が挙げる唯一の例外を、ここが固定している**——この
    /// 経路だけは返り値が予算を超える。それを測らないと「必ず収まる」という主張の carve-out が
    /// どのテストにも現れず、doc だけが例外を知っている状態になる。
    #[test]
    fn fit_middle_narrow_avail_falls_back_to_min_keep() {
        let dir = format!("{DEEP_BASE}\\LEAF-IS-HERE");
        let out = fit_middle_by_measure(&dir, 0.0, fake_measure);
        assert_eq!(out, truncate_middle_chars(&dir, MIN_MIDDLE_KEEP));
        assert_eq!(out.chars().count(), MIN_MIDDLE_KEEP);
        assert!(
            fake_measure(&out) > 0.0,
            "fallback だけは予算を超えうる（doc の唯一の例外）: {}px > 0.0",
            fake_measure(&out)
        );
    }

    #[test]
    fn frame_timer_reports_interval_from_previous_begin() {
        let base = Instant::now();
        let mut t = FrameTimer::default();
        assert_eq!(t.begin(base), None, "初回は比較元が無い");
        assert_eq!(
            t.begin(base + Duration::from_millis(50)),
            Some(Duration::from_millis(50)),
            "2 フレーム目は前回 begin からの間隔"
        );
        assert_eq!(
            t.begin(base + Duration::from_millis(70)),
            Some(Duration::from_millis(20)),
            "間隔は直前の begin 基準（初回基準ではない）"
        );
    }
}
