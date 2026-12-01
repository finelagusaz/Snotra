# 計画: issue #1578 検索 UI の色のルールを整理する（キーの役割・派生・コントラスト）

調査: `workspace/research.md`。起点 `origin/main` = e1a3d734。

## 目的

検索 UI（main / results）のすべての色を「5 キーの**意味の役割** → 決まった派生」で説明できる形にし、
派生を `src-tauri/src/egui_shell/visual.rs` の 1 か所へ集める。egui 既定色の漏れ（スクロールバー・選択中の文字）を塞ぎ、
選択帯がその下の面から見分けられることを**どのテーマでも**派生で保証する。

デザインの考え方（裁定 R1〜R5 の要旨）:

- 5 キーは「使う場所の名前」ではなく**役割**として読む。キー名・設定画面のラベルは変えない（永続形式を変えない）

  | 役割 | キー | 受け持つもの |
  |---|---|---|
  | 地（canvas） | `background_color` | 両ウィンドウの背景 |
  | 面（surface） | `input_background_color` | 地の上に載る面: 入力欄・status 行・スクロールバーのトラック |
  | 文字（ink） | `text_color` | 主な文字・押せるもの・キャレット・IME の下線・**選択中の文字** |
  | 控えめな文字（muted ink） | `hint_text_color` | 補助の文字・フォーカス枠・押せない状態・スクロールバーのつまみ |
  | 選択（selection） | `selected_row_color` | 「選ばれているもの」: results の選択行・入力欄の文字選択・その弱い形のホバー |

- 「兼用」に見えた 2 組は、役割としては一貫している（控えめなインク／選ばれているもの）。壊れていたのは役割ではなく、
  **選択がその下の面と同じ色になりうる**ことだった。そこで選択色は「どの面の上に置くか」を引数に取る派生にし、
  下の面とのコントラスト比が下限（1.3:1）に届かないときだけ文字色の側へ少し寄せる。プリセットの値も config も書き換えない
- 新しいキーは足さない。キーを足しても、利用者が同じ色を 2 か所へ入れれば同じ問題が起きる。派生ならカスタムテーマにも効く

## 受け入れ条件

1. 検索 UI で描かれる色は、5 キーの値か `visual.rs` の派生から来る。egui 既定色が残らない——とくに results のスクロールバー（つまみ・トラック）と、入力欄で選択した文字
2. 4 プリセットすべてで、選択帯（results の選択行・入力欄の文字選択）が、その下の面とコントラスト比 1.3 以上で見分けられる（`snotra-settings` のテストが `PRESETS` そのものに当てて確かめる）
3. 文字色が下の面に対して 4.5:1 以上あるテーマなら、カスタムテーマでも 2 が成り立つ（`snotra-core` のテストが格子で確かめる。実装時に 4:1 では格子が反例を出したので 4.5 へ上げた——下の未確定欄）
4. 色の対応（役割 → 面 × 要素）と派生の規則は `visual.rs` の `//!` と `VisualSnapshot` に 1 か所で書かれ、SPEC §11 は役割の定義と下限だけを持って、対応表の正本として `visual.rs` を指す
5. 下限を満たしているテーマ（Obsidian・Paper・Monokai の results 選択行・Obsidian/Paper の入力欄選択）は、描画色が変わらない

## 変更するファイル

- `snotra-core/src/config/contrast.rs`（新設）— `contrast_ratio`・`distinct_from`・`MIN_SELECTION_CONTRAST`
- `snotra-core/src/config/contrast/tests.rs`（新設）
- `snotra-core/src/config.rs` — `mod contrast` と再公開
- `snotra-core/CLAUDE.md` — モジュール構成へ `config/contrast.rs` を足す
- `src-tauri/src/egui_shell/visual.rs` — `//!` に役割と対応表、`VisualSnapshot` / `RowTheme` に派生色のフィールド、派生係数の名前付き定数、テスト
- `src-tauri/src/egui_shell/view.rs` — `InputVisuals.selection` を「面の上の選択」へ、`selection.stroke.color` を `text_color` に、IME の未確定下線の係数を `visual.rs` から読む、`search_input_frame` の doc と 316 行付近のコメント
- `src-tauri/src/egui_shell/results_view.rs` — `results_list_ui` で `ScrollArea` の前にスクロールバーの visuals を適用、`draw_icon_fallback` の係数を `visual.rs` から読む、テスト
- `snotra-settings/src/tabs/visual.rs` — テスト `presets_keep_selection_distinguishable` を追加（`PRESETS` の型と値は変えない）
- `SPEC.md` — §11 の規範に役割と下限、as-built の結果行ホバー（§11 と、結果行の節の `selected_row_color` の 50% の記述）を派生後の選択色へ

## 設計の詳細

### `snotra-core/src/config/contrast.rs`（egui 非依存・確保ゼロ）

- `pub const MIN_SELECTION_CONTRAST: f32 = 1.3;`
- `pub fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f32` — WCAG 2 の相対輝度による比（sRGB → linear、`(L1 + 0.05) / (L2 + 0.05)`）
- `pub fn distinct_from(fill: [u8; 3], under: [u8; 3], toward: [u8; 3]) -> [u8; 3]`
  - `contrast_ratio(fill, under) >= MIN` ならそのまま返す（下限を満たすテーマの色を変えない＝受け入れ条件 5）
  - そうでなければ `t = k/32`（k = 1..=16、上限 0.5）で `fill` を `toward` へ gamma 空間で線形補間し、最初に下限へ届いた色を返す
  - 届かなければ、試した中でコントラストが最大の色を返す（上限 0.5 は「選択中の文字（= toward）が帯の上で読める」ための歯止め）
- パースはしない。呼び出し側が `Color32::from_hex` で解いた RGB を渡す（パーサ 1 本・#802/#680）

### `visual.rs`

- `//!` に上の役割表と「面 × 要素 → 役割/派生」の表を置く（issue の表を役割名で書き直したもの）。これが対応の正本
- 派生の係数を名前付き定数にする: `HOVER_ALPHA = 0.5`（`gamma_multiply`）、`GLYPH_ALPHA = 0.5`（`linear_multiply`）、`IME_INACTIVE_ALPHA = 0.5`（`linear_multiply`）。**乗算の種類は今のまま**（見た目を変えない。統一は別の判断）
- `VisualSnapshot` のフィールド:
  - `selection` → **`selection_on_surface`**（入力欄の文字選択。`distinct_from(sel, input_bg, text)`）に改名
  - `row.selection` は `distinct_from(sel, background, text)`、`row.hover` はその `HOVER_ALPHA`
  - 新設 `scrollbar: ScrollbarColors { handle, handle_active, track }` = muted / text / surface
  - 新設 `row.glyph_folder` / `row.glyph_file`（`text` / `hint` × `GLYPH_ALPHA`）、`ime_inactive_underline` は view 側で `text` から導く定数を読む形でもよい（実装者は `visual.rs` に式を置くこと）
- `DEFAULT_VISUAL` の doc の「engine の guard 内で呼ばれる」を「config の read guard 内（`mod.rs` の `read_visual`）」へ直す（3b の B1。触るファイルの近くにある偽の記述）
- 半透明（alpha < 255）の選択色は補正しない（premultiply の不変条件 rgb ≤ a を崩さないため。利用者が明示した値として尊重）。テストで固定
- 改名は LSP findReferences で呼び出し元を列挙し、`cargo build -p snotra --all-targets` の compile-fail で漏れを潰す（crate 名は `src-tauri/Cargo.toml` で確かめる）

### `view.rs`

- `search_input_ui` の入口（キャレットを書く位置と同じ所）で `visuals.selection.stroke.color = params.text_color` を書く（#1577 の理由は当たらなくなった: `text_edit/builder.rs` は `selection.stroke` を読まない）。**同じ不変条件の逆向きの記述が 3 か所あり、同じ変更で反転させる**（3b の B2）:
  - テスト `search_input_frame_uses_theme_focus_ring_and_corner_radius` の「`selection.stroke` は `Visuals::dark()` のまま」の assert と doc → 「選択中の文字は `text_color`」へ（`search_input_caret_and_ime_underline_use_text_color` へ寄せてもよい）
  - `search_input_ui` のキャレットの直前のコメント「selection.stroke は書かない（理由は `search_input_frame` の doc）」
  - `search_input_frame` の doc の第 1 段落（既定の枠を使わない理由。「枠線のためにそこを書き換えると選択した文字までその色になる」は、枠を自前にした理由としては真のまま残し、「選択中の文字は別途 `text_color` で書く」を足す）
- 3 値（`extreme_bg_color` / `selection.bg_fill` / `weak_text_color`）の数は変えない。`selection.bg_fill` に渡す値が `selection_on_surface` になるだけ

### `results_view.rs`

- `results_list_ui` で `item_spacing.y = 0.0` と同じ位置（`ScrollArea` の構築より前）に、`widgets.inactive` / `widgets.hovered` = handle、`widgets.active` = handle_active、`extreme_bg_color` = track を書く。つまみの色は `spacing.scroll.foreground_color` が真なら `fg_stroke.color`、偽なら `bg_fill` から来る（egui 0.37 `scroll_area.rs` 1637 行付近）。**既定（`floating()`・真）に依存しないよう、3 状態とも `fg_stroke.color` と `bg_fill` の両方へ同じ値を書く**（2b の所見）。テスト用の `theme_for_test` の組み立ても追随させる値は引数の theme（`RowTheme` に `scrollbar` を持たせるか、引数を 1 つ足す——`results_list_ui` を kittest から呼べる形を保つ）

## 範囲外

- 角丸リテラル（行 4・グリフ 2・toast ボタン 4）の整理と、スクロールバーの角丸（egui 既定の `widgets.*.corner_radius` = 6 のまま）（裁定 R5）
- ScrollArea の端のフェード（`ui.stack().bg_color()`）。祖先に塗りのある Frame が無いので今は透明で描かれない。Frame を足す変更が来たら色の出所を決め直す（2b の ⚠️）
- フォーカス枠（`hint_text_color`）の入力欄に対するコントラスト。実測 Obsidian 2.97 / Paper 5.13 / Solarized 2.42 / Monokai 2.23 で、WCAG 1.4.11 の 3:1 を満たすのは Paper だけ（3b の W4）。枠の色は #1577 で決めたばかりで、選択の見分けとは別の判断になる。完了報告で別 issue の候補として挙げる
- 設定画面（`snotra-settings`）のデザイン体系・スウォッチの表示（issue の範囲外）

## 実装の順序

1. core: `contrast.rs` と tests（Red → Green）
2. settings: プリセットのテスト（core に依存。この時点で Solarized が通ることを確かめる）
3. src-tauri: `visual.rs` の派生とテスト → `view.rs` → `results_view.rs`
4. 文書: SPEC §11・`visual.rs` の `//!`・`snotra-core/CLAUDE.md`・散文の全件列挙で見つかった箇所
5. 検証（カテゴリ A ほか）と目視（非既定色で）

## 不変条件と異常系

- 下限を満たす色は 1 ビットも変えない（受け入れ条件 5）——テストで Obsidian / Paper の値を通し、入力と出力が一致することを確かめる
- `distinct_from` は panic しない・確保しない（config の read guard 内で毎フレーム 2 回呼ばれる）。`fill == under == toward` でも値を返す
- 半透明の選択色は素通し
- parse 失敗は従来どおり既定色へ落ちてから派生する（`hex_or` の後に派生）
- config は書き換えない。設定画面のスウォッチは利用者が入れた値のまま（描画色と食い違いうる・裁定 R3）

## テスト方針と検証コマンド

- core `contrast/tests.rs`:
  - `contrast_ratio`: 黒/白 = 21、同色 = 1、対称
  - `distinct_from`: 下限を満たす入力は不変／Solarized 型（fill == under）が下限に届く／`toward` 側へしか動かない／退化入力（3 色同じ）で panic しない
  - 格子（各チャネル 0..=255 を 17 刻み程度）で「`contrast_ratio(toward, under) >= 4.0` なら `contrast_ratio(distinct_from(..), under) >= MIN`」を確かめる（受け入れ条件 3）。試算（scratchpad の `derive.mjs`・乱択 20 万件）では、届かなかった例の文字/面の比は最大 3.83 だった
- settings `presets_keep_selection_distinguishable`: `PRESETS` の各プリセットで、地と面の両方について `distinct_from` 後の比が `MIN` 以上（受け入れ条件 2）。**変異**: `distinct_from` を恒等にすると Solarized で落ちることを確かめる
- src-tauri `visual.rs`: 非既定の Solarized 型の値で `selection_on_surface` と `row.selection` が下限を満たす／Obsidian 型で不変／ホバーが派生後の選択色の `HOVER_ALPHA`（既存テスト `hover_color_derives_from_selected_row_color_at_half_opacity` を書き直す）／半透明は素通し
- src-tauri `view.rs`: `search_input_ui` の後で `selection.stroke.color == text_color`（既存の `search_input_caret_and_ime_underline_use_text_color` と同型。`search_input_frame_uses_theme_focus_ring_and_corner_radius` の逆向きの assert は消す）。**変異**: 代入を消すと落ちる
- src-tauri `results_view.rs` kittest: 行をウィンドウより多く積み、ポインタをスクロールバーの上に置いたフレームで、つまみとトラックの shape の色が `scrollbar` の値（不透明度で薄めた形を unmultiply して比べる。丸めの許容は実装者が測って決める）であることを確かめる。**休止中は不透明度 0 なので、ポインタを置かない検査は空虚に通る**——ポインタを置かない版で検査が落ちない（＝何も測っていない）ことも 1 度見る。**変異**: visuals の適用行を消すと落ちる
- 検証コマンド: `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A（fmt・clippy・test・doc）、ガバナンス文書を触るので `npm run governance:check`。色の見た目は `docs/build-commands.md` の目視手順に従い、Solarized と Paper で入力欄の文字選択・results の選択行・スクロールバーを見る（`scripts/visual-check-colors.ps1` は背景と入力欄だけを宣言しており、本変更で前提は変わらない——3b の確認を参照）

## SPEC・関連文書の更新

- `SPEC.md` §11 規範: 「色は config `[visual]` から取る」の直後に、5 キーの役割（上の表の 1 行要約）と「派生は `visual.rs` が持つ」「選択はその下の面とのコントラスト比 1.3 以上になるよう文字色の側へ寄せる（下限を満たす色は変えない）」を足す。対応表そのものは写さない（正本は `visual.rs`）
- as-built: 結果行のホバー（§11 as-built の「結果行のホバー色は」の行と、結果行の節の「ホバー: 通常の非選択行は」の行。どちらも「`selected_row_color` から 50% 透明色」）を「派生後の選択色から」に。§11 as-built の「検索入力欄の枠」の行は、枠に `selected_row_color` を使わない理由（Solarized）が生の値について真のまま残るので保ち、末尾の「キャレットと IME 変換中の下線は `text_color` で描く」に「選択中の文字」を足し、入力欄の文字選択の帯が下限つきの派生であることを足す。results のスクロールバーの行を足す
- `src-tauri/CLAUDE.md`「main ウィンドウへ egui コンテナを足すときは visuals を自分で渡す」節は、main に限った主張として真のまま残る（散文の全件列挙で確認）。変えない
- `snotra-core/CLAUDE.md` のモジュール構成

## 新しく導入する用語

- 「地」「面」「控えめな文字」（canvas / surface / muted）— `docs/comment-guidelines.md`「言語（日英）」の判定: 標準の UI 用語で言えるので (A)。初出（`visual.rs` の `//!` と SPEC §11）で括弧に原語を添える。他のファイルに既にある語ではないので `docs/glossary.md` へは足さない（足すかは散文の全件列挙の結果で再判定）

## 作業項目

### Phase 1 — core
- [x] `contrast.rs` と tests を書く（Red → Green）
- [x] `config.rs` の再公開と `snotra-core/CLAUDE.md` のモジュール構成

### Phase 2 — settings
- [x] `presets_keep_selection_distinguishable` を足す（恒等変異で落ちることは、委譲先の変異注入で確かめる——主は同じ worktree へ注入しない）

### Phase 3 — src-tauri
- [x] `visual.rs`: 役割表・係数定数・派生フィールド・テスト
- [x] `view.rs`: `selection_on_surface` への切り替え・`selection.stroke.color`・doc の訂正・テスト
- [x] `results_view.rs`: スクロールバーの visuals・グリフの係数・kittest（変異を含む）

### Phase 4 — 文書と検証
- [x] SPEC §11 と as-built を直す
- [x] 散文の全件列挙で見つかった偽の記述を直す
- [x] カテゴリ A と `governance:check` を通す
- [x] `check:colors` を通す（main 背景 32.3%・入力欄 31.9%・results 背景 72.6%、すべて下限以上）。選択の帯とスクロールバーの見た目は自動判定の外なので、Solarized / Paper / Monokai での目視を PR 本文で人へ申し送る

### 検証のラウンド

- r1 — アンカー 0a51349a / ツール green（A・E・F 全コマンド exit 0・警告なし） / 指摘 High 2・Medium 6・Low 4・⚠️ 7。挙動を変える 11 件を直した（H1 役割名「面」が §11 の既存の「面」と衝突 → 「パネル」へ改名し用語集へ追加 / H2「溝」→「トラック」 / M1 スクロールバーの検査が `widgets.inactive` しか測っていない → 3 状態を通す / M2 置き場所の片側の取り違えを見逃す → `distinct_from` との等式 / M3 SPEC の全称が半透明で偽 → 不透明に限ると明記 / M4 テストのコメントの前提 4.0 → 4.5 / M5 下限を上げても他のプリセットが動くことに気づかない → 寄せるプリセットを固定 / M6 `widgets` の書き換えの範囲を他のコードに頼っていた → `ui.scope` で閉じる / L1 1.38 → 1.37 / L2 builder.rs の指し先 / L3 コメントと assert の不一致）。残したのは L4（workspace の数字のみ）と ⚠️ 4 件（半透明の下地の比較・格子の間・帯の上の文字の下限・powf の時間）ほか、どれも挙動を変えない / 指定の 6 種の変異はすべて赤。追加で回した 4 種（hovered 除去・active 除去・片側だけの取り違え・下限 1.4）が生き残り、M1・M2・M5 として直した / 実地の確かめ: 手順の追加なし、egui の挙動と数値は変異と再計算で確認
- r2 — アンカー f502729d / ツール green（A・E・F 全コマンド exit 0） / r1 の指摘は L4 を除き解消 / 新しい指摘 Low 2・⚠️ 7。R2-L1（この節の r1 の数の誤り）を直し、R2-L2（テストが表示ラベルの文字列で分岐する）と ⚠️（用語集の「パネル」「文字」「選択」と一般の用法との重なり・`ui.scope` に検知器が無いこと など）は挙動を変えないので残した / 変異 6 種（hovered 除去・active 除去・片側の取り違え 2 種・下限 1.4・scope 除去）のうち、scope 除去だけ全緑（今は scope の外に `widgets` を読むウィジェットが無い。検知器の穴として残す） / 実地の確かめ: 手順の追加なし
- 軸の違うレビュー — 立った条件: (3) #1577 の不変条件「selection.stroke を書かない」を反転させた / 対象 feat/search-ui-color-roles（96066870）/ /code-review high で 3 件・直した 2 件（snotra-settings/CLAUDE.md の単体テストの例外に例外 4 を足す・下の色が半透明なら寄せない）・残した 1 件（テストが表示ラベルの文字列で分岐する。挙動を変えない）
- r3 — アンカー ff8e0733 / ツール green（A・E・F） / 指摘 Medium 1・Low 1・⚠️ 4。R3-M1（下の色が半透明のときのテストが空虚に通る。alpha 80 では premultiply 後も比 1.36 で、ガードを消しても寄せない）を fixture の alpha を F0 にして直し、R3-L1（背景色側の素通しを見ていない）も同じテストで直した / 変異: `|| !under.is_opaque()` 除去が全緑（＝R3-M1）。委譲先が F0 の fixture で赤になることを検算済み / 実地の確かめ: 手順の追加なし
- r4 — アンカー 97b04ddf / ツール green（A・E・F 全コマンド exit 0・警告なし） / R3-M1・R3-L1 は解消。新しい指摘は Low 1（テスト doc の「F0 でなければならない」は言い過ぎで、見分けられるのは alpha 154〜254。挙動を変えないので残した）・⚠️ 2 / 変異: `|| !under.is_opaque()` 除去で赤 / 実地の確かめ: 手順の追加なし。この後 Step 3 を出た

## 未確定（実装前に潰す）

- [x] （裁定）キーの役割と新キー — 依頼者の指示「超一流の UI/UX デザイナーが Snotra をイメージしてやりきってほしい」で、issue の「決めること」の裁定を委ねられた。推奨: 5 キーを役割として定め直し、新キーは足さない（理由は「目的」）。承認の問いで確かめる
- [x] （裁定）「見分けられる」の下限 — 推奨 1.3:1。実測（research.md の表）で、下限未満は Solarized の 2 か所（1.15・1.00）と Monokai の入力欄（1.19）。Monokai の入力欄も直る側に入る。補正後の試算: Solarized 地 `#133f4a`（1.31・選択上の文字 3.61）、面 `#1e4852`（1.30・同 3.16）、Monokai 面 `#4e4e44`（1.30）。承認の問いで確かめる
- [x] （裁定）描画時の補正を採り、プリセット値と config は変えない — 既存の Solarized 利用者を直し、`preset_matches` を壊さないため。代わりに設定画面のスウォッチと描画色が食い違いうる。承認の問いで確かめる
- [x] （裁定）規範の置き場所 — SPEC §11 は役割と下限だけ、対応表と係数の正本は `visual.rs`。承認の問いで確かめる
- [x] （裁定）角丸リテラル（4・2）の整理は範囲外 — 受け入れ条件はすべて色についてであり、角丸は形の話で別の判断になる。承認の問いで確かめる
- [x] 文字色/面の比がいくつあれば下限に届くか — 試算で 4.0 なら届く（乱択 20 万件で、届かなかった例は最大 3.83）。実装の格子テストで確定させる（届かなければ前提の値を上げ、受け入れ条件 3 の数字を直す）。**実装時の結果**: 4.0 は格子（刻み 85）が反例を出した（帯 `[170,0,170]`・面 `[0,85,255]`・文字 `[0,255,85]`、比 4.12）。届かない組の比の最大は格子を細かくすると 4.30（刻み 51）・4.39（36）・4.42（28）で、4.5（WCAG の本文の AA）へ上げた。なお Solarized の文字/面は 4.13 で前提の外だが、プリセットは `snotra-settings` のテストが直接当てるので受け入れ条件 2 は別に守られる
- [x] `selection.stroke` を書いてよいか — #1577 の理由（フォーカス枠と共有）は、枠を自前化した今は当たらない。egui 0.37 の `text_edit/builder.rs` に `selection.stroke` の参照は無い

## 承認

- [x] 承認済み — 2026-12-01 / 問い: "裁定 1〜5 を含めてこの計画で承認いただけますか？ 直したい点があれば、workspace/plan.md へ注釈を書き込んでいただいても構いませんわ。" / 回答: "承認する"

## plan-review 結果

- リスク: 高（複数 crate 間のインターフェースの新設・ガバナンス文書（`SPEC.md`）の変更・網羅性が要件）
- レビュー方式: 独立導出1体（`workspace/plan-review-derive-1578.md`。計画文書を目にしていないと明記あり）
- エージェント数: 1

### 要対処
- スクロールバーのつまみの色の出所が `spacing.scroll.foreground_color` で `fg_stroke.color` と `bg_fill` に分かれる — 計画の修正（両方へ書く） — egui 0.37 `scroll_area.rs` のつまみの色の分岐を自分で読んで確認済み

### 軽微
- 4 プリセットの検査の置き場所: 導出は「色表を core へ移す 1 通りだけ」としたが、計画の形（core に純関数、`snotra-settings` のテストが `PRESETS` を `Color32::from_hex` で解いて当てる）でも成立する（`snotra-settings` は egui と core の両方に依存）。#826 の型の裁定にも触れない。計画を維持
- スクロールバーの角丸・ScrollArea の端のフェード・debug 限定の ID 衝突警告・runtime の `CLEAR_COLOR` — 範囲外へ記録（フェードと `CLEAR_COLOR` は今は描かれない経路）
- `draw_toast_button` の押せないボタン（hint 色）— 役割表の「控えめな文字: 押せない状態」に当たり、変更不要
- 導出が挙げた散文（`view.rs` の `//!`・`InputVisuals` の doc・`src-tauri/CLAUDE.md` の 3 値）は、3 値の数とフィールドの型を変えない計画では真のまま残る。`selection.stroke` に関わる 3 か所と SPEC の 3 行は計画に載っている

### 未検証
- スクロールバーの shape の色を unmultiply で比べる許容幅 — 実装時に測る（テスト方針に記載）

### 判断
- 実装着手: 人間の裁定待ち

## セルフレビュー

- リスク: 高
- plan-review: 独立レビュー1体（Step 2b 独立導出）
- エージェント数: 1（ほかに 3b の敵対的調査 1 体）
- 要対処: 1 件（スクロールバーのつまみの色を `fg_stroke.color` と `bg_fill` の両方へ書く）を反映。3b の B1・B2 も反映済み
- 未検証: スクロールバーの色比較の許容幅（実装時に測る）
- check スキル: なし（永続形式を変えないので `/persistence-check` は該当しない。新しい関数は `contrast_ratio` / `distinct_from` で、製品コードに輝度・コントラストの計算が無いことを grep で確認した——`/dry-check` は実装時に再度当てる）
- 散文の全件列挙: 語 7 / 総件数 163 行 / ★未掲載 8（計画へ足した 0。PERFORMANCE.md の別の「3 値」、schema・config のテストのキー定義、`snotra-settings/src/app.rs` の設定画面の `selection.stroke`、`layout.rs`・`mod.rs`・`window_coordinator.rs` の型名の言及で、いずれも変更で偽にならない） / ☆行未掲載 0（計画へ足した 0）
