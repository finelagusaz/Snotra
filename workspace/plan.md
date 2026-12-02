# 計画: issue #1582 検索 UI の余白と文字の位置の文法

## 目的と受け入れ条件

検索 UI（main / results）の余白と文字の位置を、`layout.rs` の `//!` に置く「余白と文字の位置の文法」の規則から導く。色（#1578）・角丸（#1580）と同じ形で、正本を 1 か所に置き、SPEC §11 から指す。

受け入れ条件（テストできる形）:

1. `view.rs` / `results_view.rs`（テストを除く）の余白・文字の位置・トーストのボタンの寸法が、`layout.rs` の導出関数か、名前と理由を持つ定数で描かれる。手書きの px リテラル（`16.0` / `11.0` / `8.0` / `28.0` / アイコンの `16.0`）が描画コードから消える。トーストのボタンの間隔は 1 つの名前で表し、省略の境界はボタン群の左端から導く（間隔を「戻す」計算をしない）
2. main と results の文字の列を揃える: アイコンなしの results の文字の左端 = main の文字の列（`面の余白 + 文字の余白`。既定 11）
3. アイコンありの results: アイコン枠（14 角）の左端を面の線（`面の余白`）に置き、文字の左端を `アイコン枠の右端 + 面の余白` に置く。既定（`bar_padding` 28）では、アイコン枠の中心 14・文字の左端 28 で、今と 1px も変わらない
4. トーストのボタン: 高さ = 入力欄の高さ（`bar_height − 2·面の余白`。面の余白は丸めた値。既定 29）で、上下はトースト行の上下から `面の余白` の線（バー行の入力欄と同じ置き方。下端は status 行の塗りの下端と一致し、上端は一致しない）。左右の内側の余白 = 文字の余白（4）。ボタンの間隔 = 面の余白。本文の省略の境界 = ボタン群の左端 − 面の余白
5. 規則の正本は `layout.rs` の `//!`「余白と文字の位置の文法」で、SPEC §11 の規範の箇条がそこを指す。SPEC §11 の as-built（status 行・トースト・結果行）の px 値を新しい値に合わせる
6. 見た目の変化（results の文字 8 → 11・右の限界 8 → 11・トーストのボタン）を、変更前後で撮影して測る

## 文法（実装する規則の中身）

**間隔の段**は 2 つ:

- **面の余白**（surface inset）= `bar_inset` を整数 px へ丸めた値（`layout::surface_inset`。既定 7）。ウィンドウの縁から面までの距離、面と面の間隔、アイコンと文字の間隔
- **文字の余白**（text inset）= 4（`layout::TEXT_INSET`）。面の端から、その面に置く文字までの距離。`TextEdit` の左右の margin と同じ値で、`view.rs` の `SEARCH_INPUT_MARGIN` はこの定数から作る（縦の 2 は `TextEdit` 固有の値として `view.rs` に残す）

**縦の線**（左右対称。右は右の縁から同じ距離）:

| 線 | 位置（既定） | 置くもの |
|---|---|---|
| 縁 | 0 | results の選択・ホバーの帯 |
| 面の線 | 面の余白（7） | 入力欄の枠・status 行の塗り・トーストのボタン群の右端・results のアイコン枠の左端 |
| 文字の線 | 面の余白 + 文字の余白（11） | 入力欄・status 行・トーストの本文の左端、アイコンなしの results の文字の左端、results の文字の右の限界（右から） |
| アイコンの後の文字の線 | 面の余白 + アイコン枠 + 面の余白（28） | アイコンありの results の文字の左端 |

main と results は同じ x・同じ幅に置かれる（`window_coordinator.rs` の `position_results_below_main`）ので、上下の 2 つのウィンドウで文字の線が揃う。

固定 px として残すもの（SPEC §11 が許す「余白・アイコン枠・境界線の太さ」）: `TEXT_INSET`（4）・`ICON_FRAME_SIZE`（14）・アイコンのテクスチャの大きさ（16。正本は既存の `src-tauri/src/icon.rs` の `ICON_SIZE`——抽出するテクスチャの一辺。`pub(crate)` にして results から読む。`layout` に写しを置かない。アイコン枠より 1px ずつはみ出す——テクスチャを 14 へ縮めると補間でぼやけるため。今と同じ）・`TextEdit` の縦の margin（2）・枠線の太さ（1。トーストのボタンの枠線も `view.rs` の `SEARCH_INPUT_STROKE_WIDTH` を読む）。

トーストのボタンの縦の置き方: トースト行を、バー行と同じく「行の上下から面の余白」の線で置く（裁定「高さを入力欄から導く」の帰結）。トースト行はバー行の直下にあるので、入力欄の下端からボタンの上端までは 14（バーの下の余白 7 + トースト行の上の余白 7）になり、status 行の塗りの上の隙間（7）の 2 倍である。下端は status 行の塗りの下端と揃う。この差は文法の節に書き、撮影で見せて PR で確かめてもらう。

受容する残余:

- `bar_padding` が 0〜1 だと面の余白が 0 になる。トーストのボタンどうしが接し、ボタンの高さが行の高さ（= `font_size`）と等しくなり、ボタンの文字がボタンの高さを超えうる。アイコン（16 角）は x = −1 から始まって 1px 窓の外へ出て、文字（14）と 1px 重なる。入力欄もウィンドウの縁に接する設定であり、文法どおりの帰結として受け入れる
- results の文字の右の限界（右の縁 − 11）は、ホバー中の幅いっぱいのスクロールバーのつまみ（右の縁から 3〜13）と 2px 重なる（今は 5px）。スクロールバーは floating で行の幅を減らさず、休止中は透明（egui 0.37 `ScrollStyle::floating()`）なので、重なりが見えるのはつまみが出ている間だけである。スクロールバーの形は変えない
## 変更するファイル

- `src-tauri/src/egui_shell/layout.rs`
  - `//!` に節「余白と文字の位置の文法」を足す（間隔の段・縦の線の表・固定 px の理由・main と results を揃える理由・受容する残余）。「角丸の文法」の表のうち、代わりの図形の余白（「帯の左端から 7」→「面の余白」）とトーストのボタンの行を新しい導出に合わせる
  - 追加: `surface_inset(bar_inset: f64) -> f64`・`pub const TEXT_INSET: f64`（4）・`text_column(bar_inset: f64) -> f64`・`pub const ICON_FRAME_SIZE: f64`（14）・`icon_frame_center_x(bar_inset: f64) -> f64`・`result_text_left(bar_inset: f64, show_icons: bool) -> f64`・`field_height(bar_height: f64, bar_inset: f64) -> f64`（入力欄の中身の高さ = `bar_height − 2·surface_inset`。下限 1 は今の `view.rs` の `.max(1.0)` を引き継ぐ。入力欄とトーストのボタンが同じ関数を呼ぶ）
  - `input_corner_radius` の丸め（`bar_inset.round()`）を `surface_inset` 経由にする
  - 偽になる散文とテストを直す: `Metrics::bar_inset` の doc（「高さ `bar_height - 2*bar_inset`」→ `field_height` を指す）、テスト `bar_inset_leaves_symmetric_room_for_field` とその doc（「bar_height - 2*inset」。`field_height` で測る形へ）
  - 単体テスト（下の「テスト方針」）
- `src-tauri/src/egui_shell/view.rs`
  - `SEARCH_INPUT_MARGIN` を `layout::TEXT_INSET` から作る（値は `(4, 2)` のまま）
  - `search_input_ui` の `Frame::inner_margin(params.inset.round() as i8)` を `layout::surface_inset` 経由にする。あわせて、バーの描画部の `inset` と `field_height`（`bar_height − 2·inset`。今は丸めない `bar_inset` で引く）を `surface_inset` と `layout::field_height` から導き、バー描画部のコメント（「`bar_height - 2*inset` に固定する」）を直す。今は `bar_inset` が小数（`bar_padding` 30 → 7.5）だと `Frame` の余白 8 と中身の高さ `bar_height − 15` が食い違い、バーが 1px あふれ、トーストのボタンの高さ（丸めた値で導く）とも 1px ずれる。既定（7）は変わらない。kittest の `params` を組む箇所（`field_height` を同じ式で書いている）も同じ導出へ直す
  - `status_fill_rect`・`bar_row_text_left` を `layout::surface_inset` / `layout::text_column` から導く（値は変わらない）
  - `draw_toast_button`: 幅 = 文字幅 + 2·`TEXT_INSET`、高さ = `layout::field_height`（入力欄と同じ関数）、文字の左 = ボタンの左 + `TEXT_INSET`、枠線の太さ = `SEARCH_INPUT_STROKE_WIDTH`。ボタンの矩形を返し、`cursor_x` の進め方（間隔 = 面の余白）を 1 か所に置く。doc（「文字幅 + 16」等の記述があれば）と `toast_button_corner_radius` の doc（`view.rs:195-202` 付近）を新しい置き方に合わせる
  - トーストの描画部: 省略の境界をボタン群の左端 − 面の余白から導く（`+ 8.0` と、コメント「間隔の 8.0 を戻して境界にする」を消す）。`draw_toast_button` に `Metrics`（または高さ・面の余白）を渡す
  - テスト: `bar_row_text_starts_inside_the_status_fill` を維持（11）・トーストのボタンの幾何のテストを足す・`SEARCH_INPUT_MARGIN.left == layout::TEXT_INSET` を縛るテストを足す（`TEXT_INSET as i8` は小数を黙って切り捨てるため）
- `src-tauri/src/icon.rs`: `ICON_SIZE` を `pub(crate)` にし、doc に「results の行がこの一辺でテクスチャを描く」ことを足す
- `src-tauri/src/egui_shell/results_view.rs`
  - `draw_result_row` / `results_list_ui` に `bar_inset: f64` を足し、`slot`・`ICON_CENTER_X`・`icon_size`・右の限界 `8.0` を `layout` の導出へ置き換える。`ICON_CENTER_X` を消し、`FALLBACK_GLYPH_SIZE` を `layout::ICON_FRAME_SIZE` に置き換える
  - `draw_icon_fallback`・`fallback_glyph_corner_radius` を `bar_inset` から導く（余白 = 面の余白。既定で角丸 4 のまま）
  - results の `update` から `metrics.bar_inset` を渡す。テストの呼び出し（`measure_content_height`・`list_frame_rects`・`kittest_*` ほか、呼び出し元の全件）を直す
  - アイコンの描画は `crate::icon::ICON_SIZE` を読む（`let icon_size = 16.0` を消す）
  - doc とコメントの px 値を直す: `draw_result_row` の doc（「左端 8px 寄せ」）、アイコンの描画部のコメント（「左 28px slot」）、`FALLBACK_GLYPH_SIZE`・`ICON_CENTER_X` の doc、`fallback_glyph_corner_radius` の doc（「帯の左端から図形の左端まで（既定 7）」）
  - `fallback_glyph_corner_is_nested_in_the_row_band` が図形を `FALLBACK_GLYPH_SIZE`（f32）の大きさで見分けている箇所を `ICON_FRAME_SIZE`（f64）へ型をそろえて直す
  - テスト: 文字の左端（アイコンあり 28 / なし 11）とアイコン枠の位置を kittest で測る。`fallback_glyph_corner_is_nested_in_the_row_band` を新しい定数に合わせる
- `SPEC.md` §11
  - 規範: 角丸の箇条の隣に「余白と文字の位置は 2 つの段と縦の線から導き、値を個別に決めない。正本は `layout.rs` の `//!`「余白と文字の位置の文法」」の箇条を足す
  - as-built: 「updater トーストは塗りの面を持たないが…」の箇条（ボタンの高さ・内側の余白・間隔・省略の境界）、「検索結果は 2 行表示」の下位の箇条（文字の左端が main の文字の列に揃うこと・アイコン枠と文字の位置。「代わりの図形（14px 角）」の箇条の角丸の余白の言い方）を直す。「status 行」の箇条の「入力欄の左の内側余白 4px」は値が変わらないので、文法の語（文字の余白）へ寄せるだけにする。px の写しは `grep -n "px" SPEC.md` の §11 の範囲（「## 11. ビジュアル」〜「## 12.」）で全件を見る（調べた時点で触る候補は status 行・トースト・結果行の 3 箇条）
- `docs/glossary.md`: 「面の余白・文字の余白・縦の線（余白と文字の位置の文法）」の行を足す（`SPEC.md` と `layout.rs` の 2 ファイルに書くため）

## 実装の順序

1. `layout.rs` に定数と導出関数を足し、単体テストを書く（Red → Green）
2. `view.rs` を導出へ置き換える（status・入力欄は値不変、トーストは変わる）
3. `results_view.rs` を導出へ置き換え、`bar_inset` を引き回す
4. `//!` の文法の節・「角丸の文法」の表・doc コメント
5. `SPEC.md` §11 と `docs/glossary.md`
6. 検証（カテゴリ A・D）と撮影

## 不変条件と異常系

- 既定（`font_size` 15・`bar_padding` 28）で、入力欄・status 行・トーストの本文の位置、アイコンありの results のアイコンと文字の位置は変わらない
- 同じ線に揃えるものは同じ丸め（`surface_inset`）を通る。`bar_padding` 10（`bar_inset` 2.5 → 3）で、入力欄の枠・status 行の塗り・アイコン枠の左端が同じ x にある
- トーストのボタンは行の中に収まる（高さ ≤ `toast_height`、`bar_padding` 0 で等しい）
- 本文の省略の境界が文字の線より左になっても、可用幅は 0 で止まる（`.max(0.0)` を残す）
- 行ピッチ・ウィンドウ高（`kittest_row_pitch_equals_row_height` など）は変わらない

## テスト方針と検証コマンド

- `layout.rs` 単体テスト:
  - 既定（`bar_inset` 7）: `text_column` 11・`icon_frame_center_x` 14・`result_text_left(.., true)` 28・`result_text_left(.., false)` 11・`field_height(43, 7)` 29
  - 境界: `bar_padding` 0（面の余白 0・ボタンの高さ = 行の高さ）、2（0.5 → 1）、10（2.5 → 3）、30（7.5 → 8。入力欄の中身の高さとボタンの高さがどちらも `bar_height − 16` で一致する）、100（25）
  - `result_text_left(.., false) == text_column`（揃いの不変条件を式で縛る）
- `view.rs`: トーストのボタンの矩形（高さ・右端・間隔）と省略の境界を、純粋な部分を関数へ出して単体で測る
- `results_view.rs` kittest: 1 フレームの描画図形から、文字の左端（アイコンあり 28・なし 11）・代わりの図形の左端（7）を測る。`bar_inset` を 2.5 にしたとき図形の左端が 3 になること。**実アイコンの分岐**（`Some(tex)`）も測る: `ctx.load_texture` で作ったテクスチャを `icons` の map に入れ、画像の図形の矩形が既定で x 6〜22 にあること（既存の kittest は `icons` を空で渡し、この分岐を描かない・3b の所見）
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A（fmt・clippy・test・`cargo doc`）、`npm run governance:check`、カテゴリ D（撮影: `scripts/lib/SnotraSmoke.psm1` の `Get-SnotraWindowCapture` で、変更前後の main（status 行・`SNOTRA_EGUI_FAKE_UPDATE` のトースト）と results（`show_icons` あり・なし）を撮り、文字の左端・ボタンの寸法を画素で測る）

## SPEC.md・関連文書の更新

- `SPEC.md` §11: 要（上記）。挙動（見た目）を変えるので仕様変更に当たる
- `docs/glossary.md`: 要
- `docs/architecture.md`・`src-tauri/CLAUDE.md`: 不要（ファイルの追加・削除なし。横断パターンは §11 と `layout.rs` が持つ）

## 新しく導入する用語

- **面の余白**（surface inset）・**文字の余白**（text inset）: (B)（このリポジトリで名付ける概念）。初出の `layout.rs` の `//!` で括弧に原語を添える。`SPEC.md` にも書くので `docs/glossary.md` に足す
- **縦の線**（vertical line・揃える列）: (B)。同上
- **アイコン枠**: 既存（`results_view.rs` の `ICON_CENTER_X` の doc・SPEC §11「アイコン枠」）。足さない

## 作業項目

### Phase 1 — 規則の導出（layout.rs）

- [x] `surface_inset`・`TEXT_INSET`・`text_column`・`ICON_FRAME_SIZE`・`icon_frame_center_x`・`result_text_left`・`field_height` を足し、単体テスト（既定と境界）を先に書く
- [x] `input_corner_radius` の丸めを `surface_inset` 経由にする

### Phase 2 — main（view.rs）

- [x] `SEARCH_INPUT_MARGIN`・入力欄の `Frame`・バーの `inset` と `field_height`・`status_fill_rect`・`bar_row_text_left` を導出へ置き換える（既定で値不変をテストで確かめる）
- [x] `draw_toast_button` とトーストの描画部を導出へ置き換え、省略の境界の `+ 8.0` を消す。トーストのボタンの幾何のテストを足す

### Phase 3 — results（results_view.rs）

- [x] `icon.rs` の `ICON_SIZE` を `pub(crate)` にし、`bar_inset` を `results_list_ui` → `draw_result_row` へ引き回し、呼び出し元（テストを含む全件）を直す
- [x] `slot`・`ICON_CENTER_X`・アイコンの `16.0`・右の限界 `8.0`・`FALLBACK_GLYPH_SIZE` を導出へ置き換える。kittest で文字の左端・代わりの図形・実アイコン（`load_texture`）の位置を測る

### Phase 4 — 文書

- [x] `layout.rs` の `//!` に「余白と文字の位置の文法」を書き、「角丸の文法」の表と、触った関数の doc・コメントの px 値を直す
- [x] `SPEC.md` §11 の規範の箇条と as-built、`docs/glossary.md` を直す

### Phase 5 — 検証

- [x] カテゴリ A と `npm run governance:check` を通す
- [x] 変更前後を撮影し、results の文字の左端（アイコンなし 8 → 11・アイコンあり 28 のまま）・トーストのボタンの寸法を画素で測る

### 実行記録

- 撮影（2026-12-02・DPI 100%・既定 `font_size` 15 / `bar_padding` 28。変更前は `origin/main` 446939f4 を別 target でビルド。画像の x は論理 px + 左の枠 1）: results の文字の左端（アイコンなし）9 → 12（論理 8 → 11）で、main の入力欄・トースト本文の文字の左端 12 と一致。アイコンありの results の文字 29 → 29・main の文字 12 → 12（不変）。トーストのボタンの枠の行 55..76 → 51..79（高さ 22 → 29）、ボタンの間隔 8 → 7、右端の列 593 → 593（不変）。results の文字の右端のインク 583 → 580（アイコンなし。中間省略の粒度があるので目安）

- ラウンド 1（アンカー 3f620ba2）: ツール green（A・E・F。D はコマンドを持たず、撮影は上の行）。委譲レビュー: High 1・Medium 1・Low 3・⚠️ 5。直した 4（H1 用語集の見出し語／M1 トーストの並べ方を `toast_layout` へ出して間隔と省略の境界を縛り、doc の偽の一文を真にした／変異 5 の検知器として `row_text_right_limit_mirrors_the_text_column`／L1 `TEST_BAR_INSET` の挿入位置）。残した 2（L2・L3: 言い回しと精度だけで、読み手の行動を変えない）。変異 8 件中 6 件を検知し、生存 2 件（5: 文字の右の限界、7: ボタンの間隔）には上の 2 本の検知器を足した。実地の確かめ: 該当なし（差分は複製で打てる手順・コマンドを述べない。egui の `ScrollStyle::floating()` の値は委譲先がソースで照合して一致）
- ラウンド 2（アンカー 897514d8）: ツール green（A・E・F の 11 コマンドすべて exit 0）。委譲レビュー: 前回の指摘はすべて解消。新しい指摘は Medium 1・Low 1・⚠️ 2。直した 2（M1' ボタンと矩形の対応——`toast_layout` が（ボタン, 矩形）の組を返して `zip` を無くし、並び順を `toast_buttons` へ出して縛った／L4 不要になった `#[allow(clippy::too_many_arguments)]`）。残した ⚠️ 2（毎フレームの小さな Vec・`row.height()` への依存。どちらも挙動を変えない）。変異 5 件のうち 5・7・9 を検知、生存 10・11（ボタンと矩形の対応のずれ）には上の 2 つの直しで検知器を置いた。実地の確かめ: 該当なし
- ラウンド 3（アンカー ff095ac4）: ツール green（11 コマンドすべて exit 0）。委譲レビュー: 前回の指摘（M1'・L4）は解消、新しい指摘 0・⚠️ 3（どれも挙動を変えない）。変異 R310〜R313 を検知、R314（action → ラベルの `match` の取り違え）は生存——#1582 より前から検知器の無い経路で、2 本の腕は目で確かめられるので残す。実地の確かめ: 該当なし
- 軸の違うレビュー `/code-review high feat/search-ui-spacing-grammar`（3c の条件 (1): ラウンド 1 の L2・L3 を主の裁定で残した）: 4 件、直した 0、残した 4（R314 と同じ検知器の欠け〔pre_existing〕／「2px 重なる」は既定でだけ真〔精度〕／`toast_layout` が `row.height()` に依存〔今の挙動は同じ〕／「縦（横の線）」の言い回し）。どれも挙動を変えない

## 未確定（実装前に潰す）

- [x] （裁定）main と results の文字の列を揃えるか — AskUserQuestion「main と results の文字の列を揃えますか？」→「揃える・全部導く」（アイコンなしの文字を main の列へ、アイコン枠の左端を面の線へ、どちらも `bar_padding` に追従）
- [x] （裁定）トーストのボタンをどう扱うか — AskUserQuestion「トーストのボタン（高さ 22・左右の内側余白 8・間隔 8）をどう扱いますか？」→「規則から導く」（内側の余白を `TextEdit` の margin に、高さを入力欄に揃える。見た目が変わる）

## 承認

- [x] 承認済み — 2026-12-02 / 問い: "この計画を承認してよろしいですか？" / 回答: "承認して実装へ"

## セルフレビュー

- リスク: 高（`layout.rs` に `view.rs`・`results_view.rs` から使う導出関数の群を新設する＝複数モジュール間のインターフェース。「同じ意味の値を 2 か所に書かない」が描画コード全体への網羅性の要件）
- plan-review: 独立レビュー1体（Step 2。人の裁定が前提にあるので Step 2b ではなく Step 2）
- エージェント数: 1（plan-review）+ 3b の 1
- 要対処: 5a の自己照合で 3 件を反映（`bar_inset.round()` の重複 3 箇所——`layout.rs` の `input_corner_radius`・`view.rs` の `status_fill_rect`・`search_input_ui` の `Frame`——を `surface_inset` へ集める／SPEC §11 の写しの所在を 3 箇条に特定／3b の所見 5 件）
- 未検証: DPI 125% 以上での撮影（環境が 100% のみ）
- check スキル: /dry-check の観点を計画段階で手で当てた（丸めの重複を上記のとおり集約。`/dry-check` 自体は実装の差分で `/implement` が走らせる）。/symmetric-check・/state-check・/persistence-check は該当なし（対称ペア・UI モード・永続形式を触らない）
- plan-review 結果（`workspace/plan-review-spacing.md`）: 要対処 2 件を一次資料で再照合して採った（`field_height` が丸めない `bar_inset` のまま——`view.rs` のバー描画部と kittest で確認、作業項目へ取り込んだ／`ICON_SIZE` の二重定義——`src-tauri/src/icon.rs` の `const ICON_SIZE: i32 = 16` を確認、`layout::ICON_SIZE` の新設をやめて既存を読む）。軽微 4 件も採った（トーストのボタンの枠線 → `SEARCH_INPUT_STROKE_WIDTH`／ボタンの上の隙間 14 を文法の節に明記し撮影で確かめる／`TEXT_INSET` と `SEARCH_INPUT_MARGIN.left` の一致テスト／偽になる doc・コメントを変更ファイルの節に列挙）
- plan-review 再照合（同ファイル「## 再照合」）: 要対処 0。軽微 2 件を採った（入力欄の中身の高さとボタンの高さを 1 つの純粋関数 `layout::field_height` にまとめ、bar_padding 30 の境界を単体テストで測れるようにした／`Metrics::bar_inset` の doc・バー描画部のコメント・`bar_inset_leaves_symmetric_room_for_field` を変更ファイルの節に足した。`2*inset` の写しは repo 全体の grep で `layout.rs` 2 件・`view.rs` 1 件だけ）
- 散文の全件列挙: 語 8 / 総件数 100 行 / ★未掲載 1（計画へ足した 0。`SPEC.md` §11 の「固定 px を書いてよいのは余白・アイコン枠・境界線の太さだけ」は変更後も真） / ☆行未掲載 0（計画へ足した 0）
