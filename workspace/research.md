# 調査: issue #1653 — 更新トーストの押せないボタンの文字が、控えめな色でなくテキスト色で描かれる

## issue の要約

- `ToastRow::buttons_enabled == false`（`UpdaterPhase::Installing` のときだけ。`notify.rs` の `toast()`）のとき、
  トーストのボタンの枠は `row.path_color`（ヒント文字色）で描かれるが、文字は `row.name_color`（テキスト色）のまま描かれる。
- 期待: 押せないボタンの文字も `path_color`。押せるボタンは従来どおり `name_color`。
- 判定: **バグ**（`SPEC.md` の記述に合わせる）。`SPEC.md` §11 の 5 色の役割（`SPEC.md:704`）は
  「ヒント文字色 = 控えめな文字（補助の文字・フォーカス枠・押せない状態）」、対応表の正本
  `src-tauri/src/egui_shell/visual.rs` の `//!`（46 行目）は「main・トースト｜本文・押せるボタン / 押せないボタン｜文字 / 控えめな文字」。
  どちらの文書も変えない。

## 原因（一次資料で確認済み）

- `src-tauri/src/egui_shell/view.rs` の `toast_button_galley`（200 行目付近）が
  `ui.painter().layout_no_wrap(label, font, theme.name_color)` で galley を作る。色は section の `TextFormat::color` に入る。
- `draw_toast_button`（165 行目付近）は `enabled` で `color` を選び、`rect_stroke` と
  `ui.painter().galley(pos, galley, color)` に渡す。
- egui 0.37.0 の `Painter::galley` の doc（`egui-0.37.0/src/painter.rs:527`）:
  「Any non-placeholder color in the galley takes precedence over this fallback color.」
  epaint 0.37.0 の tessellator（`epaint-0.37.0/src/tessellator.rs:2335`）は、頂点色が
  `Color32::PLACEHOLDER` のときだけ `fallback_color` に置き換える。
- よって `color` は枠線にしか効かず、文字は常に `name_color`。
- 版: `Cargo.lock` で egui / epaint とも 0.37.0。

## 関連するファイル・シンボル

- `src-tauri/src/egui_shell/view.rs`
  - `draw_toast_button`（ボタン 1 個の描画・クリック判定。`theme` は色の選択にだけ使う）
  - `toast_button_galley`（ボタン文字の galley。幅を `toast_layout` へ渡すため描く前に作る）
  - `bar_rows_ui`（642 行目付近で `toast_button_galley`、650 行目付近で `draw_toast_button` を呼ぶ。呼び出しは各 1 か所）
  - テスト `toast_row_sits_below_the_bar_on_the_spacing_grammar`（#1649。「押せない」ケースを既に持ち、枠の色を assert している）
  - テスト補助 `draw_column` / `texts` / `toast_buttons_below` / `toast_row`
  - テスト `toast_buttons_report_the_clicked_action`（ボタン矩形に交わる文字を取り出す書き方の先例）
- `src-tauri/src/egui_shell/notify.rs` — `ToastRow { kind, show_install, buttons_enabled }`
- `src-tauri/src/egui_shell/visual.rs` — `RowTheme`（`name_color` / `path_color` / `button_size`）と色の対応表（変更不要）

## 同じパターンの全数（`painter().galley(` と `layout_no_wrap(` を全 `.rs` で grep）

| 箇所 | galley を作った色 | 描くときの fallback | 一致 |
|---|---|---|---|
| `view.rs` `draw_toast_button` | `name_color` 固定 | `enabled` で `name_color` / `path_color` | **不一致（本 issue）** |
| `view.rs` `bar_rows_ui` のトースト本文 | `name_color`（`TextFormat`） | `name_color` | 一致 |
| `view.rs` 1196 行付近（folder hint の幅の計測） | `name_color` | 描かない（幅だけ） | 対象外 |
| `results_view.rs` 433 行付近（名前 1 行） | `name_color` | `name_color` | 一致 |
| `results_view.rs` 443・453 行付近（パス） | `path_color` | `path_color`（458・480 行付近） | 一致 |
| `results_view.rs` 479 行付近（名前 2 行） | `name_color` | `name_color` | 一致 |

ほかの crate（`snotra-settings` など）に `painter().galley(` / `layout_no_wrap(` の出現は無い（同じ grep で 0 件）。
`painter().text(` / `painter.text(`（`view.rs` の status 行、`snotra-settings/src/app.rs`・`snotra-settings/src/tabs/visual.rs`）は、
egui の `Painter::text` が同じ色で layout して描くので、構造上食い違わない（3b の所見で表へ追加）。
override 系の API（`galley_with_override_text_color` / `override_text_color`）の使用は 0 件。
不一致は本 issue の 1 か所だけ。

## 再利用できる既存のパターン

- テストの文字の色の読み方: `status_row_sits_right_below_the_bar_on_the_spacing_grammar` などが
  `t.galley.job.sections[0].format.color` を assert している。
- ボタンの文字の取り出し方: `toast_buttons_report_the_clicked_action` が、ボタン矩形に交わる `TextShape` を取る。

## 技術的な制約

- 文字の実効色は `TextShape` の 3 つの値で決まる: `override_text_color`（`Some` なら全文字を上書き）、
  `galley.job.sections[i].format.color`、`fallback_color`（format の色が `PLACEHOLDER` のときだけ）。
  `format.color` だけを assert すると、`galley_with_override_text_color` で直した実装を偽陰性で落とす。
  実効色で測れば修正の方式に依らない。
- galley の幅は色に依らない（色は `TextFormat` の見た目の属性で、レイアウトには関わらない）。押せないときの
  ボタンの幅・位置は変わらない。
- 押せるとき: galley の色も fallback も `name_color` のまま → 描画は変わらない。

## 修正の方式の比較

1. galley を描く色で作る（`toast_button_galley` に色を渡す）— issue の推奨。幅の計算と描画で同じ galley を使い続けられる。
2. `painter().galley_with_override_text_color` で描く — 1 行で済むが、galley の `TextFormat` の色と
   描かれる色が食い違ったまま残り（shape のデータを読む検査が誤読しうる）、他の箇所（すべて「作った色 = 描く色」）と形が揃わない。

→ 1 を採る。色の選択（`enabled` → `name_color` / `path_color`）は 1 か所に置き、galley と枠の両方へ同じ値を渡す。

## 未解決の疑問

- なし（egui の意味論はソースで確認済み。画素ではなく shape のデータで測る点は #1649 の検査の流儀どおり）。

## 敵対的調査（3b）の結果と採否

出力: `workspace/adversarial-1653.txt`（sonnet 1 体）。壊せた主張は 0 件。測定環境（`Cargo.lock` の egui/epaint 0.37.0・
`[patch]` なし・レジストリの版が 1 つだけ・`draw_column` が本番の `bar_rows_ui` を直接呼ぶ）も一致。

壊せなかった主張: fallback の意味論（tessellator の `PLACEHOLDER` 置き換え）・幅が色に依らない（キャッシュは色込みでハッシュするが
幅は同じ）・食い違いは 1 か所だけ・実効色の決め方（`TextShape` のフィールド名と型も 0.37.0 と一致）・
`buttons_enabled == false` は `Installing` だけで、そのとき `show_install == true`（既存テストの「押せない」ケースは実運用と同じ分岐）・
`SPEC.md` / `visual.rs` の `//!` は変更不要・その他（呼び出し各 1 か所・テストの先例・方式比較）。

⚠️ の所見と採否:

1. 幅が色に依らないことはソースを読んだだけ — 採る。計画の不変条件で、押せないケースの既存の矩形 assert が緑であることを実測の裏付けにする（既に計画にある）
2. 全数表に `painter().text(` が無い — 採る。上の全数表の注記へ足した（結論は変わらない）
3. 実効色の検査で `opacity_factor` を縛らないと、opacity を使う修正を素通しする — 採る。計画の検査で `opacity_factor == 1.0` も assert する
4. 「押せないのは `Installing` だけ」は現状の観測 — 採る（記録のみ）。検査は `buttons_enabled` を直接組んで描くので、phase が増えても検査の意味は変わらない

