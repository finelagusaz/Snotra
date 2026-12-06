# snotra-egui-raster

egui の 1 フレームの出力を CPU でラスタライズする lib crate。依存は egui だけである。

## モジュール構成

責務は各ファイルの `//!` が正本。ここはファイルの索引である。

- `lib.rs`
- `raster.rs`

## 不変条件

- **Tauri・winit・softbuffer に依存しない。** バッファの確保と提示は呼び出し側が持つ
- **カバレッジ AA を持たない**（ピクセル中心の二値判定）。視覚欠陥を追うときの糸口は `snotra-egui-runtime/CLAUDE.md`「不変条件」にある
