# #1578 変更範囲の独立導出（読み取りのみ）

## (a) issue

#1578「検索 UI の色のルールを整理する（キーの役割・派生・コントラスト）」。
基準: worktree HEAD e1a3d734（feat/search-ui-color-roles）。egui 0.37.0（`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/egui-0.37.0/src`、以下 `E/`）。
製品コードは編集していない。

## (f) 計画文書を目にしたか

目にしていない。`workspace/` 配下で読んだ・開いたファイルは無い（このファイルへの Write だけ）。grep/sed の対象は `src-tauri/src/egui_shell`・`src-tauri/clippy.toml`・`src-tauri/CLAUDE.md`・`snotra-core/src/config`・`snotra-settings/src/tabs/visual.rs`・`snotra-settings/{CLAUDE.md,SETTINGS-DESIGN.md}`・`snotra-egui-runtime/src`・`snotra-egui-raster/src`・`SPEC.md`・`docs/{architecture,build-commands,glossary}.md`・各 crate の `Cargo.toml`・`package.json`・egui ソースに限った。

---

## (c) egui 既定色が描画へ漏れている経路（main / results）

前提（漏れの「既定」が何か）: runtime は `RawInput::system_theme` を設定しない（`snotra-egui-runtime/src` に `system_theme` の出現 0 件）。egui の `Options` は `theme_preference` 既定 System・`fallback_theme: Theme::Dark`（`E/memory/mod.rs:331-332`）なので、両ウィンドウの global style は `Visuals::dark()`。製品が global style を書くのは `apply_exact_hit_test_style`（`view.rs:569-573`、`interact_radius` のみ・色なし）だけ。results は visuals を 1 つも書かない（`results_view.rs` に `visuals_mut` 0 件）。

### 漏れ 1【main・入力欄】選択中の**文字の色**が egui 既定のまま
- egui: `paint_text_selection` が選択範囲のグリフ頂点色を `visuals.selection.stroke.color` で上書きする（`E/text_selection/visuals.rs:39-40, 86-88`）。呼び出しは `E/widgets/text_edit/builder.rs:982-988`（フォーカス中・`cursor_purpose` が Selection のとき）。
- 既定値: `Selection::dark().stroke = Stroke::new(1.0, rgb(192,222,255))`（`E/style.rs` の `Selection::dark`、1700 行台）。
- 製品: 書いていない。しかも**意図して書かない**と明記し、テストで固定している——`view.rs:316-317`（「selection.stroke は書かない」）、`search_input_frame` の doc（`view.rs:411-414`）、テスト `search_input_frame_uses_theme_focus_ring_and_corner_radius` の `assert_eq!(visuals.selection.stroke, egui::Visuals::dark().selection.stroke, "選択中の文字色を書き換えている")`（`view.rs:2031-2035`）。
- 影響: Paper（選択帯 `#d0d0d0`）で選択文字が淡い水色 (192,222,255) になり、ほぼ読めない。issue の表（「入力欄の中の文字選択帯 = selected_row_color」）にこの行は無い＝issue 本文の「現状の色の出所」表から漏れている経路。

### 漏れ 2【results】スクロールバーのつまみ（handle）
- egui: `E/containers/scroll_area.rs:1586-1604` で状態に応じて `visuals.widgets.{active,hovered,inactive}` を選び、`scroll_style.foreground_color` が真なら `fg_stroke.color`、偽なら `bg_fill` を handle 色にする（`:1637-1641`）。角丸は `visuals.corner_radius`（同 WidgetVisuals、`:1653-1657`）。
- 既定: `ScrollStyle::default() = floating()`（`E/style.rs:589-592, 648-657`）で `foreground_color: true`。よって handle = `widgets.inactive.fg_stroke.color` gray(215) / hovered gray(245) / active WHITE（`Widgets::dark`）。角丸 6。dormant 不透明度 0（ホバーするまで見えない）、active 0.6、interact 1.0。
- 製品: `results_list_ui`（`results_view.rs:484-530`）は `ui.spacing_mut().item_spacing.y = 0.0` だけを書き、visuals も `spacing.scroll` も書かない。

### 漏れ 3【results】スクロールバーの溝（track 背景）
- egui: `ui.visuals().extreme_bg_color.gamma_multiply(background_opacity)`（`E/containers/scroll_area.rs:1643-1650`）。
- 既定: `extreme_bg_color = gray(10)`（`E/style.rs:1623`）。floating の不透明度は dormant 0 / active 0.4 / interact 0.7。
- 製品: results は `extreme_bg_color` を書かない（main は `search_input_ui` で書くが別 Context・`view.rs:691` の通り影響外）。

### 漏れ 4（実害なし・⚠️ 条件付き）【results】ScrollArea の端のフェード
- egui: `paint_fade_areas_impl`（`E/containers/scroll_area.rs:1706-1782`）が `ui.stack().bg_color()` を `gamma_multiply` したグラデーションを描く。`fade.strength` 既定 0.5（`E/style.rs:804-807`）。
- `UiStack::bg_color` は祖先の `Frame::fill` を合成し、無ければ `TRANSPARENT`（`E/ui_stack.rs:302-314`）。root Ui はフレームなし（`E/context.rs:1043-1045`）、results は Frame を挟まないので現状は透明＝見えない。
- ⚠️ results に `Frame` の fill を足すとその色（config 由来なら規範内）で描かれ始める。色の出所としては config に従うので「既定色の漏れ」ではないが、新しい描画要素が増える経路として記録。

### 漏れ 5（⚠️ debug ビルドのみ）ID 衝突警告
- `Options::warn_on_id_clash = cfg!(debug_assertions)`（`E/memory/mod.rs:347`）。衝突時に `global_style().visuals.error_fg_color` で描く（`E/context.rs:1435-1470`）。release では描かれない。issue の範囲に入れるかは判断が要る（製品の release 描画には出ない）。

### 漏れ 6（⚠️ 下地・フォールバック）runtime の `CLEAR_COLOR`
- `snotra-egui-runtime/src/renderer.rs:14,22-27`: `set_clear_color` を呼ばないフレームは `0x282828`。両 view は毎フレーム呼ぶ（`view.rs:683`、`results_view.rs:573`、results は早期 return より前）。現状は漏れていない。`CLEAR_COLOR` は egui 既定ではなく自前リテラル（config 既定と一致を `window_coordinator.rs` の `runtime_fallback_matches_config_default_background` が固定）。

### 漏れていないことを確かめた経路（根拠つき）
| 経路 | egui が読むもの | 製品の手当て |
|---|---|---|
| TextEdit の塗り・枠線・角丸 | `TextEditStyle.atom_layout.frame`（既定は `text_edit_bg_color` / `selection.stroke`（Active）/ `widgets.*.bg_stroke` / `widgets.*.corner_radius`・`E/theme/default_style.rs:113-162`） | `.frame(search_input_frame(..))` で丸ごと差し替え（`builder.rs:695-697` の `if let Some(frame)`）。塗り = `text_edit_bg_color()` = 書いた `extreme_bg_color`、枠線 = `weak_text_color()` or TRANSPARENT（`view.rs:428-439`） |
| 入力文字 | `text_color.or(override_text_color).unwrap_or(text_style.color)`（`builder.rs:552-554`） | `.text_color(params.text_color)`（`view.rs:397`） |
| hint 文字 | `TextEditStyle.hint_text_color = visuals.weak_text_color()`（`default_style.rs:159`）を `map_texts` で強制（`builder.rs:734`） | `weak_text_color = Some(hint)`（`view.rs:296`） |
| 選択帯（背景） | `selection.bg_fill`（`text_selection/visuals.rs:39`） | `view.rs:295`（ただし値は `selected_row_color` → Solarized で入力欄背景と同色＝問題 2） |
| キャレット | `text_cursor.stroke`（`text_selection/visuals.rs` の `paint_cursor_end`） | `view.rs:318`（color のみ。width・blink は既定＝色ではない） |
| キャレットのプレビュー | `text_cursor.preview`（既定 false・`builder.rs:860-869`）。真でも同じ `text_cursor.stroke` | 該当なし |
| IME 下線 | `ime_composition.{active,inactive}_underline_stroke`（`text_selection/visuals.rs` 168-169 行付近） | `view.rs:313, 319-321`（`legacy_visuals=false` なので選択帯経路は通らない） |
| prefix/suffix | `prefix_suffix_color = visuals.text_color()`（`default_style.rs:160`） | 製品は prefix/suffix を使わない |
| AtomLayout の既定文字色 | `fallback_text_color.unwrap_or(visuals.text_color())`（`E/atomics/container_atom.rs:142-143`） | hint atom は色を明示済み、本文は layouter の色 → 未使用 |
| `ui.interact`（背景ドラッグ・toast ボタン） | 描画なし（ヒットテストのみ） | toast ボタンは `rect_stroke` / galley に色を明示（`view.rs:178-196`） |
| status 行・toast 本文 | painter 直描画 | 色を明示（`view.rs:1052-1063, 1138-1158`） |
| results の行（帯・ホバー・名前・パス・アイコン代替） | painter 直描画 | 色を明示（`results_view.rs:379-384, 394-401, 415-470, 534-543`） |
| tooltip / popup / context menu / disabled（`fade_out_to_color`）/ `set_opacity` / Label / Button | — | 製品の egui_shell に出現 0 件（grep `on_hover|tooltip|context_menu|Popup|add_enabled|disable()|set_opacity|ui.label|Button::`） |
| TextEdit 内部の ScrollArea | 0.37 の TextEdit builder は ScrollArea を作らない（言及はコメントのみ・`builder.rs:597, 779`。ScrollArea を使うのは `completion.rs` の CompletionPopup で、製品は不使用） | — |
| ドラッグ中の見た目 | main の背景 `Sense::drag()` は描画を伴わない。results のスクロールバーのドラッグ中は漏れ 2 の `widgets.active` 経路 | 漏れ 2 に含む |

⚠️ 前提への依存: 漏れ 1〜3 の「既定値」は `Visuals::dark()`。runtime が将来 `system_theme` を渡すと、OS がライトのとき `Visuals::light()` の値へ黙って変わる（漏れであることは同じ）。

---

## (b) 変更ファイルと各シンボル（コードから導出）

### 必須（受け入れ条件 1: 既定色を残さない）
1. `src-tauri/src/egui_shell/visual.rs`
   - `VisualSnapshot` / `RowTheme`: 不足する派生色のフィールドを足す（スクロールバーの handle（3 状態）・track、入力欄の選択文字色、選択帯を下の面と見分けるための派生。どれを足すかは「キーの役割」の決定次第）。
   - `visual_snapshot`: 派生の規則を集約（現状 `hover: selection.gamma_multiply(0.5)` だけがここにあり、他の派生——IME 下線 `linear_multiply(0.5)`、アイコン代替 `linear_multiply(0.5)`、toast の押せないボタン = hint——は描画側に散っている）。
   - `//!` とフィールド doc（「正本」の宣言を置くならここ。issue は候補として `visual.rs` を名指し）。
   - tests: `hover_color_derives_from_selected_row_color_at_half_opacity` ほか、プリセット検査を置くならここ（下の (b-3)）。
2. `src-tauri/src/egui_shell/results_view.rs`
   - `results_list_ui`: `ScrollArea::vertical()` の構築前に `ui.visuals_mut()` で `widgets.{inactive,hovered,active}.fg_stroke.color`（foreground_color=true のため）と `extreme_bg_color` を書く。代案: `ui.spacing_mut().scroll.foreground_color=false` にして `bg_fill` 側を書く、または `ScrollArea::scroll_bar_visibility` で消す（SPEC §4 の 200 行目が「超過時はスクロールバーを表示する」と定めるので消すのは仕様変更）。⚠️ 角丸（`widgets.*.corner_radius` 既定 6）も issue の「角丸の規則」に入れるなら同じ場所。
   - 引数: `results_list_ui` が受け取るテーマ（現 `&RowTheme`）にスクロールバー色が載っていないので、`RowTheme` を拡張するか別引数を足す（`ResultsView::update` の呼び出し `results_view.rs:651-661` も）。
   - `draw_result_row`（帯 `rect_filled(rect, 4.0, theme.selection)`・ホバー `theme.hover.gamma_multiply(hover_progress)`）、`draw_icon_fallback`（`col.linear_multiply(0.5)`・角丸 2.0）: 派生規則を `visual.rs` へ寄せるなら値の出所が変わる。
   - tests: RowTheme を組むフィクスチャ（`results_view.rs:743-747` 付近、`Color32::WHITE/GRAY/DARK_BLUE/DARK_GRAY`）はフィールド追加で compile-fail → 追随。
3. `src-tauri/src/egui_shell/view.rs`
   - `search_input_ui`: `visuals.selection.stroke.color` を書く（漏れ 1）。`InputVisuals` にフィールドを足すか、`SearchInputParams` 側に載せる（現状 `text_color` は Params 側にある）。選択帯の色（`selection.bg_fill`）を Solarized で見分けられる値へ（キーの決定次第で `InputVisuals::selection` の出所が変わる）。
   - `search_input_frame`: doc（`selection.stroke` を書かない理由）を書き換え。枠線色の出所（hint）が役割の再定義で変わりうる。
   - `draw_toast_button`: 押せない状態 = `theme.path_color`（= hint）、枠 `Stroke::new(1.0, ..)`・角丸 4.0。派生の規則に入れるなら出所が変わる。
   - `SearchWindowView::update` の `InputVisuals` 構築（`view.rs:877-881`）と status 行（`view.rs:1052-1063`）。
   - tests: `search_input_frame_uses_theme_focus_ring_and_corner_radius`（selection.stroke の assert が偽になる）、`test_visuals()`（`InputVisuals` にフィールドが増えれば追随）、`ui_visuals_mut_reaches_child_ui_in_the_same_pass` / `search_input_ui_applies_theme_values_to_child_ui_in_the_first_pass`（「3 値」の組を見る検査。値が増えるなら対象を広げる）。

### 受け入れ条件 2（4 プリセットで選択帯が見分けられる）
4. 保証の手段（2 案、併用可）
   - (A) **データ**: `snotra-settings/src/tabs/visual.rs` の `PRESETS` の Solarized `selected: "#073642"` を変える。⚠️ 永続化の影響あり: 既存ユーザーの `config.toml` は `selected_row_color = "#073642"` を保持しているので直らず、しかも `preset_matches` が偽になり、Solarized カードが強調されず「カスタムテーマとして保存」ボタンが出る（`visual.rs:87-93`）。`/persistence-check` の対象。
   - (B) **派生**: `visual_snapshot` で「下の面と見分けられない」ときに選択帯を派生させる（例: text 方向へ混ぜる）。config が任意値（カスタムテーマ・手書き）でも効き、既存の Solarized 利用者も直る。永続形式は不変。
   - 数値（WCAG コントラスト比で概算。私が計算・閾値は未決定）: sel/bg（results）= Obsidian 1.83 / Paper 1.54 / Solarized 1.15 / Monokai 1.61。sel/input_bg（入力欄の文字選択）= 1.45 / 1.38 / **1.00** / 1.19。⚠️ Monokai の 1.19 も「見分けられる」と言えるかは閾値次第。
5. 検査の置き場所（crate の依存から）
   - 依存: `src-tauri` → `snotra-core`, `snotra-egui-runtime`, `egui`。`snotra-settings` → `snotra-core`, `egui`, `snotra-egui-raster`。**`src-tauri` と `snotra-settings` は互いに依存しない**（両 `Cargo.toml` の `[dependencies]` を確認）。`snotra-core` は egui に依存しない。
   - `PRESETS` は `snotra-settings` の private const。色の派生（`visual_snapshot`）は `src-tauri`。ゆえに「4 プリセット × 実際の派生」を 1 つの検査で測るには、**プリセットの色表を `snotra-core` へ移す**（`ThemePreset` は既に `snotra-core/src/config/schema.rs:373` にある。例: `ThemePreset` に色 5 本を返す関数／`pub const` 表）→ `snotra-settings` の `PRESETS` はそれを参照、`src-tauri/src/egui_shell/visual.rs` の tests が全プリセットに `visual_snapshot` を当てて述語を検査、が唯一の形。
   - 代案: `snotra-settings` の tests で hex だけを見る検査 → 派生（`src-tauri`）を通さないので、派生で保証する案 (B) を測れない。述語の写しも 2 か所になる。
   - ⚠️ 争点: `snotra-settings/CLAUDE.md:137` と `default_config_matches_obsidian_preset` の doc は「`PresetDef` の型を変えない（#826・利用者の裁定）」を記録している。表を core へ移すのが「型を変える」に当たるかは判断が要る（裁定の対象は色を `String` にする案であって所在ではない、と私は読むが確信は無い）。
   - 述語本体（「見分けられる」）は egui の `Color32` を受けるなら `src-tauri`（`visual.rs`）に置く。core に置くなら u8 RGB で書く必要がある。

### 受け入れ条件 3（規則を 1 か所に・SPEC §11 から指す）
6. `SPEC.md` §11（「見る目の規範」「as-built」）: 正本の所在を書き、as-built の色の記述を正本への参照へ寄せる（下の (d)）。
7. 新しいキーを足す場合だけ（issue「新しいキー」）: `snotra-core/src/config/schema.rs`（`VisualConfig`・`CustomTheme`・`default_*_color`・`impl Default for CustomTheme`）、`snotra-core/src/config/schema/tests.rs`、`snotra-core/src/config/tests.rs`、`snotra-settings/src/tabs/visual.rs`（`PresetDef`・`PRESETS`・`preset_matches`・`custom_theme_matches`・`apply_preset`・`apply_custom_theme`・`custom_theme_card`・`color_row` の並び・保存ボタン）、`snotra-settings` の i18n（`TrKey::Label*`）、`src-tauri/src/egui_shell/visual.rs`。`selected_row_color` を含むファイルは repo 全体（rs/ps1/psm1/toml/mjs）でこの 5 つ（`grep -l`）。SPEC §7 の設定項目一覧（`SPEC.md:368-369`）も。

### 触らない（と判断したもの）
- `snotra-egui-runtime` / `snotra-egui-raster`: 製品の色を決めていない（raster の色リテラルはすべて `#[cfg(test)]` 内。runtime は `CLEAR_COLOR` フォールバックのみ）。
- `window_coordinator.rs` `native_brush_color` / `read_background`: 背景色の変換だけで、新規の色を作らない。
- `src-tauri/clippy.toml`: results で `ui.visuals_mut()` を使う限り禁止メソッドに当たらない。`ctx.set_visuals` を使う設計にすると #751 の理由で禁止に当たる（results も run_ui 内）。

---

## 色リテラル・係数の全出現（製品コード、`#[cfg(test)]` を除く）

`#[cfg(test)]` の開始行: `visual.rs:135`・`view.rs:1387`・`results_view.rs:725`・`window_coordinator.rs:1492`・`icon_textures.rs:122`。これより前の行だけを数えた。

| 箇所 | 中身 | 性質 |
|---|---|---|
| `visual.rs:106` | `hover: selection.gamma_multiply(0.5)` | 派生係数（**gamma**） |
| `visual.rs:132` | `unwrap_or(egui::Color32::BLACK)` | 既定 hex まで parse 失敗したときの最後の落ち先（到達しない想定） |
| `view.rs:187` | `Stroke::new(1.0, color)`、角丸 `4.0`（`:184-189`） | toast ボタン枠 |
| `view.rs:178-186` | `color = enabled ? name_color : path_color` | 押せない = hint（兼用・問題 3） |
| `view.rs:321` | `params.text_color.linear_multiply(0.5)` | IME 未確定下線の派生係数（**linear**） |
| `view.rs:432` | `egui::Color32::TRANSPARENT` | 非フォーカス時の枠線（不可視） |
| `view.rs:438` | `Stroke::new(SEARCH_INPUT_STROKE_WIDTH /*1.0*/, stroke_color)` | 入力欄枠 |
| `view.rs:430` | `visuals.weak_text_color()` | フォーカス枠 = hint（兼用） |
| `view.rs:1052-1056` | `rect_filled(rect, input_corner_radius(..), visual.input_bg)` | status 行 |
| `results_view.rs:380` | `rect_filled(rect, 4.0, theme.selection)` | 選択帯・角丸 4 |
| `results_view.rs:383` | `theme.hover.gamma_multiply(hover_progress)`・角丸 4 | ホバー（gamma） |
| `results_view.rs:400` | `egui::Color32::WHITE` | アイコン画像の tint（恒等。テーマ色ではない） |
| `results_view.rs:542` | `rect_filled(r, 2.0, col.linear_multiply(0.5))` | アイコン代替・角丸 2（**linear**） |
| `icon_textures.rs:35` | `Color32::from_rgba_unmultiplied(c[0..4])` | PNG の画素デコード（テーマ色ではない） |
| `window_coordinator.rs:217-218` | `tauri::window::Color(r,g,b,0xff)` | ブラシ変換（alpha 固定） |
| `snotra-egui-runtime/src/renderer.rs:14` | `CLEAR_COLOR = 0x0028_2828` | フォールバック背景（漏れ 6） |

所見: 半透明の派生が `gamma_multiply`（ホバー）と `linear_multiply`（IME 下線・アイコン代替）で**混在**している。issue「派生のさせ方に規則がない」の具体例。`gamma_multiply` と `linear_multiply` は同じ 0.5 でも結果が違う。

---

## (d) 変更で偽になる散文・assert

方針次第で偽になるものも含む。確実に偽になるものに【確】を付けた。

### SPEC.md
- §11「見た目の規範」の「色は config `[visual]` から取る…UI ライブラリの既定色に委ねない」（`SPEC.md:700`）: 現状すでに偽（漏れ 1〜3）。直した後は真になる。正本への参照を足す場所。
- §11 の「テーマは `[visual]` の色セット（プリセット方式）。管理項目は背景色・入力欄背景色・テキスト色・選択行色・ヒント文字色・…」: キーを足すと偽。
- §11 as-built「検索入力欄の枠…`selected_row_color` を使わないのは、プリセットによっては入力欄の背景と同じ色だからである（Solarized）」: Solarized のデータを変える案 (A) なら偽。
- §11 as-built の hover 行「結果行のホバー色は `selected_row_color` から 50% 透明色として導出し…」と §4 の `SPEC.md:232-234`（同じ主張の写し）: 派生の規則を変えると偽。写しが 2 か所。
- §11 as-built「入力テキストは `text_color`・hint は `hint_text_color`」: 文字選択の文字色・選択帯の行が無い（表を置くなら追記）。
- §4 `SPEC.md:200`「超過時はスクロールバーを表示する」: スクロールバーを消す案なら偽（仕様変更）。
- §7 `SPEC.md:368-369`（設定画面の色の項目一覧）: キーを足すと偽。

### src-tauri/CLAUDE.md
- `:79-81`「main ウィンドウへ egui コンテナを足すときは visuals を自分で渡す」節の「テーマの 3 値（`extreme_bg_color` / `selection.bg_fill` / `weak_text_color`）」: `selection.stroke` 等を足すと【確】数が偽。results にも visuals 適用が入ると「main ウィンドウ」だけのスコープも不足。
- `:30` `visual.rs — テーマの 1 フレーム分の読み取り値と純粋な導出`: 色の対応の正本を置くなら記述を足す（偽にはならない）。

### view.rs（`//!`・doc・コメント・assert）
- `//!` `view.rs:9-13`「反映境界は 5 つ…本ファイルが直接呼ぶのは `ui.visuals_mut()` と `frame.set_clear_color` の 2 つ。前者の呼び出し点は `search_input_ui` の入口 1 か所」: 適用をヘルパーへ移すと偽。
- `//!` `view.rs:29-34`「style を経由する 3 値（…）と背景色は、どちらも同じフレームに届く」: 値の数が変われば偽。
- `InputVisuals` doc `view.rs:207-224`「テーマ 3 値」「3 フィールドは同型」: フィールドを足すと【確】偽。
- `search_input_ui` doc `view.rs:244-276`「テーマ 3 値の適用」「3 値の唯一の消費者」: 同上。
- `search_input_ui` 本体コメント `view.rs:284-290, 298-301, 314-317`（「上の 3 値とは性質が違う」「selection.stroke は書かない（理由は `search_input_frame` の doc）」）: 漏れ 1 を直すと【確】偽。
- `search_input_frame` doc `view.rs:409-427`（`selection.stroke` を書き換えると選択文字の色まで変わる、だから自前の枠／色は `weak_text_color` = hint、理由は SPEC §11 as-built）: 漏れ 1 を直すと前半の論理が反転（【確】）、役割の再定義で後半が偽になりうる。
- `update()` のコメント `view.rs:680-692`（「3 値」「唯一の消費者はその関数が描く `TextEdit`」「results ウィンドウは別 Context ゆえ影響外」）と `view.rs:869-876`（「現時点でこの区間に visuals を読む描画は無い」）: 値の数に依存。
- テスト `search_input_frame_uses_theme_focus_ring_and_corner_radius` の `assert_eq!(visuals.selection.stroke, egui::Visuals::dark().selection.stroke, "選択中の文字色を書き換えている")`（`view.rs:2031-2035`）とその doc（`view.rs:2020-2021`）: 漏れ 1 を直すと【確】落ちる。**このテストは egui 既定色が残ることを要件として固定している**。
- テスト `search_input_caret_and_ime_underline_use_text_color`（`linear_multiply(0.5)` を固定・`view.rs:2055-2070`）: 派生係数を統一すると偽。

### visual.rs
- `RowTheme::hover` doc `visual.rs:48-50`「選択色から 50% 透明色を導き、別の config キーを持たない（#724）」とテスト `hover_color_derives_from_selected_row_color_at_half_opacity`（`gamma_multiply(0.5)` を固定）: 派生の規則を変えると偽。
- `VisualSnapshot` のフィールド doc: `input_bg`「TextEdit / overlay 背景（main のみ使用）」、`selection`「選択色（main の `visuals.selection.bg_fill`）。行の選択帯は `row.selection` を使う」、`hint`「ヒント文字色（main の overlay）」: 役割の再定義・results への適用で偽になりうる。`input_bg` の「main のみ使用」は status 行も使うので現状でも「main」の範囲では真。
- `//!` 冒頭「テーマ（…色・font・padding…）の 1 フレーム分の読み取り値と、その純粋な導出」: 正本宣言を足すなら追記。

### results_view.rs
- `results_list_ui` doc `view.rs` との対比（「`ScrollArea` の構築より前に置くこと——visuals の適用点（`view.rs`）と同型の順序制約」`results_view.rs:506-508`）: results でも visuals を適用するなら、その順序制約の記述が 2 つ目の対象を持つ。
- `draw_icon_fallback` doc（「単色プレースホルダ」）: 偽にはならない。

### snotra-settings
- `snotra-settings/CLAUDE.md:137`（`PRESETS` の型を変えない・`default_config_matches_obsidian_preset`）: 表を core へ移す案で書き換えが要る（⚠️ 争点）。
- `tabs/visual.rs` の `default_config_matches_obsidian_preset` doc（「`PresetDef` の色を `String` にすれば…型は変えない（#826・利用者の裁定）」）: 同上。

### docs
- `docs/build-commands.md:131`「測れないもの…選択色・hint 色も測らない」: 偽にはならないが、選択帯の検査を足すならここに「自動検査はどこか」の参照が要りうる。
- `docs/architecture.md:158`「テーマ・行視覚は config テーマ値の毎フレーム live-read で描画（`egui_shell/view.rs`）」: results への適用が入ると所在の記述が不足（偽ではない）。

### 偽にならないと確かめたもの
- `src-tauri/clippy.toml` の群 1 の理由文（`ui.visuals_mut()` を使う限り）。
- `snotra-egui-runtime/CLAUDE.md:45`（`CLEAR_COLOR`）。
- `snotra-settings/SETTINGS-DESIGN.md`（範囲外。`theme_card` の記述のみ）。

---

## (e) 確信の持てない所見（⚠️）

- ⚠️ 漏れ 1（選択文字色）は issue 本文の表に無い。「漏れ」と数えるかは、既存のテストが「書き換えない」を意図として固定している（#1577 で入った判断と思われる）ことと衝突する。前段の決定として争点に挙げるべき。
- ⚠️ 漏れ 4（フェード）は現状不可視。Frame を足すと描かれ始める。
- ⚠️ 漏れ 5（ID 衝突警告）は debug のみ。
- ⚠️ 「見分けられる」の閾値は未定。WCAG 比で Monokai の sel/input_bg は 1.19、Paper の sel/input_bg は 1.38。Solarized だけ直しても「他は十分か」は閾値次第。
- ⚠️ 案 (A)（プリセットのデータ変更）は既存 config に効かず、`preset_matches` を偽にする（永続化の影響）。案 (B)（派生）はカスタムテーマにも効く。
- ⚠️ プリセット表を `snotra-core` へ移すことが #826 の「型を変えない」裁定に触れるか。
- ⚠️ `Visuals::dark()` の既定は runtime が `system_theme` を渡さないことに依存（渡すようになると漏れの値がライト側に変わる）。
- ⚠️ 漏れ 2 の直し方として `spacing.scroll` を `solid()` / `thin()` へ替えると見た目（幅・常時表示）も変わる。色だけを直すなら `widgets.*.fg_stroke.color` と `extreme_bg_color`。`foreground_color=false` にすると `bg_fill` 側が読まれる——どちらのフィールドを書くかは `scroll_style.foreground_color` の値と組で決まる（片方だけ書くと、もう片方の設定で既定色に戻る）。
