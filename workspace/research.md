# 調査: #1580 検索 UI の角丸の文法を決める

## issue の要約

検索 UI（main / results）の角丸には、#1578 の色の規則に当たる規則が無い。issue は次の 2 つの規則を提案している。

1. ウィンドウの縁に触れるものは、ウィンドウと同心にする
2. 縁に触れずに浮いている細いものは、ピルにする

受け入れ条件:

- 角丸はどれも規則から導いた値で描かれ、egui の既定値も手書きのリテラルも残らない（スクロールバーを含む）
- 規則の正本は 1 か所にあり、SPEC §11 がそこを指す
- スクロールバーの角丸を kittest で固定する

## 人の裁定（issue に無いもの）

- 2026-12-02、AskUserQuestion で次を問うた。「results のスクロールバーは今、ウィンドウの右・上・下の縁に貼り付いているため、ピルの端がウィンドウの角丸に削られています。どう直しますか？」
  - 回答は「縁から離して浮かせる (Recommended)」だった。帯を避ける案（行の帯の右端をバーの手前で止める）は選ばれていない
- 開発版（main 0f1a73ac と同じ木）を撮影して確かめるよう、ユーザーから求められた（「今の開発バージョンで確認してほしい」）

## issue の前提の訂正（実測）

issue には、スクロールバーが「egui 既定の 6 になる」と書いた。これは、渡している値としては正しいが、見た目としては誤りである。

- egui 0.37 の `containers/scroll_area.rs` は、つまみとトラックを `visuals.corner_radius`（`widgets.{inactive,hovered,active}.corner_radius`）で描く。既定値は 6 である（`style.rs` の `Widgets` の既定）
- epaint 0.37 は、角丸の半径を矩形の短辺の半分までに切り詰める（`tessellator.rs` の `path::rounded_rectangle` のコメント「already clamped to half the rect size by `RoundedRect`」）
- 製品は `ScrollStyle::floating`（egui の既定）を使い、style を上書きしていない（`git grep ScrollStyle` で確かめた。上書きはテストだけ）。floating の幅は 2px（`floating_width`）から 10px（`bar_width`）までである。したがって、見えている半径は 1〜5 で、**すでにどの幅でもピル**である
- 開発版の撮影（`scratchpad/shots/sol-hover*.png`・Solarized・つまみの上にポインタ）で見えた崩れは、ピルが縁に触れていることから来ている
  - トラックは右端・上端・下端に余白 0 で貼り付いている（`bar_outer_margin` が 0、`scroll_bar_rect` が未指定で `inner_rect` 全体）
  - つまみの上端の半円は、DWM の角（8px）に右肩を削られ、左右で形が違って見える。トラックの下端も同じである
  - トラックは行の帯の上に重なる。帯の右端の角丸も覆う（ユーザーは避けない案を選んだ）

## 関連するファイル・シンボル

- `src-tauri/src/egui_shell/layout.rs`
  - `WINDOW_CORNER_RADIUS`（8.0）: DWM の値
  - `RESULT_ROW_CORNER_RADIUS`（= `WINDOW_CORNER_RADIUS`）: 行の帯。#1578 で足した
  - `input_corner_radius(bar_inset) -> u8`: `max(8 − round(inset), 4)`。同心に、錯視の補正としての下限（外側の半分）を加えたもの。status 行もこれを使う
- `src-tauri/src/egui_shell/view.rs`
  - `search_input_frame`: 入力欄の枠。`input_corner_radius` を使う
  - status 行の塗り（`input_corner_radius(metrics.bar_inset)`）
  - `draw_toast_button`: `rect_stroke(rect, 4.0, …)`（リテラル）。ボタンは高さ 22、右端はウィンドウの右端から 8（`cursor_x = rect.right() - 8.0`）。トースト行には塗りの面が無く、ボタンはウィンドウの地の上に直接置かれる
- `src-tauri/src/egui_shell/results_view.rs`
  - `draw_result_row`: 選択とホバーの帯（`RESULT_ROW_CORNER_RADIUS`）
  - `draw_icon_fallback`: `rect_filled(r, 2.0, col)`（リテラル）。14×14 の正方形で、中心は `rect.left() + 14`。つまり帯の左端から 7 の位置にある
  - `results_list_ui`: `ui.scope(|ui| { apply_scrollbar_visuals(ui, scrollbar); ScrollArea::vertical().show(...) })`
  - `apply_scrollbar_visuals`: 色だけを書いている。角丸・幅・余白は egui の既定のまま
  - テスト `scrollbar_fills` / `scrollbar_is_painted_with_theme_colors`: つまみとトラックの色を、2 つの様式 × 3 状態で見る。形は見ていない
- `SPEC.md` §11 as-built: 708 行（入力欄の角丸）・710 行（status 行）・714 行（行の帯）。スクロールバーの形の記述は無い
- egui の API: `ScrollArea::scroll_bar_rect(Rect)`。軸の方向の範囲（縦のバーなら y の範囲）を指定する。軸と交わる方向の位置は `outer_rect.max.x − bar_outer_margin × show_factor` で決まる（`scroll_area.rs` 1424〜1440 行）

## 再利用できる既存のパターン

- `input_corner_radius` の式（`外側 − 余白`、下限は外側の半分）は、「入れ子の角丸」の一般形になる。行の帯は余白 0 の場合（8 − 0 = 8）である
- スクロールバーへの書き込みは、`ui.scope` の内側に閉じる（#1578 の `apply_scrollbar_visuals`）
- kittest でスクロールバーの塗りを拾う手法（`scrollbar_fills` が `Shape::Rect` を集める）は、形（`rect`・`corner_radius`）の検査にもそのまま使える

## 技術的な制約・導出

- **ピルと同心は両立する。** つまみの幅を w、縁からの余白を m とすると、ピルの半円の中心は縁から m + w/2 の位置にある。これがウィンドウの角の中心（縁から 8）と一致するのは m = 8 − w/2 のときで、既定の w = 10 なら **m = 3** になる。このとき半円（半径 5）はウィンドウの角（半径 8）と同心で、角でも余白が辺と同じ 3 になる。規則 1 と規則 2 は、このときぶつからない
- 余白は `bar_outer_margin` と `show_factor` の積なので、バーが現れる間（フェードイン）は 0 から 3 へ動く。上下の余白（`scroll_bar_rect`）は動かない
- 幅が 2 に縮んだとき（休止中）は、半径が 1 の細い線になる。同心になるのは幅が 10 のときだけで、2 のときは縁から 3 + 1 の位置に浮く細いピルになる
- `bar_width` は egui の style の値である。そこから余白を導けば、egui の既定が変わっても同心が保たれる。幅を Snotra の定数で上書きする案もある（上流が変わっても見た目が動かない）。どちらにするかは計画で決める
- 入れ子の式をトーストのボタンに当てると、外側はウィンドウ（8）で余白は 8 なので、8 − 8 = 0 になり、下限の **4** になる。今のリテラル 4 と一致する
- 図形に当てると、外側は帯（8）で余白は 7 なので、8 − 7 = 1 になり、下限の **4** になる。今のリテラル 2 から変わる（14×14 の正方形の角が 2 から 4 へ丸くなる）
- egui の文字選択の帯とキャレットは角丸を持たない（文字の一部として描かれる）。ここでは文法の対象外とする

## 敵対的調査（`workspace/adversarial-1580.txt`）の採否

- 壊せなかった項目:
  - Cargo.lock の版（0.37.0）
  - results の Ui に余白・Frame・クリップが無いこと
  - floating の既定と、上書きが無いこと
  - epaint の切り詰め
  - API で余白を置けること
  - 入れ子の式の算術
- **採る**: status 行は全幅で左右の縁に触れているのに半径 4 で、規則 1 から外れている。research の分類の漏れである。人の裁定 R2（入力欄と同じ余白で内側に置く）で解消する
- **採る**: 同心になるのは幅 10 のときだけである。休止中の幅 2 では同心にならない。計画の不変条件に書いた
- **採る（測る）**: クライアント領域の端と DWM の見える端の一致は測られていない（`layout.rs` の `InvisibleBorders` の doc）。フェーズ 5 の撮影で、角の余白を測る
- **採る（当て方を明記する）**: トーストのボタンを入れ子として扱うのは、外側の取り方次第である。ボタンは塗りの面を持たず、ウィンドウの地に直接置かれる。外側をウィンドウとして当て、その当て方を規則の表に書く
- **採らない**: `scroll_bar_rect` を狭めると、つまみの位置の写像も狭い側へ変わる。つまみはトラックの中を動くので、意図どおりである
- **採らない**: `clip_rect` による `max_cross` の補正。results のスクロール領域はウィンドウと同じ大きさで、クリップは外側の矩形と一致するので発火しない（敵対的調査は確かめていないと書いた。撮影で位置を確かめる）

## 未解決の疑問

- 図形を「入れ子」として扱ってよいか。今は帯の内側に置かれる面として扱い、4 にする案である。帯が無い行（選択もホバーもない）でも同じ値にする（帯の有無で形を変えない）
- 幅を egui の既定から読むか、Snotra の定数にするか（上の制約）
- 規則の正本を置く場所。色は `visual.rs` の `//!` に置いた。幾何の純粋核は `layout.rs` なので、そこの `//!` か、入れ子の関数の doc にするのが候補である
