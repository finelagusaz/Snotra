# 調査: issue #1697 ホットキーの入力待ちが、別の場所へ移っても残る

## 要約

設定画面でホットキーの入力待ちにしたまま別のタブや別の部品へ移ると、待ちが解けない。サイドバーの ↑↓ と Escape が塞がれたままになり、全般タブへ戻ってからのキー入力がホットキーを書き換える（Backspace なら消える）。

## 事実

1. 入力待ちの状態は `snotra-settings/src/hotkey_input.rs` の `HotkeyInputState::capturing` だけが持つ。`SettingsApp::hotkey_state` に 1 つだけあり、設定ファイルには保存しない
2. 待ちを終えるのは、`hotkey_input` の中のキー入力（Escape・修飾なしの Backspace / Delete・受理できる組み合わせ）とボタンの再クリック、それに `SettingsApp::reset_to_default` だけである
3. `hotkey_input` を呼ぶのは `snotra-settings/src/tabs/general.rs` だけで、全般タブを描いているときにしか走らない
4. `is_capturing()` を読むのは `snotra-settings/src/app.rs` の `ui_impl` の 5 か所で、どれもタブを見ずにサイドバーの操作と Escape を塞ぐ
5. `active_tab` を製品コードで書くのは、`ui_impl` の ↑↓ の処理 2 か所（入力待ちの間は走らない）と、サイドバーのクリックである
6. `ui_impl` の描画の順番は、キー操作の判定 → サイドバー → フッター → 中央のタブの中身である
7. egui 0.37.0 の `Response::clicked_elsewhere` は、その部品の外で押して離したときに真になる。別のレイヤー（コンボボックスの一覧など）の上も「外」に数える
8. 設定画面は egui-winit 0.37.0 を使い、`WindowEvent::Focused` のたびに `RawInput::focused` を更新する。フレームの中では `InputState::focused` で読める。初期値は偽で、最初のフォーカスの通知で真になる
9. 最小化の間、`host.rs` の `frame` は入力を取り出さずに返る。そのため、フォーカスの喪失と回復が復元後の 1 フレームに畳まれ、`focused` は真のまま、`events` に `WindowFocused(false)` と `WindowFocused(true)` が並ぶ
10. 修飾なしの Tab と矢印は、入力待ちの間も egui のフォーカスを動かす（`memory/mod.rs` の `begin_pass`）。`hotkey_input` は修飾なしのキーを取り込まないので、待ちが残る

## 再利用できるパターン

- egui_kittest のテスト: `app.rs` の `en_harness`・`en_config`・`settle`
- 二段階押しの確認を、操作の前に期限で解く処理（`reset_confirm_until`）

## 技術的な制約

- egui_kittest の `RawInput::focused` の既定は真である。フォーカスを失う場合のテストでは、自分で偽にする
- `snotra-settings` は egui UI のテストを egui_kittest で `app.rs` に置いている

## 未解決の疑問

- なし（前面から外れたときの扱いは、フィーネの裁定で決まった。計画の「未確定」を参照）

## 敵対的調査の採否（全文は adversarial-1697.txt）

- A1（最小化で喪失と回復が畳まれる）・A2（テストがその経路を通らない）: 採用。`host.rs` の `frame` が `take_egui_input` の前に返ることを確かめた。事実 9 を直し、`WindowFocused(false)` も見る
- A3（キーボードで別の部品へ移っても待ちが残る）: 採用。issue の受け入れ条件には無いが、同じ不具合の別の入口なので一緒に直す
- A4・A5（ボタンの切り替えは `clicked()` 全般・`clicked_elsewhere` の条件）: 事実の精度の指摘。実装は変わらない
- 壊せなかった項目: 事実 1〜8、争点 1〜4・6
