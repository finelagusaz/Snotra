# 調査: issue #1649 検索画面の main view をヘッドレスで描き、配線をテストで守る

## issue の要約

main の view（`SearchWindowView::update`）をヘッドレスで動かす仕組みが無く、#1581 の変異注入で次の 5 件が緑のまま通った。受け入れ条件は「5 件それぞれで少なくとも 1 テストが赤、巻き戻しで緑」。

- M9: バーを置く前の `ui.spacing_mut().item_spacing.y = 0.0`
- M10: status 行の塗りに `status_fill_rect` を通すこと
- N1: トーストの本文の左端に `bar_row_text_left` を通すこと
- P3: ボタン群の右端を `status_fill_rect` から取ること（`toast_layout` の中）
- P4: ボタンの角丸の呼び出し点（`toast_button_corner_radius(metrics.bar_inset)` を `draw_toast_button` へ渡す）

## 「main で何が足りないか」の答え

- egui そのものはヘッドレスで回せる。`view.rs` の `mod tests` は `egui::Context::default()` と `run_pass`（`ctx.run_ui` を 1 回回して `FullOutput` を返す）で `search_input_ui` を実コードのまま描き、`out.shapes` を読んでいる（`input_frame_shapes`・`galley_margins`）。kittest（`egui_kittest::Harness`）も dev-dependency に在る（`src-tauri/Cargo.toml`）。
- 足りないのは描画を `update()` から切り離した関数である。`update()` は `&mut self`（`LauncherController`・`tauri::AppHandle`）と `RuntimeFrame` を要し、`read_visual(&app, …)`・`app.try_state::<UpdaterUiState>()`・controller の状態読みを描画と混ぜている。テストからは `AppHandle` を作れない。
- 5 件の変異点はすべて `update()` の本体か、`update()` から呼ぶ private 関数の中にある:
  - M9: `view.rs` の `update()`、`search_input_ui(` 呼び出しの直前
  - M10: `update()` の status 行ブロック（`let fill = status_fill_rect(rect, metrics.bar_inset)`）
  - N1: `update()` のトースト行ブロック（`let text_x = bar_row_text_left(rect, metrics.bar_inset)`）
  - P3: `toast_layout`（`let mut right = status_fill_rect(row, bar_inset).right()`）。`toast_layout` 自体はユニットテストで値を固定済みだが、テストは期待値を同じ式から作る？——要確認（下の未解決）
  - P4: `update()` のトースト行ブロック（`let button_radius = toast_button_corner_radius(metrics.bar_inset)`）

## 関連するファイル・シンボル

- `src-tauri/src/egui_shell/view.rs`: `SearchWindowView::update`、`search_input_ui`、`SearchInputParams`、`InputVisuals`、`status_fill_rect`、`bar_row_text_left`、`toast_layout`、`toast_buttons`、`toast_button_galley`、`draw_toast_button`、`toast_button_corner_radius`、`mod tests` の `run_pass`・`test_params`・`test_visuals`
- `src-tauri/src/egui_shell/visual.rs`: `VisualSnapshot`（`metrics` を含む）、純関数 `visual_snapshot(&VisualConfig, show_icons, applied_font_family)`——テストで構築できる
- `src-tauri/src/egui_shell/notify.rs`: `ToastRow { kind: ToastKind, show_install, buttons_enabled }`
- `src-tauri/src/egui_shell/launcher_controller/updater_toast.rs`: `ToastAction`（`pub(in crate::egui_shell)`）
- `src-tauri/src/egui_shell/strings.rs`（`ui_strings`）: `update_available(Language, &str)` など。純関数
- `snotra-core/src/config/schema.rs`: `Language { Ja, En }`

## 再利用できる既存のパターン

- `search_input_ui`（#949/#872）: `RuntimeFrame` にも controller にも触らない widget 合成を切り出し、テストから実コードのまま駆動する形。doc がその意図を書いている。同じ形で残りの描画を切り出せる。
- `results_view::results_list_ui`: results の描画本体を同じ形で切り出し、kittest で行ピッチを測っている。
- `run_pass` で shapes を集め、`Shape::Rect` の fill/stroke・`Shape::Text` の pos で位置と色を読む検査（`input_frame_shapes`）。

## 技術的な制約

- `update()` の中で、入力欄（`search_input_ui`）と status 行の間には `on_input_changed` など controller の遷移がある。status 行の文言（`overlay_text`）は遷移の後の状態（`view_kind`・`is_launching`・`notice_message`）と、1 フレーム 1 回だけ読む `indexing_raw`（#1077）から作る。ゆえに入力欄と下の行を 1 つの関数に束ねると、読みの順序が変わる（遷移前の状態で status 行を描く）。**2 つの関数に分ける**必要がある。
- 入力欄から status 行までの間で `ui` に領域を取る呼び出しは無い（`update()` の該当区間を `ui.` で走査: `ui.painter()`（hint の測定）と `ui.ctx()`（repaint 予約）だけ）。下の行の後にも `ui` への割り当ては無い。ゆえにテストで 2 関数を続けて呼べば、`update()` の並びを再現する。
- M9 を捕まえるには、`item_spacing.y = 0` が切り出した関数の中に在る必要がある（`update()` に残すと、テストが再現した並びは行間 0 を自前で書くことになる）。
- headless の egui は日本語グリフを持たない。素の `Context` では欠落グリフで panic しない（`galley_margins` が「検索...」で実測済み）。kittest の `Harness` は既定で panic する（`snotra-settings/src/app.rs` のコメント）。素の `Context` を使えば問題にならない。文言は `Language::En` でも作れる。
- `ToastAction` は `pub(in crate::egui_shell)`。`view.rs` は同じモジュール木なので使える。

## 付随して閉じられる残余

- `InputVisuals` の doc は「呼び出し側で `VisualSnapshot` から詰めるときの取り違えは型でもテストでも検出されない」と書く。#1648 の `params.focus_ring = visual.focus_ring` の詰め違いも、同じ理由で変異注入が緑だった（PR #1652 の残したもの）。入力欄側の関数が `VisualSnapshot` を受け取り、関数の中で `InputVisuals` と `SearchInputParams` の色・寸法を詰めれば、詰め違いもテストで捕まえられる。
- `update()` のコメント「この区間の退行を検出する自動検査は無い」（`input_visuals` の手前）と、`InputVisuals` の doc は、変更後に部分的に偽になる。書き直しの対象。

## 範囲外

- #1579 の results の `ui.scope`（スクロールバーの色を閉じ込める）。issue の受け入れ条件（5 件）に入っていない。results は kittest で描けており、緑のままなのは「scope の外に `widgets` を読むウィジェットが無いため」で、ヘッドレスの欠如ではない。
- 入力欄より前（`update()` の冒頭〜入力欄）に visuals を読むウィジェットを足す退行（#949 の受容残余）。

## 未解決の疑問

- P3: 現行の `toast_buttons_are_laid_out_on_the_spacing_grammar`（#1582。#1581 より後に入った）は `dismiss.right() == 593.0`（行 600 − 面の余白 7）をリテラルで固定する。P3 の変異（右端を `row.right()` から取る）はこれで赤になるはずで、issue の 5 件は #1581 の時点のコードで測ったものである。**5 件すべてを現行 main で当て直し、いま緑のものだけを対象にする**。
- `run_pass` の root `Ui` は viewport 全体を覆い、余白が無いか（`update()` の root `Ui` と同じ矩形か）。runtime の `run_ui` と比べて確かめる。
- 切り出しが既存のテスト（`search_input_ui` を直接呼ぶもの）をどう変えるか。`search_input_ui` は残し、入力欄側の関数がそれを呼ぶ形なら、既存テストはそのまま。

## 敵対的調査（workspace/adversarial-1649.txt）の採否

- 採る: 現行 main（2cfeb25f）で当て直した結果、M9・M10・N1・P4 は緑、**P3 は赤**（`toast_buttons_are_laid_out_on_the_spacing_grammar` の `dismiss.right() == 593.0`）。受け入れの対象は 4 件。P3 は統合のテストでも見るが、受け入れの判定には数えない。
- 採る（言い方の訂正）: 2 つに分ける理由は「束ねると必ず順序が変わる」ではない（`on_changed` を closure で受ければ束ねても順序は保てる）。分ける理由は、`&mut controller` の遷移と `AppHandle` を要する読み（`overlay_text`・`UpdaterUiState`）を関数の外へ置き、描画の関数を controller から独立させるためである。closure で束ねる形は、関数の中に controller の遷移を呼び込むので採らない。
- 採る: テストの root `Ui` は runtime と同じく `Context::run_ui` の root で、余白・spacing は足されていない。違いは 3 点: (a) `RawInput::default()` は `screen_rect` が None——テストは `screen_rect` を明示する。(b) `interact_radius`（runtime は `setup` の `apply_exact_hit_test_style` で 0）——クリックを見ない検査なので影響しないが、ヘルパで同じ関数を呼んで揃える。(c) 日本語グリフ——文字幅の値は製品と違う。検査は余白と端の文法だけを見る。
- 採る: 変異は切り出し後のコードへ取り直す。M9 は `item_spacing.y = 0` を `search_bar_ui` の中に置く。P4 は shapes の `Rect` の `corner_radius` まで見る。
- 測定済み（⚠️ への回答）: `params.focus_ring = visual.focus_ring` の詰め違い（`visual.hint` を詰める）は、#1648 の委譲の変異注入（m9）で `cargo test -p snotra egui_shell` 263 本が緑だった。
- 壊せなかった: 領域割り当てが無いこと（⚠️ 別名経由は grep で拾えないが、目視で無し）、素の Context で panic しないこと、`AppHandle` がテストから作れないこと、変異点の所在。
