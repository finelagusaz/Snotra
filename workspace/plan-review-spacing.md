# plan-review-spacing（対象 issue #1582）

対象: `workspace/plan.md`。観点は (1) 網羅性 (2) インターフェースと不変条件。人の裁定 2 件は前提として受け取った。

## 要対処

1. **`field_height` と `params.inset` が丸めない `bar_inset` のまま残る。計画の受け入れ条件 4・不変条件と食い違う。**
   - `view.rs:889-890`: `let inset = metrics.bar_inset as f32; let field_height = (bar_height - 2.0 * inset).max(1.0);`。この `inset` は `SearchInputParams.inset` になり（`search_input_frame` の `input_corner_radius` 経由で丸めが 1 回入る）、外側 `Frame` は `view.rs:360` で別に丸める。
   - 計画は受け入れ条件 4 で「トーストのボタンの高さ = 入力欄の高さ（`bar_height − 2·丸めた面の余白`）」と書く。実際の入力欄の高さは丸めない式なので、`bar_padding` 30（7.5 → 8）ではボタン 29・入力欄 30、`bar_padding` 2（0.5 → 1）でもずれる。「同じ線に揃えるものは同じ丸めを通る」という不変条件にも反する。
   - 計画は「既存の不具合・範囲外」に置くが、作業項目は `view.rs:360` を `surface_inset` 経由に直す。同じ 1 箇所で `view.rs:889` の `inset` を `surface_inset` にすれば、不具合は直り、丸めの出現は 2 箇所（`layout.rs` の `surface_inset` と呼び出し）に集まる。既定（7）は 1px も変わらない。
   - 対処: `view.rs:889-890` を作業項目に入れる。テスト側 `view.rs:2337`（`inset = metrics.bar_inset as f32` と `field_height` を自前で組む `galley_margins`）も同じ式に直す。範囲外に残すなら、受け入れ条件 4 の「入力欄の高さ」を「丸めた面の余白で引いた高さ」と書き直し、`bar_padding` 2・30 で入力欄と一致しないことを受容欄へ足す。

2. **`layout::ICON_SIZE`（16）が、同じ意味の既存の値と二重になる。**
   - `src-tauri/src/icon.rs:22` に `const ICON_SIZE: i32 = 16;` がある。抽出するテクスチャの一辺で、`icon.rs:315-316` が使う。results は、そのテクスチャを 1:1 で `16.0` の矩形へ描く（`results_view.rs:395`）。
   - 計画は「今と同じ値」を新しい名前（`layout::ICON_SIZE`）で置くだけで、同名の別定数ができる。片方だけ変えるとテクスチャが補間でぼやける（計画自身が書く理由）。「片方だけが変わる将来」は挙がらないので、同じ概念である。
   - 対処: `icon.rs` の定数を `pub(crate)` にして results から参照する。`icon.rs` は Windows API を使うので、`layout.rs`（純粋核）へは置けない。置くなら `results_view.rs` に `ICON_SIZE` を置き、`icon.rs` の値と等しいことをテストで縛る。`layout::ICON_SIZE` を新設する案は採らない。

## 軽微

1. **トーストのボタンの枠線 `Stroke::new(1.0, color)`（`view.rs:188`）が、計画の作業項目に入っていない。** 計画は枠線の太さ 1 を「固定 px として残すもの」に挙げるが、`view.rs:443` に `SEARCH_INPUT_STROKE_WIDTH` が既にある。受け入れ条件 1「手書きの px リテラルが描画コードから消える」を文字どおりにするなら、`draw_toast_button` が同じ定数（または共通名）を読むようにする。
2. **トーストのボタンの上の隙間が 14 になる。** バー行の下の余白（面の余白 7）と、トースト行の上から面の余白 7 が足される。status 行の塗りは上を縮めず（`status_fill_rect` の doc）、入力欄との隙間が 7 になる。計画は「上端は一致しない」と書くが、縦の隙間が status 行の 2 倍になることは書いていない。意図なら受容欄へ 1 行、意図でないなら、ボタンの高さと上下の置き方を直す。
3. **`TEXT_INSET` を `as i8` で `Margin` へ渡す const。** 動作は確かめた（`const M = Margin::symmetric(T as i8, 2)` 形の const は rustc 1.100.1 でコンパイルでき、値は 4）。`4.5` のような小数を足すと、黙って切り捨てる。`view.rs` に `f64::from(SEARCH_INPUT_MARGIN.left) == TEXT_INSET` を縛るテストを足す。
4. **更新漏れになりやすい散文・テスト（全件）。** `results_view.rs:314`（doc「左端 8px 寄せ」）・`:389`（コメント「左 28px slot」）・`:608-610`（`FALLBACK_GLYPH_SIZE`・`ICON_CENTER_X` の doc）・`:615-618`（`fallback_glyph_corner_radius`）・`:1327`（テストが `super::FALLBACK_GLYPH_SIZE` の f32 で図形を探す。`layout::ICON_FRAME_SIZE` は f64 なので `as f32` が要る）。`view.rs:195-202`（`toast_button_corner_radius` の doc「ウィンドウの右の縁から `bar_inset` を丸めた値」）も、導出を変えるなら直す。`view.rs:1186-1188` のコメント「間隔の 8.0 を戻して境界にする」は、計画の方針（`+ 8.0` を消す）で偽になる。

## 網羅性の判定（自分で数えた結果）

`view.rs` 1〜1435 行（`#[cfg(test)]` は 1436 行から）と `results_view.rs` 1〜801 行の、余白・文字の位置・寸法のリテラル。

| 箇所 | 値 | 計画の扱い |
|---|---|---|
| `view.rs:52` `SEARCH_INPUT_MARGIN` | `(4, 2)` | 覆う（横を `TEXT_INSET` から作る。縦の 2 は残す） |
| `view.rs:70` `TEXT_EDIT_HINT_H_MARGIN` | 上の合計から導出済み | 変更不要 |
| `view.rs:172` | `w = 幅 + 16.0` | 覆う |
| `view.rs:174-175` | `center_y ∓ 11.0` | 覆う（`toast_button_height`） |
| `view.rs:177` | `w + 8.0` | 覆う |
| `view.rs:188` | `Stroke::new(1.0, ..)` | 軽微 1（要追加） |
| `view.rs:192` | `left + 8.0` | 覆う |
| `view.rs:213` | `bar_inset.round()` | 覆う |
| `view.rs:224` | `SEARCH_INPUT_MARGIN.leftf()` | 覆う（`text_column`） |
| `view.rs:360` | `inset.round() as i8` | 覆う |
| `view.rs:889-890` | 丸めない `inset`・`field_height` | 要対処 1 |
| `view.rs:1188` | `cursor_x + 8.0` | 覆う |
| `view.rs:130` `last_set_height: 52.0` | ウィンドウ高の初期値（余白でない） | 対象外 |
| `view.rs:1337` `0.5` | サイズ差の許容（余白でない） | 対象外 |
| `view.rs:926`・`results_view.rs:523` `item_spacing.y = 0.0` | 行ピッチ 0 の構造的な保証 | 対象外 |
| `results_view.rs:391` | `slot = 28.0 / 8.0` | 覆う |
| `results_view.rs:395` | `icon_size = 16.0` | 覆う（要対処 2 の扱いだけ直す） |
| `results_view.rs:397・596・610` | `ICON_CENTER_X = 14.0` | 覆う |
| `results_view.rs:416` | `right - 8.0` | 覆う |
| `results_view.rs:608` | `FALLBACK_GLYPH_SIZE = 14.0` | 覆う |
| `results_view.rs:572-589` | スクロールバー（`scrollbar_edge_inset` から導出済み） | 変更不要 |

- **`bar_inset` の丸め（`.round()`）**: 非テストの描画コードに 3 箇所（`layout.rs:140`・`view.rs:213`・`view.rs:360`）。計画の数と一致する。`results_view.rs` には 0 件。`view.rs:2337` はテストで丸めない（要対処 1）。
- 余白・文字の位置・寸法のリテラルは、要対処 1・2 と軽微 1 を除いて計画が覆う。SPEC §11 が許す固定 px（`TEXT_INSET`・`ICON_FRAME_SIZE`・縦の margin 2・枠線の太さ）の扱いは妥当。
- SPEC §11 の px 写し（status 行・トースト・結果行の 3 箇条）は、`SPEC.md` の §11 範囲を grep して、計画の特定と一致した（19・20・21・22・27 行目）。22 行目（font 比率）は触らない。

## 不変条件の算術（f64 の `round` は 0.5 を 0 から遠い側へ丸める）

| bar_padding | bar_inset | 面の余白 | text_column | アイコン枠の中心 | アイコンありの文字の左端 | ボタンの高さ（font 15） |
|---|---|---|---|---|---|---|
| 28（既定） | 7 | 7 | 11 | 14 | 28 | 29 |
| 0 | 0 | 0 | 4 | 7 | 14 | 15（= 行の高さ） |
| 2 | 0.5 | 1 | 5 | 8 | 16 | 15 |
| 10 | 2.5 | 3 | 7 | 10 | 20 | 26 |
| 30 | 7.5 | 8 | 12 | 15 | 30 | 29（入力欄は 30。要対処 1） |
| 100 | 25 | 25 | 29 | 32 | 64 | 65 |

- 既定: 入力欄の文字 11（`Frame` 7 + `TextEdit` margin 4）・status 行 11・トースト本文 11・アイコンの中心 14（枠 7〜21、アイコン 6〜22）・アイコンありの文字 28・ボタンの高さ 29 は、いずれも現状と一致する。`bar_padding` 10 で入力欄の枠・status 行の塗り・アイコン枠の左端が 3 に揃うことも、数式どおりである。
- `bar_padding` 0 でアイコンが x = −1 から始まり文字（14）と 1px 重なること、ボタンの高さが行の高さに等しくなることも、計画の記述どおりである。
- results の文字の右の限界 11 は、既定のスクロールバー（縁から 3〜13）と 2px 重なる。計画の記述（今は 5px）と一致する。
- トーストの省略の境界: 現状 `cursor_x + 8.0`（= ボタン群の左端）から、ボタン群の左端 − 面の余白（`cursor_x`）へ変わる。`+ 8.0` を消す方針と矛盾しない。ボタンの間隔を `cursor_x -= w + 面の余白` の 1 箇所に置けば成り立つ。
- **`layout.rs` の `//!`（6 行目）の「egui へ問うのは行高の丸め規則ただ 1 つ」は壊れない。** 追加する関数・定数はすべて f64 の算術だけで、egui を呼ばない。`TEXT_INSET` は `layout.rs` に置き、`view.rs` で `egui::Margin::symmetric(TEXT_INSET as i8, 2)` を const として作れる（scratch の rustc 1.100.1 で確認した）。依存の向きは `view.rs` → `layout.rs` で、逆向きの `egui` 依存は生じない。

## 未検証

- 実機の撮影による画素の位置（文字の左端・ボタンの寸法）。実装前なので測れない。
- `window_coordinator.rs` の `position_results_below_main` が main と results を同じ x・同じ幅に置くこと。計画の前提として受け取り、読んでいない。
- DPI 125% 以上での丸め。
- `bar_padding` 0 でボタンの文字（`button_size`）が高さ（15）に収まるか。計画は受容欄に入れており、算術では確かめていない。
- 追加する関数のコンパイル・clippy（`Cargo.toml` の `workspace.lints.clippy` は `disallowed_methods` のみ deny で、cast 系の lint は見当たらない）。

## 再照合（plan.md 修正後・差分のみ。対象 issue #1582）

### 要対処
なし。

### 軽微
1. **同じ量が 2 つの式になる。** 入力欄の中身の高さ（`view.rs` のバー描画部の `field_height`）とトーストのボタンの高さ（`layout::toast_button_height`）は、どちらも `bar_height − 2·surface_inset` である。計画は式を 2 か所に書く。計画が足す境界 30 のテストは、`field_height` が `update` の中にあるので、そのままでは測れない。純粋関数を 1 つ（例: `layout::field_height(bar_height, bar_inset)`）にして両方が呼ぶ形にすると、重複もテストの置き場の問題も消える。置かないなら、テストをどこで測るかを計画に書く。
2. **`Metrics::bar_inset` の doc**（`layout.rs`「高さ `bar_height - 2*bar_inset`」）、`view.rs` のバー描画部のコメント（「`bar_height - 2*inset` に固定」）、`layout.rs` のテスト `bar_inset_leaves_symmetric_room_for_field` は、丸めた余白で引く形に変わると、小数の `bar_inset` で偽になる。計画の「偽になる doc・コメント」の列挙に入っていない。

### 確認できたこと（解消・新しい不整合なし）
- **ICON_SIZE:** `src-tauri` は lib を持たない単一の bin（`src/lib.rs` なし）で、`main.rs:15` の `mod icon;` は `#[cfg]` なし。既に `results_view.rs:246` が `crate::icon::IconCacheState` を読んでいる。よって `pub(crate) const ICON_SIZE: i32` を `crate::icon::ICON_SIZE` で読める。`icon.rs` の消費は `:315-316` の `as u32` だけで影響しない。results 側は i32 → f32 の `as f32` が要る。`commands/mod.rs:17` の `mod icon;` は別ファイル（`commands/icon.rs`）で、衝突しない。
- **`field_height` の他の経路:** 使用は `SearchInputParams`（`view.rs:266`）・`add_sized`（`:404`）・生成（`:890`・`:901`）と、テストの `params`（`:1586`・`:1834`・`:2029`・`:2237`・`:2340`）だけ。`:1586`・`:1834`・`:2029`・`:2237` は固定値で本番の導出を通らず、影響を受けない。直すのは `:2340`（`galley_margins`）の 1 箇所。`params.inset` を丸めても、`input_corner_radius` の丸めは冪等で変わらない。`main_window_height` は `bar_height` だけを使い、影響を受けない。既定（`bar_padding` 28・inset 7）は全箇所で値不変。
- 軽微 1〜4（枠線・隙間 14・`TEXT_INSET` の一致テスト・doc 列挙）は plan.md に取り込まれている。

### 未検証
- 追加する純粋関数・`pub(crate)` 化のコンパイルと clippy（実装前）。
- 撮影での隙間 14 の見え方。
- `bar_height - 2*bar_inset` を写した散文が SPEC・docs にあるかの全件 grep（`layout.rs` と `view.rs` だけ確認した）。
