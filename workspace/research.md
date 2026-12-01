# 調査: issue #1578 検索 UI の色のルールを整理する（キーの役割・派生・コントラスト）

起点: `origin/main` = e1a3d734（#1577 マージ後）。ブランチ `feat/search-ui-color-roles`。

## issue の要約

検索 UI（main / results）の色の規範は SPEC §11 の「色は config `[visual]` から取る・UI ライブラリの既定色に委ねない」だけで、
どの面がどのキーをどう使うかはコードに散らばっている。問題は 4 つ:

1. results のスクロールバーが egui 既定の暗いテーマ色のまま（Paper でも暗灰色）
2. Solarized で入力欄の文字選択が見えない（`selected_row_color` = `input_background_color` = `#073642`）。results の選択行も背景との差がわずか
3. 1 キーが性質の違う役割を兼ねる（`hint_text_color`: 控えめな文字・フォーカス枠・押せないボタン / `selected_row_color`: results 選択行・入力欄の文字選択）
4. 派生の規則が無い（50% 係数・角丸がリテラルで面ごとに散る）

受け入れ条件（案）: 全要素の色が config 値か決まった派生（egui 既定色が残らない・スクロールバー含む） / 4 プリセットで選択帯がその下の面と見分けられる / 対応と派生の規則が 1 か所にあり SPEC §11 がそこを指す。範囲外: 設定画面のデザイン体系。

ユーザーの指示（起動時の引数）: 「超一流の UI/UX デザイナーが Snotra をイメージしてやりきってほしい」——issue の「決めること」5 点の裁定を委ねられた、と読む。

## 関連するファイル・シンボル（grep で実在を確認済み）

- `src-tauri/src/egui_shell/visual.rs` — `VisualSnapshot`（`background` / `input_bg` / `selection` / `hint` / `row: RowTheme`）、`RowTheme`（`name_color` / `path_color` / `selection` / `hover` ほか）、`visual_snapshot()`（純関数・`mod.rs` の `read_visual` から config の read guard 内で毎フレーム呼ばれる）、`hex_or()`（パーサは `Color32::from_hex` 1 本・#802）。`hover: selection.gamma_multiply(0.5)` がここにある
- `src-tauri/src/egui_shell/view.rs`
  - `InputVisuals { input_bg, selection, hint }` と `search_input_ui()` の入口で `ui.visuals_mut()` に 3 値（`extreme_bg_color` / `selection.bg_fill` / `weak_text_color`）を適用（#949・#751）。キャレット・IME 下線は `text_color`（#1577）
  - `search_input_frame()` — 枠は自前。フォーカス中だけ `weak_text_color`（= hint）で 1px
  - status 行: `rect_filled(.., input_corner_radius, visual.input_bg)` + 文字 `visual.hint`
  - `draw_toast_button()` — 押せる `theme.name_color` / 押せない `theme.path_color`、角丸 `4.0` リテラル
- `src-tauri/src/egui_shell/results_view.rs`
  - `draw_result_row()` — 選択 `rect_filled(rect, 4.0, theme.selection)`、ホバー `theme.hover.gamma_multiply(hover_progress)`
  - `draw_icon_fallback()` — フォルダ `name_color` / ファイル `path_color` を `linear_multiply(0.5)`、角丸 `2.0`
  - `results_list_ui()` — `egui::ScrollArea::vertical().show(..)`。**visuals を一切書かない**（results ウィンドウ全体で `visuals_mut` / `set_visuals` の呼び出しは 0 件）
- `snotra-core/src/config/schema.rs` — `VisualConfig` の 5 色キーと `default_*_color()`、`CustomTheme`、`ThemePreset`
- `snotra-settings/src/tabs/visual.rs` — `PRESETS`（4 プリセットの hex リテラル）、`apply_preset()`（**リテラルを `config.toml` へ写す**）、`preset_matches()`（5 色を `eq_ignore_ascii_case` で比較してカードを強調）、テスト `default_config_matches_obsidian_preset`
- `SPEC.md` §11（691 行〜）: 規範「色は config `[visual]` から取る」、as-built 706 行（入力欄の枠に hint を使う理由に Solarized を挙げる）、711 行（ホバー = `selected_row_color` の 50%）、§? 232–234 行（結果行のホバー）
- `scripts/visual-check-colors.ps1` — 背景色と入力欄色だけを宣言してヒストグラムで判定。選択帯・hint は宣言に含めない（本変更で前提は崩れない見込み・要確認）

## egui 0.37.0 の事実（`~/.cargo/registry/src/*/egui-0.37.0/` を直接読んだ）

- **スクロールバー**（`containers/scroll_area.rs` 1585–1660）: 既定 `ScrollStyle::floating()` は `foreground_color: true`。つまみ = `visuals.widgets.{inactive|hovered|active}.fg_stroke.color`（ホバー・ドラッグで切替）、トラック = `visuals.extreme_bg_color`。休止中の不透明度は 0（ホバーで現れる）。角丸 = `widgets.*.corner_radius`
- **選択中の文字色**（`text_selection/visuals.rs:39-40`）: 選択帯 = `visuals.selection.bg_fill`、**選択範囲の文字 = `visuals.selection.stroke.color`**。製品はこの値を書いていない → **入力欄で選択した文字は egui 既定の水色（#C0DEFF 系）で描かれる**。issue の表に無い 2 つ目の既定色の漏れ（Paper では `#d0d0d0` の帯に水色の文字）
- #1577 が `selection.stroke` を書かなかった理由は「egui 既定の枠がフォーカス枠にも同じ値を使う」ことだった（コミット本文と `search_input_frame` の doc）。#1577 で枠は自前（`TextEdit::frame`）になり、`text_edit/builder.rs` は `selection.stroke` を参照しない（grep 0 件）。**理由はもう当たらない**。他の参照（`style.rs:366` の selectable 系 `fg_stroke`、`progress_bar`）はこの view に無いウィジェット

## プリセットの実測（WCAG 相対輝度のコントラスト比・scratchpad の `contrast.mjs`）

| プリセット | 選択/背景 | 選択/入力欄 | 入力欄/背景 | 文字/選択 | hint/背景 | 文字/背景 |
|---|---|---|---|---|---|---|
| Obsidian | 1.83 | 1.45 | 1.26 | 6.11 | 3.73 | 11.17 |
| Paper | 1.54 | 1.38 | 1.12 | 12.24 | 5.74 | 18.88 |
| Solarized | **1.15** | **1.00** | 1.15 | 4.11 | 2.79 | 4.75 |
| Monokai | 1.61 | **1.19** | 1.36 | 8.64 | 3.03 | 13.94 |

## 再利用できる既存パターン

- `visual_snapshot()` が 1 フレームの全色を導く純関数（#673）。派生をここへ集めれば「1 か所」を満たす
- ホバー色を別キーにせず選択色から派生（#724）——「キーを増やさず派生で役割を分ける」前例
- `ui.visuals_mut()` を子 Ui 生成前に適用する順序（#949・#751）。results の `ScrollArea` も同じ形で適用できる（`item_spacing.y = 0.0` を同じ位置で書いている）
- 描かれた shape を集めて色を検査する kittest（`view.rs` の `search_input_frame_uses_theme_focus_ring_and_corner_radius` 系、`results_view.rs` の `kittest_row_pitch_equals_row_height`）

## 技術的な制約

- **プリセットのリテラルを変えても既存利用者は直らない**: `apply_preset` は値を `config.toml` へ写すので、Solarized 利用者の config は `#073642` のまま。しかも値を変えると `preset_matches` がその利用者のカードを強調しなくなる。→ 描画時の派生で直すのが筋
- **4 プリセットの検査の置き場所**: `PRESETS` は `snotra-settings`、派生は `src-tauri`。どちらも bin で互いを参照できない。両者が依存する `snotra-core`（egui 非依存）に、解析済み RGB を受け取る純関数を置けば、パーサは `Color32::from_hex` 1 本のまま（#802/#680）。`PresetDef` の型は変えない（#826）
- `visual_snapshot` は config の read guard 内で走る——派生は確保ゼロの算術に限る（`read_visual` のコメント。`DEFAULT_VISUAL` の doc は「engine の guard」と誤記・3b の B1）
- 8 桁 hex は premultiply される（`background_color_premultiplies_alpha_rather_than_ignoring_it`）。半透明の選択色を補正すると premultiply の不変条件（rgb ≤ a）を崩しうる
- 新しいキーを足すと永続形式・`CustomTheme`・4 プリセット・設定 UI・`preset_matches` に波及（`/persistence-check` 対象）

## 未解決の疑問（→ 計画の未確定／裁定へ）

- 新キーを足すか、派生で解くか（裁定）
- 「見分けられる」の閾値（裁定・Monokai の入力欄 1.19 を直す対象に含めるか）
- 描画色が設定画面のスウォッチと食い違うことを許すか（裁定）
- SPEC に対応表を置くか、`visual.rs` を正本にするか（裁定）
- 角丸リテラル（4・2）の整理を範囲に含めるか

## 敵対的調査の反映

全文: `workspace/adversarial-1578.txt`。sonnet 1 体。

壊せた項目と採否:

- **B1（採る）** 「`visual_snapshot` は engine の guard 内で呼ばれる」は呼称の誤り。実際は `mod.rs` の `read_visual` → `read_config` の config の read guard の中（自分で `read_visual` を読んで確認）。`visual.rs` の `DEFAULT_VISUAL` の doc も「engine の guard 内」と書いており、研究はそれを写した。帰結（guard 内は確保ゼロの算術まで）は変わらない。`visual.rs` を触るので、その doc も直す
- **B2（採る）** `selection.stroke` を書くと、`view.rs` のテスト `search_input_frame_uses_theme_focus_ring_and_corner_radius` が「egui 既定のまま」を assert しているので落ちる（自分で読んで確認）。同じ不変条件が `search_input_ui` のコメント（「selection.stroke は書かない」）と `search_input_frame` の doc にある。3 か所を同じ変更で反転させる
- **B3（採る）** `scripts/visual-check-colors.ps1` は背景と入力欄背景だけを seed・宣言し、results の判定は背景色の 50% 下限。選択帯・スクロールバー・ホバーの派生を変えても偽緑・偽赤にならない

壊せなかった項目: results に visuals の設定が無いこと（製品で visuals を書くのは `search_input_ui` だけ・`system_theme` を積むコードも無く Dark のまま）／egui のスクロールバーの色の出所／`text_edit/builder.rs` が `selection.stroke` を読まないこと／preset 名から色を再導出する経路が無いこと（実環境の config は `preset = "solarized"` で選択行色 = 入力欄色 = `#073642`。症状がそのまま再現する値）／実測表（小数 2 桁まで一致）／`snotra-core` が egui 非依存で、`src-tauri` と `snotra-settings` が互いに依存しないこと／SPEC の該当行の現状。

⚠️ の扱い:

- W1（つまみは明るい灰色・トラックはほぼ黒・休止中は不可視）— 記述の精度の話。計画の kittest はポインタを置いて可視にしてから測るので影響しない
- W2（8 桁 hex の利用者の実例なし）— 半透明は素通しにするので、補正の正しさの問題にならない。テストで固定する
- W3（core に純関数を置くことと #826/#802/#680 の整合）— #826 は `PresetDef` の型を変えない判断、#802/#680 はパーサを 1 本にする判断。core の関数は解析済み RGB を受け取り、`PresetDef` に触れないので両立する（各 doc の記述から判定）
- W4 追加の実測: hint/入力欄は Obsidian 2.97 / Paper 5.13 / Solarized 2.42 / Monokai 2.23。フォーカス枠（hint 色）が入力欄に対して 3:1（WCAG 1.4.11 の非文字要素）を満たすのは Paper だけ。**本 issue の受け入れ条件の外**（枠の色は #1577 で決めたばかりで、選択の見分けとは別の判断）。計画の「範囲外」に記録し、別 issue の候補として報告する
- W5（results の root Ui で `visuals_mut` が間に合うか）— `results_list_ui` は `item_spacing.y` を同じ位置で書いており、その位置が効くことは `kittest_row_pitch_equals_row_height` が縛っている。同じ位置へ置けば同じ機序で届く。kittest の変異で最終確認する
