//! egui の 1 フレームの出力を CPU でラスタライズし、`0x00RRGGBB` のバッファへ描く。
//!
//! **依存は egui だけである**（Tauri・winit・softbuffer に依存しない）。バッファの確保と提示
//! （softbuffer の `Surface`）は呼び出し側が持つ。消費者は `snotra-egui-runtime` の `renderer.rs`（検索ウィンドウ）と
//! `snotra-settings` の `host.rs`（設定画面）。
//!
//! 1 フレームの手順: [`apply_textures_delta`] でテクスチャを更新し、`egui::Context::tessellate` で
//! 三角形へ分け、[`rasterize`] でバッファへ描き、提示の後に [`apply_textures_delta`] が返した
//! id を [`TextureStore`] から除く。

use std::collections::HashMap;

mod raster;

pub use raster::{CpuTexture, TextureResidency, texture_residency};

/// テクスチャの id から CPU 側の画素への対応。
pub type TextureStore = HashMap<egui::TextureId, CpuTexture>;

/// `delta` の更新（set）を `textures` へ適用し、解放（free）する id を返す。
///
/// **1 つの `TextureId` に複数の delta が来る**（egui 0.36 で値が `SmallVec` になった）。
/// **到着順に全部適用する**——部分更新は前の状態へ重ねる前提で作られており、最後の 1 件だけを
/// 採ると間の更新が落ちる（フォントアトラスの追記が典型）。
///
/// **参照で舐めずに `drain` で消費する。** egui 0.36 の `TexturesDelta` は `Drop` で「未適用の
/// delta が残っていないか」を `debug_assert!` する。参照で読むだけだと中身が残ったまま drop され、
/// **debug ビルドが panic する**（release は検出されないので、気づかないまま出荷しうる側の差）。
/// free も同じ理由でここで取り出す——**適用（`textures` から除く）は提示の後だが、所有権を先に
/// 移さないと、提示の前に早期 return した経路が未適用のまま drop する**。
pub fn apply_textures_delta(
    textures: &mut TextureStore,
    delta: &mut egui::TexturesDelta,
) -> Vec<egui::TextureId> {
    for (id, deltas) in delta.set.drain() {
        for image_delta in deltas {
            raster::apply_texture_delta(textures, id, &image_delta);
        }
    }
    delta.free.drain().collect()
}

/// `clipped` を `buffer`（幅 `width`・高さ `height` の `0x00RRGGBB`）へ描く。背景は呼び出し側が
/// 先に塗っておく。
///
/// `Primitive::Callback` は描かない（CPU ラスタでは扱えない。能力の縮小として受容している）。
/// 見つからないテクスチャは白として描く。clip の端は 4 値とも `round()` で物理ピクセルへ丸める
/// （egui-wgpu の `ScissorRect` と一致させるため）。
pub fn rasterize(
    buffer: &mut [u32],
    width: usize,
    height: usize,
    clipped: &[egui::ClippedPrimitive],
    textures: &TextureStore,
    pixels_per_point: f32,
) {
    let ppp = pixels_per_point;
    let white = CpuTexture::white();
    for primitive in clipped {
        let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive else {
            continue;
        };
        let texture = textures.get(&mesh.texture_id).unwrap_or(&white);
        let clip = primitive.clip_rect;
        let clip_min = (
            (clip.min.x * ppp).round().max(0.0) as usize,
            (clip.min.y * ppp).round().max(0.0) as usize,
        );
        let clip_max = (
            (clip.max.x * ppp).round().min(width as f32) as usize,
            (clip.max.y * ppp).round().min(height as f32) as usize,
        );
        raster::fill_mesh(
            buffer,
            width,
            height,
            &mesh.vertices,
            &mesh.indices,
            texture,
            clip_min,
            clip_max,
            ppp,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(rgba: [u8; 4], w: usize, h: usize) -> egui::epaint::ImageDelta {
        let image = egui::ColorImage::new(
            [w, h],
            vec![egui::Color32::from_rgba_premultiplied(rgba[0], rgba[1], rgba[2], rgba[3]); w * h],
        );
        egui::epaint::ImageDelta::full(
            egui::epaint::ImageData::Color(std::sync::Arc::new(image)),
            egui::TextureOptions::NEAREST,
        )
    }

    #[test]
    fn apply_textures_delta_applies_every_delta_of_an_id_in_order() {
        // 同じ id に全面更新と部分更新が積まれる（フォントアトラスの追記と同じ形）。最後の 1 件だけを
        // 採ると、全面更新が落ちて部分更新の相手が無くなる。
        let id = egui::TextureId::Managed(0);
        let freed = egui::TextureId::Managed(7);
        let mut delta = egui::TexturesDelta::default();
        delta.push(id, solid([10, 20, 30, 255], 2, 2));
        let mut partial = solid([99, 99, 99, 255], 1, 1);
        partial.pos = Some([1, 1]);
        delta.push(id, partial);
        delta.free(freed);

        let mut store = TextureStore::new();
        let to_free = apply_textures_delta(&mut store, &mut delta);

        let texture = store.get(&id).expect("全面更新が適用されていない");
        assert_eq!(texture.pixels[0], [10, 20, 30, 255], "全面更新が落ちた");
        assert_eq!(texture.pixels[3], [99, 99, 99, 255], "部分更新が落ちた");
        assert_eq!(to_free, vec![freed], "解放する id を返していない");
        assert!(
            delta.is_empty(),
            "delta を消費していない（drop の debug_assert に当たる）"
        );
    }

    #[test]
    fn rasterize_rounds_the_clip_rect_to_physical_pixels() {
        // clip の 4 端はどれも round で丸める。端ごとに、floor か ceil に替えると結果がずれる端数を与える:
        // min.x 1.6（floor なら 1）・max.x 6.6（floor なら 6）・min.y 0.4（ceil なら 1）・max.y 2.4（ceil なら 3）。
        // 全面を覆う白い矩形を描き（ppp 1.0）、round なら x が 2..7、y が 0..2 の画素だけが塗られる。
        let mut mesh = egui::epaint::Mesh::default();
        mesh.add_colored_rect(
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(8.0, 4.0)),
            egui::Color32::WHITE,
        );
        let clipped = [egui::ClippedPrimitive {
            clip_rect: egui::Rect::from_min_max(egui::pos2(1.6, 0.4), egui::pos2(6.6, 2.4)),
            primitive: egui::epaint::Primitive::Mesh(mesh),
        }];
        let (width, height) = (8, 4);
        let mut buffer = vec![0u32; width * height];
        rasterize(
            &mut buffer,
            width,
            height,
            &clipped,
            &TextureStore::new(),
            1.0,
        );
        for y in 0..height {
            for x in 0..width {
                let expected = (2..7).contains(&x) && (0..2).contains(&y);
                assert_eq!(
                    buffer[y * width + x] != 0,
                    expected,
                    "clip の端を round で丸めていない（x={x}, y={y}）"
                );
            }
        }
    }
}
