# 調査: #1690 Windows がライトテーマのとき、設定画面に自前の配色が当たらない

## issue の要約

設定画面の配色（`apply_win11_theme`）が、OS のテーマがライトのときに効かず、egui 既定のライトの色で描かれる。OS のテーマがどちらでも、最初のフレームから同じ配色で描かれるようにする。

受け入れ条件: (1) ライト・ダークのどちらでも最初のフレームから効く。(2) 開いたまま OS のテーマを変えても配色が変わらない。(3) 2 つをテストで固定する。(4) 直した後の見た目を実機で確かめる。

## 事実

- `apply_win11_theme`（`snotra-settings/src/app.rs`）は `ctx.set_visuals` を使う。呼ぶのは `run` の初期化クロージャだけで、最初のフレームより前である
- egui 0.37.0 の `Context::set_visuals` は `style_mut_of(self.theme(), …)` で、いまのテーマの style だけに書く
- `Options::theme` は、`theme_preference` が `System` なら `system_theme` を、無ければ `fallback_theme`（`Dark`）を返す
- `system_theme` は `begin_pass` で `RawInput::system_theme` から入る。egui-winit は `State::new` に渡したウィンドウのテーマ（`host.rs` の `window.theme()`）と、`ThemeChanged` イベントで積む
- `Context::all_styles_mut` は暗い側と明るい側の両方の style に書く
- `style::apply_type_ramp` は `all_styles_mut` を使う
- `ui.visuals()` を直接読むのは、`app.rs` のリンク 2 か所と `tabs/visual.rs` のテーマカードである。ほかは egui の部品が読む
- `apply_win11_theme` を呼ぶテストは無い

## 再利用できるパターン

- 本体の `apply_exact_hit_test_style`（`src-tauri/src/egui_shell/view.rs`）は、同じ理由で `all_styles_mut` を使い、`hit_test_style_survives_a_system_theme_change` が両テーマの style とテーマを流した後の style を検査する

## 技術的な制約

- `Context::set_theme` でライトに固定すると、egui が `ViewportCommand::SetTheme` をウィンドウへ送り、起動時のタイトルバーの色が OS のテーマから外れる。winit は後の設定変更の通知で OS のテーマへ戻す見込みで（コードを読んだだけ）、色が途中で変わりうる
- egui_kittest の `Harness` はテーマを `Dark` に固定する。`Harness` で `system_theme` を流しても、いまの壊れたコードで緑になる（実測）。テストは素の `Context` で書き、`system_theme` を毎フレーム渡す
- `Style` は、明暗で中身が同じでも `==` にならない（`NumberFormatter` が `Arc` の同一性で比べる）。比べるのは `visuals` にする
- `apply_win11_theme` は `Visuals::light()` を土台にする。`weak_bg_fill` は決めていないので、ボタンの地は egui 既定のライトの灰色になる（issue に書かれた既知の残り）

## 敵対的調査の結果

壊せた項目:

- 「ライトの環境で見づらくなる箇所は無い」は偽。いまのライトの表示より、次が見づらくなる。どれも、ダークの利用者がいま見ている表示と同じである
  - 選択中のサブタブの文字: コントラスト比 5.0 → 3.4（計算値）。試作の画像でも薄い
  - 外観タブの、選んでいないテーマカードの地: 灰色から白になり、背景（249）との境がほぼ消える。試作の画像でも見えない
  - 色見本ボタンの枠: 灰色から白になる。淡い色の見本だけが影響を受ける
  - 区切り線: 190 → 210
  - 採用: 扱いを人に問う（下）

壊せなかった項目: 原因の記述、全 7 タブで OS のテーマによらず描く図形が一致すること（修正の試作で実測）、文字の位置と大きさが動かないこと、テーマを直接読む描画の経路が無いこと。

⚠️: モーダル・一覧のポップアップ・ホバーは描いて比べていない。ハイコントラストではダークでも `system_theme` がライトになる見込み（コードを読んだだけ。直した後は影響しない）。

## 未解決の疑問

- 見づらくなる箇所を同じ変更で直すか（人の裁定）
