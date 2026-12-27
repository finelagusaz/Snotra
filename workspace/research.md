# 調査: #1686 「初期設定に戻す」が 1 クリックで実行される

## issue の要約

`SPEC.md` §7.3 は二段階押し（初回クリックで確認テキストに変わり、再クリックで実行。3 秒経過で自動解除）を定める。実装は 1 クリックで `reset_to_default()` を呼ぶ。`SPEC.md` に合わせるバグ修正である。

## 関連するファイル・シンボル

- `snotra-settings/src/app.rs`
  - `SettingsApp::ui_impl` のフッター: `ui.button(self.tr.t(TrKey::BtnResetDefault)).clicked()` で `reset_to_default()` を直接呼ぶ。ボタンは RTL の並びの最後（左端）にある
  - `SettingsApp::reset_to_default`: draft・tr・hotkey_state・index_state・instant_state・opener_state を戻す。呼び手は上の 1 か所
  - テスト `kittest_reset_to_default_makes_dirty`: 1 クリックで実行される前提
- `snotra-settings/src/i18n.rs`: `TrKey::BtnResetDefault` だけがあり、確認の文言は無い
- `snotra-settings/CLAUDE.md`「draft / saved 二重状態モデル」の Reset to default の項: 二段階に触れていない

## 再利用できるパターン

- 期限待ちの予約: `tabs/exclude_preview.rs` の `ctx.request_repaint_after(failure.next_check - now)`。残りを毎フレーム予約し直す
- `status_timer` は表示中ずっと `request_repaint()` で描き続ける（約 60 fps）。3 秒の確認でこの形は写さない
- 旧実装（#129 の WebView 版）: 3 秒のタイマーと、文言「本当に初期設定に戻しますか？」。#133 の分離で落ちた

## 技術的な制約

- C1: `egui::InputState::time` は、実機では egui-winit が起動からの経過秒を入れる。`egui_kittest` の `Harness::step` は時刻を渡さず、egui が `predicted_dt`（= `step_dt`、既定 0.25 秒）だけ進める。よって 3 秒 = 12 ステップで、実時間を待たずに検査できる
- C2: `host.rs` は `repaint_delay` を `next_repaint` に予約し、`WaitUntil` で起きる。より早いフレームが割り込むと予約は消えるので、確認中は毎フレーム残りを予約し直す
- C3: `Harness::try_run` は即時の再描画要求（delay 0）だけを数える。遅延の予約なら確認中でも収束する。逆に、確認中に描き続ける実装は収束しない
- C4: RTL の並びなのでボタンの右端は固定で、文言が長いと左へ伸びる。確認の文言が元より短いと、左端を押した利用者の 2 回目が外れる
- C5: ボタンの auto-id は並びの順で決まり、文言には依らない。リセットボタンは RTL の最後なので、幅が変わっても他のボタンは動かない
- C6: Backup タブではフッターのボタンを描かない。確認の期限の判定をボタンの描画の中に置くと、Backup に居る間は判定が走らない

## 未解決の疑問

- ダブルクリックは 2 回のクリックなので、そのまま実行される。旧実装も同じで、`SPEC.md` は「再クリックで実行」とだけ書く

## 敵対的調査（workspace/adversarial-1686.txt）の採否

- 採用（C1 の訂正）: 「3 秒 = 12 ステップ」は無入力のステップだけに成り立つ。`.click()` の後の `step()` は 1 回で 0.75 秒進む。テストはステップ数を期限ちょうどに合わせない
- 採用: 時間だけを進めるテストは、再描画を予約しない実装でも緑になる。確認中の `repaint_delay` を表明する
- 採用: ボタンにフォーカスがあるとき Enter / Space を押し続けると、キーリピートが 2 回目のクリックになり実行される（kittest で実測）。egui 0.37.0 の `context.rs` が `key_pressed`（リピートを含む）を疑似クリックにするため。1 回の押下は `SPEC.md` の「再クリック」ではないので塞ぐ
- 採用: 実行後の表示言語は OS の言語になる。実行後のラベルは `harness.state().tr` で引く
- 採用: 残り時間が負だと `Duration::from_secs_f64` が panic する。期限切れを先に解く
- 範囲外: egui 0.37.0 では `warn_if_rect_changes_id` の既定が false で、`kittest_discard_no_rect_id_instability_warning` は `scope_id` を消しても緑になる（実測）。#1686 とは別の欠陥なので、別 issue の候補として報告する
- 不採用: 確認中のタブ切り替え・保存・破棄・インポートで確認を解く案。`SPEC.md` の解除条件は 3 秒だけで、実行の意味もタブに依らない
- 壊せなかった: 呼び手が 1 か所であること、id が文言に依らないこと、`try_run` が確認中も収束すること、#133 での脱落（意図した変更の記録は見つからない）
