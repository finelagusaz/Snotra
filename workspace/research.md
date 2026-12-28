# 調査: #1689 #456 の回帰テストが、守る対象の scope_id を消しても緑になる

## issue の要約

`kittest_discard_no_rect_id_instability_warning` は egui の警告 `warn_if_rect_changes_id` の赤枠を数える。egui 0.37.0 ではこの警告の既定が `false` なので、数えても必ず 0 件になる。テストが警告を自分で有効にするよう直し、文書を実態に合わせ、debug ビルドの設定画面でも有効にするかを決める。

## 事実（egui 0.37.0 のソースと実測）

- `DebugOptions::default()` の `warn_if_rect_changes_id` は `false`（`style.rs:1514`）
- 手元にある crate のうち 0.36.1 と 0.36.2 も既定は `false`（それより前は手元に無く、調べていない）
- 判定は `context.rs:3221` で、`memory.options.style().debug.warn_if_rect_changes_id` を見る。pass の終わりに読むので、step の前に立てれば効く
- `DebugOptions` と `Style::debug` は `#[cfg(debug_assertions)]` のときだけある。release では名前が無くコンパイルできない
- `Options::style()` は、いまのテーマの style を返す。`Context::all_styles_mut` は明暗の両方に書く
- 赤枠は `(2.0, Color32::RED)` の `Shape::Rect`。あわせて `log::warn!` を出す
- ID の重複の警告（`check_for_id_clash`）は別のフラグ `Options::warn_on_id_clash` で、既定は `cfg!(debug_assertions)`。こちらは今も効いている
- `Context::set_visuals`（`apply_win11_theme`）は `visuals` だけを書き、`debug` を消さない

測定（`cargo test -p snotra-settings`、debug）:

| フラグ | `scope_id` | テスト |
|---|---|---|
| 既定 | あり | 緑 |
| 既定 | なし | 緑（空振り） |
| 有効 | あり | 緑 |
| 有効 | なし | 赤（遷移フレーム 4、赤枠 1 件） |

- 有効にすると、欠陥でない操作でも赤枠が出る（下の「敵対的調査」の争点 3）。全タブを巡回しただけの最初の測定（72 フレームで 0 件）は、サブタブと絞り込みを通っていなかった

## 関連するファイル

- `snotra-settings/src/app.rs`: `ui_impl` のフッター（`.scope_id(egui::Id::unique("footer_actions"))` とそのコメント）、`run`（ctx の初期化: `configure_fonts` → `apply_win11_theme` → `apply_type_ramp`）、`tests::en_harness_with`、`tests::kittest_discard_no_rect_id_instability_warning`
- `snotra-settings/CLAUDE.md`「ウィジェット id のフレーム間安定性（`warn_if_rect_changes_id`）」

## 再利用できるパターン

- テストは `en_harness` と `Harness::ctx` を使う

## 制約

- #456 は、debug ビルドの設定画面に出た赤枠を人が見て見つけた。既定が変わったいまは、同じ欠陥が別の場所で起きても目では気づけない
- release ビルドでは警告は出ない（フィールドごと無い）
- release のテスト実行（`cargo test --release -p snotra-settings`）は CI にも `docs/build-commands.md` にも無いが、コンパイルは壊さない

## 敵対的調査（1 体・sonnet）の結果と採否

壊せた項目:

- 争点 3「通常の操作で誤警告は無い」→ 採用。インデックスのサブタブを押すたびに、内容領域全体が 1 フレーム赤枠になる（`tabs/index.rs` の `ui.push_id(state.sub_tab, ..)`。スクロール位置を分けるための意図した id の切り替え）。絞り込み欄の入力でも、行に赤枠が出る（同じ位置に別の行が来る）。フラグを立てると、既存の kittest のうち 16 本がこの警告を log に出した。これを受けて、debug ビルドの製品では有効にしないことにした

壊せなかった項目:

- 争点 1: `run` と同じ初期化の順で OS テーマの明暗と `set_visuals` の有無の 4 通りを試し、どれでも効いた。最初の step の後に立てても効く
- 争点 2: `scope_id` を外した版だけが遷移フレーム 4 の assert で赤。`.id_salt` への置き換えも赤
- 争点 4: `#[cfg(debug_assertions)]` を付けないと release のコンパイルが `E0609` で落ち、付けると通る
- 争点 5: `log::warn!` を受ける logger は無い（製品で有効にしないので、もう関係しない）

確信の持てない所見:

- `apply_win11_theme` の `set_visuals` は、呼んだ時点のテーマの style にしか書かない。最初のフレームより前のテーマは Dark なので、OS がライトだと配色が当たらない疑いがある → #1689 の範囲外。別に扱う
- 実機の日本語の幅・IME・100% 以外の DPI は未測定 → 製品で有効にしないので関係しない

## 未解決の疑問

- なし
