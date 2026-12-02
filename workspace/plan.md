# 計画: issue #1580 検索 UI の角丸の文法を決める（ウィンドウと同心／ピル）

調査: `workspace/research.md`。起点 `origin/main` = 0f1a73ac。

## 目的

検索 UI（main / results）の角丸を、2 つの規則から導いた値で描く。規則は `src-tauri/src/egui_shell/layout.rs` の 1 か所に書き、SPEC §11 はそこを指す（#1578 の色の規則と同じ形）。

- **入れ子の規則**: 外側の形の中に置く形は、外側と同心にする。半径は `外側の半径 − 余白` で、錯視の補正として外側の半径の半分を下限にする（今の `input_corner_radius` の式を一般にしたもの）。縁に触れる形は、余白 0 のときに当たる
- **ピルの規則**: 細いものは、両端を半円にする（半径 = 短辺の半分）

スクロールバーは両方に当てる。縁から `m = WINDOW_CORNER_RADIUS − 幅/2` だけ離して浮かせると（既定の幅 10 なら 3）、ピルの半円がウィンドウの角と同心になり、2 つの規則がぶつからない（人の裁定 R1: 縁から離して浮かせる）。

## 受け入れ条件

1. 検索 UI で角丸を持つ形は、どれも 2 つの規則から導いた値で描く。egui の既定値と手書きのリテラルが残らない。対象は次のとおりで、母集団は未確定欄の U2 で確定させる
   - 入力欄の枠
   - status 行
   - 選択とホバーの帯
   - トーストのボタン
   - アイコンの代わりの図形
   - スクロールバーのつまみとトラック
2. results のスクロールバーは、右・上・下の縁から m（既定 3）離れて浮き、つまみとトラックがピルで描かれる。幅いっぱいのとき、つまみの半円はウィンドウの角（8）と同心である
3. 見た目が変わるのは次の 3 つだけである。入力欄（4）・status 行（4）・帯（8）・トーストのボタン（4）の半径は変わらない
   - スクロールバーの位置
   - アイコンの代わりの図形の角（2 → 4）
   - status 行の塗りの位置。左右と下に、入力欄と同じ余白（`bar_inset` を丸めた値・既定 7）を取る。上は取らない（バーの下の余白がすでにある）。こうすると、入力欄と status 行の左右の端が揃い、どの隙間も同じ幅になる（裁定 R2）。行の高さとウィンドウの高さは変えない
4. 規則と、形ごとの規則の当て方の表は、`layout.rs` の `//!` を正本にし、SPEC §11 がそれを指す
5. スクロールバーの形（位置・半径）を kittest で固定する

## 変更するファイル

- `src-tauri/src/egui_shell/layout.rs`
  - `//!` に「角丸の文法」の節を足す（2 つの規則と、形 → 規則・外側・余白の表）
  - 新しい純粋関数を足す
    - `pub fn nested_corner_radius(outer: f64, inset: f64) -> f64` — `max(outer − inset, outer / 2)`（`inset` は負にならない前提。負なら 0 として扱う）
    - `pub fn pill_corner_radius(short_side: f64) -> f64` — `short_side / 2`
    - `pub fn scrollbar_edge_inset(bar_width: f64) -> f64` — `max(WINDOW_CORNER_RADIUS − bar_width / 2, 0)`
  - `input_corner_radius` の中身を `nested_corner_radius(WINDOW_CORNER_RADIUS, inset.round())` に置き換える（値は変えない）
  - `RESULT_ROW_CORNER_RADIUS` の doc を、規則の表を指す形に直す（値はそのまま 8）
  - テストを足す
- `src-tauri/src/egui_shell/results_view.rs`
  - `apply_scrollbar_visuals` → 色に加えて形も書く関数に広げ、名前を `apply_scrollbar_style` にする
    - `widgets.{inactive,hovered,active}.corner_radius` に `pill_corner_radius(bar_width)` を書く
    - `spacing.scroll.bar_outer_margin` に `scrollbar_edge_inset(bar_width)` を書く
    - `bar_width` は `ui.spacing().scroll.bar_width` から読む（U1）
  - `results_list_ui` で、`ScrollArea::scroll_bar_rect` に、利用できる矩形を上下へ m だけ縮めた矩形を渡す
  - `draw_icon_fallback`: 図形の大きさ 14 と中心のずれ 14 を名前付きの定数にし、角丸を `nested_corner_radius(RESULT_ROW_CORNER_RADIUS, 中心のずれ − 大きさ/2)` で導く
  - テストを足す（下の「テスト方針」）
- `src-tauri/src/egui_shell/view.rs`
  - status 行: 塗りの矩形を、行の矩形から左右と下へ `bar_inset.round()` だけ縮めた矩形にする。純粋な関数 `status_fill_rect(row: egui::Rect, bar_inset: f64) -> egui::Rect` に切り出す。文字の左の位置は、塗りの左端から 8 にする。半径は `input_corner_radius(bar_inset)` のまま（入れ子の規則で、外側はウィンドウ・余白は `bar_inset`）
  - `draw_toast_button`: 右の余白 8.0 を名前付きの定数にし（呼び出し側の `rect.right() - 8.0` と共有する）、角丸を `nested_corner_radius(WINDOW_CORNER_RADIUS, その余白)` で導く
  - テストを足す
- `SPEC.md` §11
  - 規範に角丸の文法の 1 項を足し、正本の `layout.rs` を指す
  - as-built に、スクロールバーの位置と形・図形の角・トーストのボタンの角を足す
  - status 行の as-built（「入力欄と同じ角丸・左内側 8px」の項）を、左右と下に入力欄と同じ余白を取る形へ直す
  - トーストのボタンは、塗りの面を持たずウィンドウの地に直接置かれるので、外側はウィンドウ・余白は右の余白 8 として入れ子の規則に当てる。この当て方を規則の表に書く（敵対的調査の ⚠️「第 3 の種類ではないか」への答え）
- `docs/glossary.md` — 「入れ子の角丸・ピル（角丸の文法）」の行を足す

## 実装の順序

1. `layout.rs` の純粋関数とテスト（Red → Green）。`input_corner_radius` の既存テストが値を変えずに通ることを確かめる
2. スクロールバー（`results_view.rs`）とその kittest
3. 図形とトーストのボタン
4. `layout.rs` の `//!`・SPEC・glossary
5. 開発版で 4 プリセットを撮影する。スクロールバーにポインタを載せた状態と、つかんだ状態を撮り、拡大して角を確かめる（`scratchpad/hover.ps1`）

## 不変条件と異常系

- 幅が 2 に縮んでいる間（floating の休止）も、半径は `pill_corner_radius(bar_width)` のまま渡す。epaint が短辺の半分に切り詰めるので、細い線のピルになる（research の実測）
- `scrollbar_edge_inset` は負にならない（幅が 16 を超えたときに 0 で止める）
- 余白 m は `bar_outer_margin × show_factor` なので、バーが現れる間に 0 から m へ動く。上下の余白は動かない。これは egui の仕様として受け入れる（U3 で目視する）
- スタイルの書き換えは、`ui.scope` の内側に閉じる。`corner_radius` と `bar_outer_margin` は、スクロール領域の外のウィジェットへ漏れない
- `scroll_bar_rect` に渡す矩形は、`ScrollArea` の外側の矩形と同じ x の範囲を持ち、y の範囲だけを縮める

## テスト方針

- `layout.rs` のユニットテスト
  - `nested_corner_radius`: 同心（8, 2 → 6）・下限（8, 7 → 4）・余白 0（8, 0 → 8）・余白が外側を超える（8, 30 → 4）・負の余白（8, −1 → 8）
  - `pill_corner_radius`（10 → 5）
  - `scrollbar_edge_inset`（10 → 3 と、`3 + 10/2 == WINDOW_CORNER_RADIUS` の同心の式・幅 20 → 0）
  - `input_corner_radius` の既存テストは、値を変えずに通す
- `results_view.rs` の kittest
  - 既存の `scrollbar_fills` の仕組みを広げ、塗りの色に加えて `Shape::Rect` の `rect` と `corner_radius` を返す
  - つまみの上にポインタがあり幅いっぱいのとき、次を確かめる
    - つまみとトラックの右端がスクロール領域の右端から m 内側にある
    - トラックの上端と下端が、領域の上下の端から m 内側にある
    - 半径が `bar_width / 2` である
    - オフセット 0 のとき、つまみの半円の中心が、領域の右上の角から (8, 8) の位置にある（同心）
  - 2 つの様式（floating・solid）の両方で回す。solid では `bar_outer_margin` の意味が同じかを U4 で確かめ、テストの期待値を決める
- 図形: 既存の行の kittest（`kittest_row_text_stays_inside_the_row` と同じ組み方）で、フォールバックの図形の `corner_radius` が 4 であることを確かめる
- トーストのボタン: 角丸の値を返す小さな関数を切り出して、その値を確かめる。`rect_stroke` へ渡すのはその関数の戻り値だけにする
- 検証: `docs/build-commands.md` のカテゴリ A（ツール `verify:tree`）、D（4 プリセットの撮影と目視。人へは `smoke:manual` の要否を申し送る）、E・F はツールが回す

## SPEC.md・関連文書

- SPEC §11 の規範と as-built を直す（仕様変更。見た目が変わるため）
- `docs/glossary.md` に語を足す
- `src-tauri/CLAUDE.md` のモジュール構成はファイルの増減が無いので触らない

## 新しく導入する用語

- **入れ子の角丸**（nested corner radius）: 外側の形と同心になるように導いた内側の角丸。判定は (A)（日本語の普通の語の組み合わせで意味が通る）
- **ピル**（pill）: 両端が半円の形。判定は (B)（UI デザインの外来語）。初めて書く箇所で「（両端が半円の形）」を添える
- `docs/glossary.md` に 1 行で足す

## 作業項目

### フェーズ 1 — 純粋核

- [x] `nested_corner_radius`・`pill_corner_radius`・`scrollbar_edge_inset` を足し、テストを先に落としてから通す
- [x] `input_corner_radius` を `nested_corner_radius` で書き直し、既存テストが通ることを確かめる

### フェーズ 2 — スクロールバー

- [x] `apply_scrollbar_style`（形と色）と `scroll_bar_rect` の配線
- [x] スクロールバーの形の kittest（2 様式・同心の位置）

### フェーズ 3 — 図形とトーストのボタン

- [x] `draw_icon_fallback` の角丸を入れ子の規則で導き、kittest で 4 を確かめる
- [x] `draw_toast_button` の角丸と右の余白を名前付きにし、テストで 4 を確かめる

- [x] status 行の塗りを `status_fill_rect` で内側へ置き、ユニットテストで左右と下の余白を確かめる

### フェーズ 4 — 文書

- [x] `layout.rs` の `//!` に角丸の文法の節と表を書く
- [x] SPEC §11（規範と as-built）と `docs/glossary.md`

### フェーズ 5 — 目視

- [x] 開発版を 4 プリセットで撮影し、スクロールバーの角と図形を拡大して確かめる
- [x] status 行を出した状態（索引の構築中）の main を撮影し、入力欄と左右の端が揃っていることを確かめる
- [x] スクロールバーの拡大で、つまみの半円とウィンドウの角の間の余白が、辺の余白と同じかを測る（クライアント領域の端と DWM の見える端が 1px ずれる可能性。敵対的調査の ⚠️） — 100% の倍率で、つまみは DWM の枠線から右 3px・上 3px（4 プリセットの撮影）。125% 以上は測っていない
- [x] （計画外）バーとその下の行の間の egui 既定の行間（3px）を 0 にする — status 行の撮影で、隙間が上 10・下 4 と食い違った。行間ぶん status 行が下へずれ、ウィンドウの下端から 3px はみ出していた（#1580 より前からのずれ）。直したあとは、上の余白・入力欄との隙間・下の余白がすべて 7px（撮影で測った）

## 未確定（実装前に潰す）

- [x] U1: 幅を egui の `spacing.scroll.bar_width` から読むか、Snotra の定数で上書きするか — **読む**。egui 0.37 の `scroll_area.rs` では、floating のとき幅を `floating_width..=bar_width` で補間し、横の範囲を `max_cross − width ..= max_cross`（`max_cross = outer_rect.max.x − bar_outer_margin × show_factor`）に置く。幅いっぱいのときの幅は `bar_width` そのものなので、`bar_width` から m と半径を導けば、egui の既定が変わっても同心が保たれる。定数で上書きすると、egui の幅の補間と別に値を 2 つ持つことになる
- [x] U2: 角丸を持つ形の母集団 — 受け入れ条件 1 の 6 つで全部である。`git grep -nE "rect_filled|rect_stroke|Frame::new|corner_radius\("` を `src-tauri/src/egui_shell` に打った結果と、敵対的調査の所見（`workspace/adversarial-1580.txt`）が一致した。egui の文字選択の帯とキャレットは角丸を持たない。製品コードに egui 既定の `Button` は無い。敵対的調査は、status 行が全幅で縁に触れているのに半径 4 であり、規則から外れていることを見つけた（裁定 R2 で解消）
- [x] U3: `ScrollArea` の外側の矩形が results ウィンドウのクライアント領域と一致するか — 一致する。results の Ui には余白・`Frame`・`CentralPanel`・クリップが無く、root の `max_rect` は viewport の矩形である（敵対的調査）。撮影でも、トラックが 602px 幅の撮影の x=601 まで届いていた。クライアント領域の端と DWM の見える端が一致するかは測られていない（`layout.rs` の `InvisibleBorders` の doc）。これはフェーズ 5 の撮影で、角の余白を測って確かめる
- [x] U4: solid の様式で `bar_outer_margin` と `scroll_bar_rect` がどう効くか — **floating と同じ期待値でよい**。solid でも右端は `max_cross = outer_rect.max.x − bar_outer_margin × show_factor` で決まり、幅は `bar_width`（左端は `inner_rect.max.x + bar_inner_margin`。solid は `allocated_width` に `bar_outer_margin` を含めて場所を取るので、中身の幅が m だけ狭まる）。縦の範囲は、どちらの様式でも `scroll_bar_rect` の y の範囲である（`scroll_area.rs` 1405〜1505 行）
- [x] （裁定）R1: スクロールバーをどう直すか — 2026-12-02 に AskUserQuestion で問うた。問い:「results のスクロールバーは今、ウィンドウの右・上・下の縁に貼り付いているため、ピルの端がウィンドウの角丸に削られています。どう直しますか？」。回答:「縁から離して浮かせる (Recommended)」。帯を避ける案は採らない
- [x] （裁定）R2: status 行の角をどう揃えるか — 2026-12-02 に AskUserQuestion で問うた。問い:「main ウィンドウの status 行（インデックス構築案内など）は、ウィンドウの左右の縁まで届く全幅の帯です。ところが角丸は、内側に余白を持つ入力欄と同じ 4px で、角丸の文法（縁に触れるならウィンドウと同心の 8px）から外れています。どう揃えますか？」。回答:「入力欄と同じ余白で内側に置く (Recommended)」

## 承認

- [x] 承認済み — 2026-12-02 / 問い: "この計画で実装へ進めてよろしいですか？" / 回答: "承認して実装へ"

## セルフレビュー

- リスク: 通常（永続形式・並行性・状態遷移・ガバナンス文書を変えない。描画の幾何だけ）
- plan-review: 該当なし（通常リスク）
- エージェント数: 1（Step 3b の敵対的調査）
- 要対処: 2 件。status 行の分類の漏れ（裁定 R2 で解消）と、DWM の見える端の未測定（フェーズ 5 に測定を足した）
- 未検証: クライアント領域の端と DWM の見える端の一致（フェーズ 5 で測る）
- check スキル: なし（対称ペア・状態・永続形式・関数の改名のどれにも当たらない。`apply_scrollbar_visuals` の改名は呼び出し元 1 か所で、実装時に `/dry-check` を回す）
- 散文の全件列挙: 該当なし（通常リスク）

## ラウンドの記録

- r1（729c565d）: verify:tree green（A・E・F、警告なし）。`check:colors` 緑。委譲レビュー: Critical・High 0、Medium 2・Low 6。変異 14 本のうち赤 11・緑 3（M7a トーストの値だけ固定・M9 行間 0・M10 status 行の配線。M9 と M10 は main の view をヘッドレスで駆動する仕組みが無いことによる残余、M7a は下限で 4 に収束するため値の固定で足りる）。挙動を変える Low-0（status 行とトーストの文字の左端が 15 と 8 で揃わない）を `bar_row_text_left` で直した。Medium-1・2・Low-1・3・4 は PR 本文の「残したもの」へ、Low-2・5 は言い回しなので捨てた。実地の確かめは該当なし（差分が述べるのはライブラリの挙動で、ソースと kittest で確かめた）
- r2（8df0f398）: verify:tree green（A・E・F、警告なし）。委譲レビュー: Critical・High 0、Low 1（コメントの数値。言い回しなので捨てた）。変異 3 本のうち赤 2・緑 1（N1 トーストの呼び出し点の配線。M10 と同じ残余）。実地の確かめは該当なし
- 軸の違うレビュー（`/code-review high feat/search-ui-corner-grammar`。立った条件: (1) 委譲の Medium-1・2 を直さず残余にすると主が決めた）: 5 件・直した 2・残した 3。直した: トースト行の本文 15px とボタンの右 8px の非対称、status 行の文字 15px と入力欄の文字 11px の列のずれ（どちらも入力欄と status 行の縦の線へ揃えた）。残した: 行間 0 と配線を守る検査が無い（残余として PR 本文へ）、`scrollbar_shapes` の doc の数値と `//!` の表の数値の写し（言い回しなので捨てた）
- r3（29bd9a3b）: verify:tree green（A・E・F、警告なし）。委譲レビュー: Critical・High 0、Low 2（コメントの数値は言い回しなので捨てた。`bar_padding = 0` でボタンが縁に接し角丸 8 になるのは規則どおりで不具合ではない）。変異 4 本のうち赤 2・緑 2（P3 ボタン群の右端の配線・P4 角丸の呼び出し点の配線。M10 と同じ残余）。入力欄の文字と `bar_row_text_left` が同じ x（余白 7 で 11・2.5 で 7）であることを一時テストで実測。実地の確かめは該当なし
