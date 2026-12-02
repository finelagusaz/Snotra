# 調査: issue #1582 検索 UI の余白と文字の位置の文法

## issue の要約

検索 UI（main / results）の色（#1578）と角丸（#1580）は規則になったが、余白と文字の位置は描画コードに個別のリテラルで書かれている。これを少数の規則（縦の線・間隔の段）から導き、規則の正本を 1 か所に置いて SPEC §11 から指す。受け入れ条件:

- main / results の余白と文字の位置が、規則から導いた値か、名前と理由を持つ定数で描かれる。同じ意味の値を 2 か所に別々のリテラルで書かない（トーストのボタンの間隔を含む）
- main と results の文字の列を揃えるか、揃えない理由を規則の側に書く
- 規則の正本は 1 か所にあり、SPEC §11 がそこを指す
- 変わる見た目は撮影して測る

範囲外: 色・角丸・設定画面・DESIGN.md。

### 人の裁定（AskUserQuestion・2026-12-02）

- 文字の列: 「揃える・全部導く」。results のアイコンなしの文字を main の文字の列（`bar_inset` を丸めた値 + 4）へ移す。アイコンありは、図形の左端を面の端の線（`bar_inset`）に置き、文字は図形の右端から決まった隙間の位置に置く。どちらも `bar_padding` に追従する
- トーストのボタン: 「規則から導く」。内側の余白を入力欄の `TextEdit` の margin に揃え、高さも入力欄から導く。見た目が変わる（撮影して測る）

## 現状の値（既定 `bar_padding = 28` → `bar_inset = 7`）

main（`src-tauri/src/egui_shell/view.rs`）

| 要素 | 値 | 出所 |
|---|---|---|
| バーの内側の余白（入力欄の枠の左右上下） | 7 | `Metrics::bar_inset`（`layout.rs`）を `search_input_ui` の `Frame::inner_margin(params.inset.round())` |
| 入力欄の `TextEdit` の margin | (4, 2) | `SEARCH_INPUT_MARGIN`（`view.rs:52`） |
| status 行の塗り | 行から左右と下へ 7 | `status_fill_rect`（`view.rs:212`） |
| status 行・トーストの本文の左端 | 11 | `bar_row_text_left`（`view.rs:223`）= 塗りの左端 + `SEARCH_INPUT_MARGIN.left` |
| トーストのボタン群の右端 | 右の縁 − 7 | `status_fill_rect(..).right()`（`view.rs:1148`） |
| トーストのボタンの幅 | 文字幅 + 16 | `draw_toast_button`（`view.rs:172`） |
| トーストのボタンの高さ | 22（`center_y ± 11`） | 同 `view.rs:174-175` |
| トーストのボタンの文字の左余白 | 8 | 同 `view.rs:192` |
| ボタンの間隔 | 8 | 同 `view.rs:177`（`*cursor_x -= w + 8.0`） |
| 本文の省略の境界 | 最後のボタンの左端（間隔 8 を戻す） | `view.rs:1188`（`(cursor_x + 8.0) - text_x`） |

results（`src-tauri/src/egui_shell/results_view.rs`）

| 要素 | 値 | 出所 |
|---|---|---|
| 選択とホバーの帯 | 左右の縁まで（余白 0） | `draw_result_row`（`rect` そのもの） |
| アイコン枠の中心 | 左端から 14 | `ICON_CENTER_X`（`results_view.rs:610`） |
| 代わりの図形 | 14 角（左端 7〜21） | `FALLBACK_GLYPH_SIZE`（`results_view.rs:608`） |
| アイコン | 16 角（左端 6〜22） | `draw_result_row` の `let icon_size = 16.0`（`results_view.rs:395`） |
| 文字の左端 | アイコンあり 28・なし 8 | `draw_result_row` の `slot`（`results_view.rs:391`） |
| 文字の右の限界 | 右の縁 − 8 | `results_view.rs:416` |
| 図形の角丸 | `nested_corner_radius(8, ICON_CENTER_X − FALLBACK_GLYPH_SIZE/2 = 7)` = 4 | `fallback_glyph_corner_radius`（`results_view.rs:615`） |

位置関係: results ウィンドウは main と同じ x に置かれる（`window_coordinator.rs` の `position_results_below_main` が `results.set_position(pos.x, top)`）。幅は同じ（未検証 → 敵対的調査で確かめる）。ゆえに main の「左の縁から 11」と results の「左の縁から 8」は同じ画面の列で比べられる。

偶然の一致: 代わりの図形の左端（7）は、既定で main の面の端の線（`bar_inset` 7）と一致する。アイコンありの文字の左端 28 は「図形の左端 7 + 図形 14 + 7」で、図形と文字の隙間も既定で `bar_inset` と一致する。

## 関連するファイル・シンボル

- `src-tauri/src/egui_shell/layout.rs`: `Metrics`（`bar_inset`）・`//!`「角丸の文法」・`nested_corner_radius`・`input_corner_radius`・`scrollbar_edge_inset`・`WINDOW_CORNER_RADIUS`・`RESULT_ROW_CORNER_RADIUS`
- `src-tauri/src/egui_shell/view.rs`: `SEARCH_INPUT_MARGIN`・`TEXT_EDIT_HINT_H_MARGIN`・`draw_toast_button`・`toast_button_corner_radius`・`status_fill_rect`・`bar_row_text_left`・toast 描画部（`view.rs:1127-1200` 付近）・`search_input_ui`（`Frame::inner_margin`）
- `src-tauri/src/egui_shell/results_view.rs`: `draw_result_row`・`results_list_ui`・`draw_icon_fallback`・`FALLBACK_GLYPH_SIZE`・`ICON_CENTER_X`・`fallback_glyph_corner_radius`・`styled_scroll_area`・results の `update`（`metrics.row_height` を渡している `results_view.rs:720`。`metrics` はここで手に入るので `bar_inset` も渡せる）
- `SPEC.md` §11（691 行〜）: 規範の箇条（角丸の箇条の隣に余白の箇条を足す）と as-built（status 行・トースト・結果行の記述が px 値を持つ）
- テスト: `view.rs` の `bar_row_text_starts_inside_the_status_fill`・`status_fill_is_inset_like_the_input_field`・`toast_button_corner_is_nested_in_the_window`、`results_view.rs` の `fallback_glyph_corner_is_nested_in_the_row_band`（`FALLBACK_GLYPH_SIZE` で図形を見分ける）・`kittest_row_text_stays_inside_the_row`・`list_frame_rects`

## 再利用できる既存のパターン

- 「角丸の文法」（`layout.rs` の `//!`）: 規則の箇条 + 当て方の表 + 導く関数（`nested_corner_radius` 等）+ SPEC §11 から指す。余白の文法も同じ形で、同じ `//!` の隣の節に置ける
- `status_fill_rect` / `bar_row_text_left`: 行の矩形と `bar_inset` から縦の線を導く純粋関数。単体テストで値を固定している
- `list_frame_rects`（results の kittest）: 1 フレーム分の描画図形を取り出して位置を断言できる

## 技術的な制約

- `bar_inset` は `f64`（`bar_padding / 4`）。入力欄の `Frame` は `round()` して `i8` の margin にする。同じ線に揃えるものは同じ丸めを通す（`status_fill_rect` が先例）
- `SEARCH_INPUT_MARGIN` は egui 0.37 の既定変更から守るための明示値で、hint の見積もり（`TEXT_EDIT_HINT_H_MARGIN`）がこれに依存する。値を変えない
- results の行の描画は `draw_result_row(.., row_h)` で `bar_inset` を受け取っていない。`results_list_ui` → `draw_result_row` へ引数を足す（テストの呼び出し `measure_content_height`・`list_frame_rects` 等も直す）
- スクロールバーは floating（`floating_allocated_width` 0）で、行の上に重なる。右の縁から 3〜13（幅いっぱい時）。文字の右の限界を右の縁 − 11 にしても、幅いっぱいのつまみとは 2px 重なる（今の − 8 では 5px）。休止中の幅（`floating_width` 2）なら重ならない
- `fallback_glyph_corner_radius` は `ICON_CENTER_X − FALLBACK_GLYPH_SIZE/2` を余白にしている。図形の左端を `bar_inset` に置けば、余白は `bar_inset` になり、角丸は `input_corner_radius` と同じ値になる
- トーストのボタンの高さを入力欄の高さ（`bar_height − 2·bar_inset`、既定 29）にすると、ボタンの上下はトースト行（高さ `bar_height`）の上下から `bar_inset` の位置になる。バー行の入力欄と同じ横の線である

## 敵対的調査（3b）の所見と採否

全文は `workspace/adversarial-1582.txt`。

壊せた項目:

1. スクロールバーは休止中「細い」のではなく透明（egui 0.37 `ScrollStyle::floating()` の `dormant_*_opacity` = 0）。見えるのはスクロール中・ホバー中だけ — **採る**。受容する残余の書き方を直す（重なりが見えるのはつまみが出ている間だけ）
2. 実アイコンの分岐（`Some(tex)`・16 角）を測るテストが無い。既存の kittest は `icons` を空で渡す — **採る**。計画に、テクスチャを `load_texture` で作って実アイコンの矩形（既定 6〜22）を測る kittest を足す。位置は純粋関数（`layout`）でも固定する
3. status 行の塗り（上 0・下 `bar_inset`）とトーストのボタン（中央に置くと上下 `bar_inset`）は横の線の規則が違う — **採る（事実として）**。裁定（高さを入力欄から導く）に従い、ボタンはバー行の入力欄と同じく行の上下から面の余白の位置に置く。下端は status 行の塗りの下端と一致し、上端は一致しない。これを文法の節に書く
4. `bar_inset` が小数のとき、ボタンの高さの丸めが未定 — **採る**。`bar_height − 2·surface_inset`（丸めた値）で導く。既存の `field_height`（`view.rs` の `bar_height - 2*inset`。丸めない）と `Frame` の丸めた余白の食い違い（`bar_padding` 30 で 1px あふれる）は既存の不具合で、この issue の範囲外として PR 本文に残す
5. 面の余白 0（`bar_padding` ≤ 1）でアイコンが x = −1 から始まり、文字と 1px 重なる — **採る**。受容する残余として文法の節に書く（既定の見た目を守るため、アイコン枠を 14 のまま、16 角のテクスチャは 1px ずつはみ出す）

壊せなかった項目: results は main と同じ x・同じ論理幅（`window_coordinator.rs` の `position_results_below_main`・`read_window_width`）、行の矩形は x = 0 から（外側の余白なし）、main の文字の列 11（余白 7 + 枠線 1 + 内側 3）、既定の値（図形 7〜21・アイコン 6〜22・文字 28）、`metrics` が results の `update` で手に入ること、呼び出し元（`draw_result_row` は 1 件、`results_list_ui` は本番 1 件とテスト 4 件）、トーストのボタンの値。

実機の設定（`%APPDATA%\Snotra\config.toml`）: `bar_padding` 28・`font_size` 15・`show_icons` true・DPI 100%。前提と一致する。

⚠️ の扱い:

- 別 DPI での左の縁の揃い — 撮影は 100% だけで行える。異なる DPI のモニターにまたがる配置は既存の未実測として残す（この変更は論理 px の線だけを変え、ウィンドウの配置を変えない）
- `bar_padding` 0 でボタンの文字がボタンの高さ（= `font_size`）を超えうる — 単体テストで `button_size` の galley の高さと比べず、受容する残余として書く（面の余白 0 の設定全体の窮屈さと同じ）
- SPEC §11 の px の写し — 計画の Phase 4 で `SPEC.md` を grep して全件直す

## 未解決の疑問

いずれも解消した（決定は `workspace/plan.md`）。

- results ウィンドウの幅は main と同じか → 同じ論理幅（3b で壊せなかった）
- スクロールバーと文字の右端の重なり → 右の列は左と対称（文字の線）。重なり 2px はつまみが見える間だけで、受容する残余
- 本文の省略の境界 → ボタン群の左端 − 面の余白（面と面の間隔と同じ規則）
- `bar_padding` の極端な値 → 面の余白 0 でアイコンが 1px 窓の外へ出て文字と 1px 重なる。受容する残余
