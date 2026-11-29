# snotra-egui-raster

egui の 1 フレームの出力を CPU でラスタライズする lib crate。依存は egui だけである。

## モジュール構成

責務は各ファイルの `//!` が正本。ここはファイルの索引である。

- `lib.rs`: 公開 API（`apply_textures_delta`・`rasterize`・`texture_residency` と、型 `TextureStore`・`CpuTexture`・`TextureResidency`）
- `raster.rs`: egui Mesh を CPU 側でラスタライズする純関数群とテクスチャの更新（`lib.rs` が消費）

## 不変条件

- **Tauri・winit・softbuffer に依存しない。** バッファの確保と提示は呼び出し側が持つ
- **カバレッジ AA を持たない**（ピクセル中心の二値判定）。視覚欠陥を追うときの糸口は `snotra-egui-runtime/CLAUDE.md`「不変条件」にある
