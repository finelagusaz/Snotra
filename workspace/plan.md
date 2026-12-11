# 計画: issue #1649 検索画面の main view をヘッドレスで描き、配線をテストで守る

## 目的と受け入れ条件

`SearchWindowView::update` が持つ main の描画のうち、controller と `RuntimeFrame` に依らない部分を 2 つの関数へ切り出し、テストから実コードのまま描いて配線を固定する。挙動は変えない（リファクタリング + テスト）。

受け入れ条件:

1. issue の 5 件の変異のうち、現行 main で緑の 4 件（M9・M10・N1・P4）それぞれで、少なくとも 1 つのテストが assert で赤になる。巻き戻した版で緑になる。P3 は現行 main で既に赤（`toast_buttons_are_laid_out_on_the_spacing_grammar`・#1582 が足した）なので、赤のままであることだけを確かめる。
2. 追加: `VisualSnapshot` から入力欄へ色を詰める配線（`InputVisuals` の 3 値・`SearchInputParams::focus_ring`・`text_color`）の取り違えも、少なくとも 1 つのテストが赤にする（#1652 の残余・`InputVisuals` の doc が「検出されない」と書く残余）。
3. 描画は変わらない: 既定の config で main を撮影し、切り出しの前後で画素が一致する。

## 変更するファイル

- `src-tauri/src/egui_shell/view.rs`
  - 新設 `search_bar_ui(ui, visual: &VisualSnapshot, inputs: SearchBarInputs, buf, hint: impl FnOnce(&mut egui::Ui, &egui::FontId) -> String) -> egui::Response`
    - 中身: `ui.spacing_mut().item_spacing.y = 0.0`（M9）→ `InputVisuals` と `SearchInputParams` を `visual`（`metrics`・`row`・`input_bg`・`selection_on_surface`・`hint`・`focus_ring`）から詰める → `search_input_ui` を呼ぶ。hint の closure へは描くのと同じ font を渡す（測る font と描く font の一致を構造で守る）
  - 新設 `SearchBarInputs { input_id, restored_search, window_focused, input_editable }`（controller と OS から来る値だけ）
  - 新設 `bar_rows_ui(ui, visual: &VisualSnapshot, lang: Language, status: Option<&str>, toast: Option<&ToastRow>) -> Option<ToastAction>`
    - 中身: `update()` の status 行ブロック（M10）とトースト行ブロック（N1・P3・P4）をそのまま移す
  - `update()`: 上の 2 関数を呼ぶ形へ。`overlay_text` の計算・`indexing_raw` の 1 回読み・`UpdaterUiState` の読み・`handle_toast_action` は `update()` に残す（読みの順序を変えない）
  - doc とコメント: `InputVisuals` の doc（「呼び出し側で詰めるときの取り違えは型でもテストでも検出されない」）、`update()` の「この区間の退行を検出する自動検査は無い」、hint closure の「測る font と描く font」の段落、`search_input_ui` の doc の検査の対応表を、新しい関数と検査に合わせて直す
  - `mod tests`: 下の「テスト方針」の検査を足す

`SPEC.md` は変えない（挙動を変えない）。新しいファイルは作らない（`src-tauri/CLAUDE.md` のモジュール構成は変わらない）。

## 実装の順序

1. 前の版の撮影（既定 config・倍率 100%・隔離プロファイル。main の入力欄が空・フォーカスあり）
2. `search_bar_ui` と `SearchBarInputs` を足し、`update()` から呼ぶ（中身は `update()` から移すだけ）
3. `bar_rows_ui` を足し、`update()` から呼ぶ
4. テストを足す。切り出した版で緑、各変異で赤を主が 1 件ずつ確かめる（Red の確認。正式な変異注入は委譲先）
5. doc とコメントを直す
6. 後の版の撮影と画素の比較

## 不変条件と異常系

- `update()` の中の読みの順序を変えない: status 行の文言は `on_input_changed` などの遷移の後の状態から作る（`indexing_raw` は 1 回だけ読む・#1077）。ゆえに入力欄と下の行は別の関数で、間に controller の遷移が入る。
- `search_bar_ui` から `bar_rows_ui` までの間に、`update()` は `ui` へ領域を割り当てない（テストが 2 関数を続けて呼んで再現できる前提）。この前提はコメントで明示し、破る変更は検出されない受容残余として書く。
- 3 値の適用点は引き続き `search_input_ui` の入口 1 か所（#949）。`search_bar_ui` は `ui.visuals_mut()` を呼ばない。
- 2 関数は `RuntimeFrame`・`LauncherController`・`AppHandle` に触らない（テストから駆動できる条件）。
- トーストのクリックは `Option<ToastAction>` で返し、`handle_toast_action` は `update()` が呼ぶ。

## テスト方針と検証コマンド

テストは素の `egui::Context` と既存の `run_pass` で描き、`FullOutput::shapes` を読む（既存の `search_input_ui` の検査と同じ形）。Context には `apply_exact_hit_test_style` を当て、runtime の `setup` と揃える。`VisualSnapshot` は `visual_snapshot` に非既定色の `VisualConfig` を渡して作る（既定色だと取り違えが偶然一致しうる）。ウィンドウ幅は `RawInput::screen_rect` で固定する。

- `main_column_places_status_row_on_the_spacing_grammar`: `search_bar_ui` → `bar_rows_ui(status = Some)` を描き、入力欄の塗りと別の、`input_bg` で塗った矩形（status 行）が、上端 = バーの高さ（行間 0・M9）、左右下 = 面の余白だけ内側（M10）であることを、既定 metrics のリテラルで assert する。status の文字の左端は `text_column`
- `main_column_places_toast_row_on_the_spacing_grammar`: トーストありで描き、本文の文字の左端 = 文字の線（N1）、ボタンの枠の右端 = ウィンドウ幅 − 面の余白（P3）、ボタンの角丸 = 入力欄の角丸（P4）、トースト行の上端 = バーの高さ（M9）を assert する。境界: 更新できる（ボタン 2 つ）・できない（閉じるだけ）の 2 通り、および status 行とトースト行が両方あるとき（トースト行の上端 = バーの高さ + 行の高さ）
- `search_bar_ui_draws_with_the_snapshot_colors`: フォーカスありで描き、入力欄の塗り = `visual.input_bg`、枠線 = `visual.focus_ring`、hint の文字色 = `visual.hint`、本文の文字色 = `visual.row.name_color` を assert する（取り違えの検出。非既定色は 4 色とも相異なる）
- 既存の `search_input_ui` の検査は変えない

主が Red を確かめる変異（4 の段）: M9・M10・N1・P4 と、`search_bar_ui` の中で `focus_ring` に `visual.hint` を詰める変異（切り出し後のコードへ取り直す）。P3 は赤のままを確かめる。

検証コマンド: `cargo test -p snotra egui_shell`、`cargo clippy -p snotra --all-targets -- -D warnings`、`cargo fmt --all -- --check`。権威ある検証は `verify:tree`（カテゴリ A と D。D は前後の撮影の比較）。

## 作業項目

### Phase 0 — 前の版

- [x] 既定 config で main を撮影し、画像の sha256 を控える — 開発版・倍率 100%・隔離プロファイル・フォーカスあり・752x56。画素の sha256（先頭 16 桁）: default 5A0F00B9B4831777・solarized 7998372146812B66。2 回撮って一致（キャレットの点滅で揺れない）

### Phase 1 — 切り出し

- [x] `SearchBarInputs` と `search_bar_ui` を足し、`update()` から呼ぶ
- [x] `bar_rows_ui` を足し、`update()` から呼ぶ（`ToastRow` は `notify::ToastRow` を参照で受ける）
- [x] `cargo test -p snotra egui_shell` が緑（263 本・切り出しだけの段）

### Phase 2 — テスト

- [x] 上の 3 本のテストを足して緑（`status_row_sits_right_below_the_bar_on_the_spacing_grammar`・`toast_row_sits_below_the_bar_on_the_spacing_grammar`・`search_bar_ui_fills_the_input_with_the_snapshot_values`。266 本）
- [x] 5 本の変異（M9・M10・N1・P4・focus_ring の詰め違い）を 1 件ずつ当て、テストの assert で赤になることを確かめて巻き戻す。P3 も当てて赤を確かめる — 8 本（M9・M10・N1・P3・P4・FR・本文の色 TC・hint の 3 値 IV）すべて assert で赤、コンパイルエラーなし、巻き戻しは sha256 一致

### Phase 3 — 文書

- [x] `InputVisuals` の doc・`update()` の区間コメント・hint closure の font の段落・`search_input_ui` の doc の検査表を直す（`search_input_ui` の doc は「この関数の中」の順序の検査表で、偽になる文が無いので直さない）
- [x] `prose:sweep` で、変更で偽になる散文が残っていないかを確かめる — 語 7 / 88 行 / ★未掲載 11（いずれも settings の kittest・results の行ピッチ・Cargo.toml の説明で、偽にならない）/ ☆ 0

### Phase 4 — 検証

- [x] `verify:tree`（カテゴリ A・E・F）— 各ラウンドの行に sha と判定を記録
- [x] カテゴリ D: 後の版を撮影し、前の版と画素が一致する — default 5A0F00B9B4831777・solarized 7998372146812B66 で一致
- [x] ラウンド 1（b1ad3fd5）: verify:tree 赤（snotra-core のテストのリンクがメモリ不足で落ちた・委譲先のビルドと並走）。委譲のレビュー: Medium 2（ボタンを押したときの配線・status/トースト行の色と角丸と大きさを見ていない）/ Low 4（2 pass の記述が実測と食い違う・window_focused と input_editable の入れ替えが緑・トースト本文の縦位置と ToastKind の文言・doc が呼び出し側の構造を写す）。L4 は計画が意図した前提なので残し、他の 5 件はテストを足して直した。委譲の変異 19 本のうち生き残り 11（うち 1 本は等価変異、3 本は update() 側でテストから届かない残余）。主の手元で生き残りを含む 19 本を当て直し、19 本とも assert で赤・巻き戻しは sha256 一致。実地の確かめ: 該当なし（手順・ツールの挙動を述べない）
- [x] ラウンド 2（ba435839）: verify:tree green（A/E/F・単独）。委譲のレビュー: 前回の指摘は L4 以外すべて解消（委譲先が別の形の変異 Y1〜Y10・F1・C1/C2 で測定）。新しい指摘 2: Medium⚠️ N-1（押せないトーストのボタンの文字が path_color でなく name_color で描かれる。origin/main からの既存の挙動で、直すと描画が変わり本 issue の「画素一致」の受け入れ条件に反するので範囲外として別 issue へ送る。主が view.rs の `toast_button_galley` と `painter().galley` の第 3 引数が fallback であることを読んで確かめた）/ Low N-2（ボタンの文言と操作の対応を見ていない。assert を足し、Y12（文言の入れ替え）が「ボタンの文言」の assert で赤・巻き戻し sha256 一致を主の手元で確かめた）。生き残った変異 0（N-1 は製品の欠陥で変異ではない）。実地の確かめ: 該当なし
- [x] ラウンド 3（deb97780）: verify:tree green（A/E/F・単独）。N-1 は #1653 へ起票（ユーザーの指示）。委譲のレビュー: N-2 解消（Z2・Z3 で赤）。新しい指摘 Low 2（`rect.contains(t.pos)` が左上の 1 点しか見ず、ボタンの幅を文字幅から取る配線（Z4）とボタンの文字の縦位置（Z5）が緑）。文字の矩形が丸ごとボタンに収まることと縦中央の assert を足して直し、主の手元で Z4・Z5・Y12 が assert で赤・巻き戻し sha256 一致。実地の確かめ: 該当なし
- [x] ラウンド 4（9ea10683）: verify:tree green（A/E/F・単独）。委譲のレビュー: Z4・Z5 解消（W2・W3 で赤）、出口の条件を満たす。残った Low W1（ボタンの中の文字の左の余白を見ていない）は挙動を変えないので捨てた
- [x] 軸の違うレビュー（/code-review high test/main-view-headless・9ea10683）: 立った条件は (1)（委譲先の L4 を主の裁定で残した）。所見 6: 既存の不具合 1（押せないボタンの文字の色 = #1653）／nit 5。直した 4: `bar_rows_ui` に `#[must_use]`、`lang()` を毎フレーム読み直さず同じフレームの `l` を渡す（今回の差分が増やした config の読み）、`search_input_ui` の doc の残余の所在に `search_bar_ui` を加える、`search_bar_ui` の doc にあった呼び出し側の構造（領域を取らない前提）を `update()` の呼び出し点へ移す（L4 と同じ所見で、2 つの枠組みが独立に挙げたので裁定を改めた）。捨てた 1: 前提の色の比較に `selection_on_surface` が入っていない（挙動を変えない）
- [x] ラウンド 5（6cc3804f）: verify:tree green（A/E/F・単独）・main の撮影は画素一致。委譲のレビュー: 出口の条件を満たす（`l` の替え方・移した doc・`#[must_use]` の配置を確認し、V1 で must_use の発火を実測）。⚠️ Low 1（`search_input_ui` の doc が `search_bar_ui` について言い過ぎ）は自分の文が偽なので直した。Info 2（status 行の `lang()` 読み直し＝既存・must_use の規範の括弧の言い換え＝セーフティネット文書で範囲外）
- [x] 軸の違うレビュー 2 回目（6cc3804f）: 所見 5（nit）。直した 4: status 行の文言にも同じフレームの `l` を渡す、`search_bar_ui` の doc に「呼び出し側の `item_spacing.y` を 0 のまま返す」を足す、前提の色の比較に `selection_on_surface` を足す（`InputVisuals` の doc の主張を真にする）、plan の verify:tree の項目を消し込む。捨てた 1: `let l = lang;` の冗長（挙動を変えない）
- [x] 軸の違うレビュー 3 回目（11993153）: 所見 4（nit）。5 ラウンドを越えたのでユーザーに問い、「1 と 3 を直す」→「2 と 4 も直す・根治を目指す」の回答を得て 4 件とも直した: テストが英語だけで描き、言語の配線を見ていない（`draw_column_with` に言語を渡し、日本語でも本文の文言を見る。LG で赤）／`restored_search` の配線を見ていない（根治として `SearchInputParams` が `SearchBarInputs` をそのまま持ち、欄の写し替えを無くした——X10 のような取り違えは書けなくなり、注入点が 0 件になった。あわせて `restored_search` のテストを足し、R1・R2 で赤）／`SearchBarInputs` の doc が `input_id` の出所を外している／`let l = lang;` の冗長（引数を `l` にした）。変異 24 本を当て直し、24 本とも assert で赤・巻き戻し sha256 一致
- [x] ラウンド 6（48acee9f）: verify:tree green（A/E/F・単独）。委譲のレビュー: 出口の条件を満たす（埋め込みを根治と確認。R3・R4・LJ・H0 で赤）。Info 1（`input_editable` の欄にだけ doc が無い・既存）は挙動を変えないので捨てた。軸の違うレビュー 4 回目: 新しい所見なし（#1653 と workspace の撤去だけ）。カテゴリ D: 画素の sha は前と食い違った（default F307FFE74199838D・solarized C05A2F71086B32E9）が、差はウィンドウの外周 1px と角丸の縁だけ（内側 8px より内は 0）で、default と solarized で位置も値も同じ。窓の後ろの背景が暗→明に変わり、DWM が角に透かしたもの。描画は変わらない

## 未確定（実装前に潰す）

- [x] 現行 main で 5 件の変異がそれぞれ緑か — 反証の枠が 2cfeb25f で当て直した: M9・M10・N1・P4 は緑、P3 は赤（`toast_buttons_are_laid_out_on_the_spacing_grammar` の `dismiss.right() == 593.0`）。受け入れ条件 1 を 4 件へ直した
- [x] `run_pass` の root `Ui` が runtime の root `Ui` と同じ矩形・spacing の既定を持つか — 同じ `Context::run_ui` の root で余白・spacing は足されない。違いは `screen_rect`（テストで明示する）・`interact_radius`（`apply_exact_hit_test_style` を当てて揃える）・日本語グリフ（幅の値を検査しない）

## 承認

- [x] 自己承認 — 2026-12-11 / 仕様変更: なし — `SPEC.md` を変更ファイルに含まない（描画を変えないリファクタリングとテスト） / 戻せない変更: なし — 永続形式・識別子に触れない / 人の裁定: なし

## セルフレビュー

- リスク: 通常（永続化・並行性・状態遷移・ガバナンスに触れない。`update()` の読みの順序は変えない）
- plan-review: 該当なし（通常リスク）
- エージェント数: 1（3b の反証の枠）
- 要対処: 4 件を反映——受け入れ条件を現行 main で緑の 4 件へ直した／分ける理由の言い方を直した／テストで `screen_rect` を明示し `apply_exact_hit_test_style` を当てる／境界（ボタン 1 つ・2 つ、status とトーストの両方）をトーストの検査に足した
- 未検証: なし
- check スキル: なし（計画段階で当たる行が無い。関数の新設に当たる `/dry-check` は実装後に /implement が回す）
- 散文の全件列挙: 該当なし（通常リスク）
