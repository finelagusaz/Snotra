# 計画: issue #1653 — 更新トーストの押せないボタンの文字を、控えめな色で描く

## 目的と受け入れ条件

判定: バグ（`SPEC.md` §11 の 5 色の役割「ヒント文字色 = 控えめな文字（… 押せない状態）」と、
`src-tauri/src/egui_shell/visual.rs` の `//!` の対応表「main・トースト｜本文・押せるボタン / 押せないボタン｜文字 / 控えめな文字」に合わせる）。
`SPEC.md` も `visual.rs` の `//!` も変えない。

受け入れ条件（issue のとおり）:

1. 押せないボタン（`ToastRow::buttons_enabled == false`）の文字が `row.path_color` で描かれる。押せるボタンは従来どおり `row.name_color`
2. #1649 のヘッドレス検査 `toast_row_sits_below_the_bar_on_the_spacing_grammar` に、ボタンの文字の色の assert を足す。修正前の実装に当てて赤（assert による失敗）になることを確かめる
3. 押せるときの描画は変わらない（ボタンの文字の色・矩形・枠の色が修正前と同じ）

## 変更するファイル

- `src-tauri/src/egui_shell/view.rs`
  - 新設 `fn toast_button_color(enabled: bool, theme: &RowTheme) -> egui::Color32` — `enabled` なら `theme.name_color`、でなければ `theme.path_color`。色の選択の唯一の置き場所
  - `toast_button_galley` — 引数に `color: egui::Color32` を足し、`layout_no_wrap` の色に使う（`theme.name_color` 固定をやめる）。`theme` は `button_size` のために残す
  - `draw_toast_button` — 引数の `theme: &RowTheme` を `color: egui::Color32` に替え、`if enabled {…}` の色の選択を消す。枠（`rect_stroke`）と `painter().galley` の fallback に同じ `color` を使う。`enabled` はクリックの判定（`enabled && response.clicked()`）のために残す。doc の「disabled は淡色 + 無反応」は、文字も枠も `color` で描く旨が読めるよう、必要なら一句直す
  - `bar_rows_ui` — トーストのボタンを並べる前に `let button_color = toast_button_color(row.buttons_enabled, theme);` を 1 回求め、`toast_button_galley(ui, label, theme, button_color)` と `draw_toast_button(…, row.buttons_enabled, button_color, button_radius)` へ渡す
  - テスト `toast_row_sits_below_the_bar_on_the_spacing_grammar` — ボタンごとに、ボタン矩形に交わる `TextShape`（`toast_buttons_report_the_clicked_action` と同じ取り出し方）を 1 つ取り、その**実効の文字色**が `stroke`（押せるとき `name_color`・押せないとき `path_color`）と等しいこと、あわせて `opacity_factor == 1.0` であること（3b の所見）を assert する。ただし `Painter` の不透明度・淡色化は `opacity_factor` でも `TextFormat` でもなく頂点色を書き換えるので、この assert では捕まらない（ラウンド 1 の High-1。検査の doc を見る範囲に合わせた）。doc コメントの「枠の色は…」の一文を「枠と文字の色は…」へ直す
  - テスト補助（`mod tests` 内）新設 `fn effective_text_color(t: &egui::epaint::TextShape) -> Vec<egui::Color32>` — section ごとに、`t.override_text_color` があればそれ、なければ `format.color`（`Color32::PLACEHOLDER` なら `t.fallback_color`）を返す。epaint 0.37.0 の tessellator の決め方（`tessellator.rs` の `fallback_color` の置き換え）をなぞる。修正の方式（galley の色 / override）に依らず、描かれる色で測るため

## 実装の順序

1. （Red）テストの assert と `effective_text_color` を先に足し、修正前の実装で `cargo test -p snotra -q toast_row_sits_below` が「押せない」ケースのボタンの文字の色の assert で赤になることを確かめる（赤の理由がコンパイルエラーでなく assert であることを出力で見る）
2. （Green）`toast_button_color` を足し、`toast_button_galley` / `draw_toast_button` / `bar_rows_ui` を書き換える
3. 検証コマンドを回す

## 不変条件と異常系

- 色の選択（`enabled` → 色）は `toast_button_color` の 1 か所だけにあり、文字と枠は同じ値を使う（食い違いが本 issue の原因）
- galley の幅は色に依らない → ボタンの矩形・本文の省略の境界は押せる/押せないで変わらない（既存の矩形の assert が押せないケースでも通ることで確かめる）
- 押せるときは、galley の色・fallback・枠がすべて `name_color` のまま → 描画は変わらない（受け入れ条件 3）。既存の assert（矩形・角丸・枠の色・本文）が無変更で緑のままであることと、追加の文字色 assert（押せるケースは `name_color`）で確かめる
- クリックの判定（押せないときは何も返さない）は変えない — `toast_buttons_report_the_clicked_action` が緑のまま

## テスト方針と検証コマンド

- 追加の assert（上記）。押せる 3 ケース（ボタン 2 つ・1 つ・status 行の下）と押せない 1 ケースの全ボタンを見る
- 変異（`/implement` の委譲先が行う）:
  - `toast_button_galley` の色を `theme.name_color` 固定へ戻す → 「押せない」ケースで赤
  - `toast_button_color` の分岐を逆にする → 全ケースで赤
  - 検査が見ているかを壊す向き: `effective_text_color` を `format.color` 固定にしても、本修正（galley の色）では緑のまま／override 方式に差し替えた実装では赤になることを、補助の意味の確認として 1 度見る（任意。補助が tessellator の決め方をなぞっていることの確認）
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」カテゴリ A（`.rs` を変更・src-tauri）。`npm run verify:tree` で回す。doc コメントを触るので `cargo doc` 行を含む（カテゴリ A に含まれる）。カテゴリ C は当たらない（ホットキー・ウィンドウの生成/表示順・スラッシュコマンドの経路に触れない）

## SPEC.md・関連文書の更新の要否

- `SPEC.md`: 不要（記述に合わせるバグ修正）
- `src-tauri/src/egui_shell/visual.rs` の `//!` 対応表: 不要（既に「押せないボタン｜控えめな文字」）
- `src-tauri/CLAUDE.md` のモジュール構成: 不要（ファイルの追加・削除なし）

## 作業項目

### Phase 1 — Red

- [x] `mod tests` に `effective_text_color` を足す
- [x] `toast_row_sits_below_the_bar_on_the_spacing_grammar` にボタンの文字の実効色の assert を足し、doc の一文を直す
- [x] 修正前の実装で、押せないケースが assert で赤になることを確かめる（実測: `押せない: ボタンの文字の色と不透明度` の assert で、left `[#E0_C0_A0_FF]`（name_color）/ right `[#70_70_70_FF]`（path_color）。押せる 3 ケースは通過）

### Phase 2 — Green

- [x] `toast_button_color` を新設する
- [x] `toast_button_galley` に `color` 引数を足す
- [x] `draw_toast_button` の `theme` 引数を `color` に替え、色の選択を消す（doc を合わせる）
- [x] `bar_rows_ui` で色を 1 回求めて両方へ渡す

### Phase 3 — 検証

- [x] カテゴリ A を `npm run verify:tree` で回し、すべて緑であることを確かめる（R2 の sha `cf23c76b` で green）

#### ラウンドの記録

- R1 — sha `7048031d` / ツール green（A・E・F、warnings なし） / 3a の check: /dry-check（色の選択の重複は残らない）・/symmetric-check（押せる/押せないの両分岐を検査が縛る）で指摘 0 / 委譲の指摘 4 件（High 1・Low 3）→ 直した 1（High-1: 検査の doc「不透明度で淡くしない」が過大。egui の `Painter::transform_shape` は頂点色を書き換え、`opacity_factor` と `TextFormat` は変えない。頂点色を読む補助は作らず、doc を見る範囲へ弱めた）・残した 3（Low-1 doc の「淡色」の言い回し・Low-2 新しい doc 行が呼び出し元の写し・Low-3 `enabled` と `color` が独立した引数。いずれも挙動を変えない） / 変異: 生き残り 2 — M4b（意図した対照）・M6（`multiply_opacity(0.5)`。High-1 と同じ穴で、doc を弱めて受容） / 実地の確かめ: egui の fallback の挙動を tessellator のソースと M1 で確認、`cargo test -p snotra -q toast` を実行
- R2 — sha `cf23c76b` / ツール green（A・E・F、warnings なし） / 3a の check: 修正は doc だけで、トリガーに新しく当たるものなし（/dry-check・/symmetric-check の結論は変わらない） / 委譲: High-1 は M6 を当て直して解消を確認、新しい指摘 1 件（Low-4: ヘルパの doc「淡くした文字は測れない」は、色を override・fallback で付ける実装なら測れるので控えめすぎる。誤って通す向きではなく、挙動を変えないので残した） / 変異: M1・M2 赤（assert）、M5 緑（実効色で測れている）、M6 は宣言した範囲どおり生き残り、M5+M6 は赤 / 実地の確かめ: doc の egui の挙動を `transform_shape` → `adjust_colors` のソースで確認 / 軸の違うレビュー: 該当なし — (1) 委譲の所見は High を委譲先が示した案 b で直し、Low は skill の「挙動を変えない指摘」の規則で残した（主が独自の裁定で退けた所見は無い）(2) 安全機構・回復機構を足していない (3) 規範・ADR の前提を変えていない

## 未確定（実装前に潰す）

（調査で解消した。下の 2 件は解消済みの記録）

- [x] egui 0.37 の `Painter::galley` の fallback が `TextFormat` に色を持つ section に効かないか — `egui-0.37.0/src/painter.rs` の doc と `epaint-0.37.0/src/tessellator.rs` の `PLACEHOLDER` 判定で確認。効かない（issue の機序どおり）
- [x] 修正の方式 — galley を描く色で作る方式を採る。override 方式は galley の `TextFormat` の色と描く色の食い違いを残し、他の描画箇所（すべて「作った色 = 描く色」。`workspace/research.md` の全数表）と形が揃わないため却下

## 承認

- [x] 自己承認 — 2026-12-12 / 仕様変更: なし — `SPEC.md` と `visual.rs` の `//!` の記述に合わせるバグ修正で、`SPEC.md` を変更ファイルに含まない / 戻せない変更: なし — 永続形式・識別子/キー形式に触れない（描画の色だけ） / 人の裁定: なし

## セルフレビュー

- リスク: 通常（永続化・並行性・状態遷移・ガバナンス・網羅性のいずれにも当たらない。描画 1 か所の色の配線）
- plan-review: 該当なし（通常リスク）
- エージェント数: 1（3b の敵対的調査のみ）
- 要対処: 1 件 — 3b の ⚠️3 を受け、検査に `opacity_factor == 1.0` の assert を足した
- 未検証: 幅が色に依らないことはソースの読みだけ。実装後に、押せないケースの既存の矩形 assert が緑であることで実測する（不変条件に記載）
- check スキル: /dry-check（色の選択 `if enabled { name_color } else { path_color }` の重複は `draw_toast_button` 内の 1 か所で、`toast_button_color` へ移すので残らない。テストの期待値の同形の分岐は、検査を実装から独立させるため意図して関数を呼ばない）、/symmetric-check（押せる/押せないの両分岐を同じ検査で縛る。`name_color` と `path_color` の取り違え（swap）は、分岐を逆にする変異で全ケースが赤になることで検出する）
- 散文の全件列挙: 該当なし（通常リスク）

主エージェントの照合:

1. issue の全要件 → 受け入れ条件 1 は Phase 2、2 は Phase 1（Red の確認を含む）、3 は不変条件と既存 assert で対応
2. 境界条件 → 押せる（ボタン 1 つ・2 つ・status 行の下）/ 押せない（ボタン 2 つ。実運用の `Installing` と同じ組）の 4 ケース
3. 新しい状態・リソース・プロセス → なし
4. より単純な既存パターン → galley を描く色で作る形は、他の描画箇所すべてと同じ形
5. 壊してはならない不変条件 → 押せるときの描画（既存 assert）、クリック判定（`toast_buttons_report_the_clicked_action`）
