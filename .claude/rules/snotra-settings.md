---
paths:
  - "snotra-settings/**/*.rs"
---

# snotra-settings ルール（ルーター）

事実の正本は `snotra-settings/CLAUDE.md` である。この rule は「どこを読むか」だけを示す（要約は置かない）。位置はファイル名で決めつけず、見出し名やシンボル名で grep して探す（#588）。

## 読む正本（`snotra-settings/CLAUDE.md` の該当節）

- `saved` / `draft` の更新の決まり（`saved` を進めるのは、保存に成功したときと完全にロードしたときだけ。部分的な保存はしない）: 「draft / saved 二重状態モデル」と「保存フロー」
- egui API の型: 「API の型に注意」
- フレームごとの重い処理: 「フレームごとの重い処理を避ける」
- 毎フレーム `send_viewport_cmd` を撃たない: 「ヘッドレス UI テスト（egui_kittest）」
- `PickerState.active = false` に戻す処理（キャンセルと成功の両方の経路で行い、`poll()` にまとめる）: 「非同期ファイルピッカーパターン」
- opener のターゲットを変えるときは、remove してから add する（`OpenerRule.target` を直接書き換えない）: 「開発ルール」
