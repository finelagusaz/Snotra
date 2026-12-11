# 調査: #1648 フォーカス枠と入力欄のコントラストを 3:1 以上にする

## issue の要約

検索入力欄のフォーカス枠は、フォーカス中だけ `hint_text_color`（控えめな文字）の 1px で描く（#1577）。#1579 の実測では、枠と入力欄（`input_background_color`、パネル）の WCAG コントラスト比は Obsidian 2.97・Paper 5.13・Solarized 2.42・Monokai 2.23 で、WCAG 1.4.11（非テキストのコントラスト）の 3:1 を満たすのは Paper だけである。issue は、プリセットの値を直すのではなく、描画のときに派生させる案を先に検討するよう求めている。受け入れ条件は次の 2 つ。

- 4 プリセットで、枠と入力欄の比が 3:1 以上であることをテストで固定する
- 比が既に足りている色（Paper）は変えない

## 関連するファイル・シンボル

- `src-tauri/src/egui_shell/view.rs`
  - `search_input_frame(visuals, inset, focused)`: 枠線の色を `visuals.weak_text_color()` から読む（フォーカス中だけ。それ以外は `TRANSPARENT`）
  - `search_input_ui`: 入口で `visuals.weak_text_color = Some(input_visuals.hint)` を書く。同じ値を TextEdit の hint の文字色にも使う（egui が hint の色を `weak_text_color` で無条件に上書きする・#654）
  - `InputVisuals { input_bg, selection, hint }`: `update()` の中で `VisualSnapshot` から詰める（`input_visuals` の構築部）
  - テスト `search_input_frame_uses_theme_focus_ring_and_corner_radius`（枠の色 = `test_visuals().hint` を assert）、`search_input_frame_keeps_outer_margin_and_derives_corner_radius_from_inset`、補助関数 `input_frame_shapes`・`test_visuals`
- `src-tauri/src/egui_shell/visual.rs`
  - `//!`「色の役割と、場所 × 要素の対応」: 控えめな文字 = 「補助の文字・フォーカス枠・押せない状態・スクロールバーのつまみ」。main・入力欄の行「hint・フォーカス枠 | 控えめな文字」
  - `VisualSnapshot { hint, selection_on_surface, input_bg, .. }`、`visual_snapshot`、`selection_on(selection, under, text)`（不透明でなければ素通し → `distinct_from`）
- `snotra-core/src/config/contrast.rs`
  - `contrast_ratio`、`distinct_from(fill, under, toward)`（下限 `MIN_SELECTION_CONTRAST = 1.3`、寄せる割合の上限 `MAX_MIX = 0.5`、刻み `MIX_STEPS = 32`）
  - テスト `contrast/tests.rs`（WCAG の端点、届いている色は不変、上限、格子での保証）
- `snotra-settings/src/tabs/visual.rs`
  - `PRESETS`（4 プリセットの 5 色）
  - テスト `presets_keep_selection_distinguishable`（プリセットの値そのものに `distinct_from` を当てる。`snotra-settings/CLAUDE.md` の例外 4）
- `SPEC.md` §11
  - 規範: 「5 色は役割として読む…ヒント文字色 = 控えめな文字（補助の文字・フォーカス枠・押せない状態）」「選択は、その下の色から見分けられなければならない…」
  - as-built: 「検索入力欄の枠は、フォーカス中だけ `hint_text_color` の 1px の枠線を描く…」
- `docs/glossary.md`: #1578 で色の役割の語を足している（地・パネル・文字・控えめな文字・選択）

## 実測（プリセットの値で、控えめな文字を文字の側へ寄せたとき）

node で WCAG の式をそのまま書いて、`contrast.rs` と同じく sRGB の値の上で 1/32 刻みに寄せて測った。

| プリセット | 枠/パネル（今） | 文字/パネル | 3:1 に届く最小の割合 | 寄せた色 | 比 |
|---|---|---|---|---|---|
| Obsidian | 2.97 | 8.88 | 1/32 | `#838383` | 3.09 |
| Paper | 5.13 | 16.87 | 0（寄せない） | `#666666` | 5.13 |
| Solarized | 2.42 | 4.11 | 13/32 | `#697d82` | 3.01 |
| Monokai | 2.23 | 10.27 | 6/32 | `#8e8a7a` | 3.16 |

4 つとも、今の `MAX_MIX = 0.5`（16/32）の内側で届く。

## 再利用できる既存のパターン

- `distinct_from` の形（届いていれば変えない・届かなければ `toward` へ線形に寄せ、最初に届いた色を返す）は、そのまま当てはまる。違うのは下限（1.3 → 3.0）と、寄せる上限の理由だけである
  - 選択の帯で上限を 0.5 にした理由は「帯の上に文字が載るので、寄せきると読めない」。枠線の上には文字が載らないので、この理由は当たらない
- `selection_on` の半透明ガード（選択色か下の色が半透明なら素通し）。枠も同じ判断が当たる（premultiply で暗くなった RGB の比には意味が無い）
- 置き場所ごとの派生を `VisualSnapshot` に持たせ、view へは `InputVisuals` で渡す形（`selection_on_surface` と同じ）
- 設定画面のテストでプリセットの値そのものに当てる形（`presets_keep_selection_distinguishable`）

## 技術的な制約

- 枠線の色と hint の文字色は、今は同じ `weak_text_color` から来ている。枠だけを変えるには、`search_input_frame` が `weak_text_color` ではない値を受け取る必要がある。hint の文字色（`weak_text_color`）は変えない（issue の範囲外）
- `InputVisuals` の 3 フィールドは同型（`Color32`）で、呼び出し側で取り違えても型でもテストでも検出されない（同 struct の doc）。フィールドを足せば、その面がもう 1 つ増える
- `contrast.rs` は egui に依存しない・確保しない・panic しない（`//!`）。下限と上限を引数にする形でもこの制約は守れる
- `MIN_SELECTION_CONTRAST` を上げてはならない（上げると見えているテーマの選択の色まで動く。同 doc）。枠の下限は別の定数にする
- `snotra-settings` と `src-tauri` は互いを参照できない。プリセットの値と派生が出会えるのは設定画面のテストだけである（`snotra-settings/CLAUDE.md` 例外 4）

## 未解決の疑問

1. 寄せる上限を何にするか。枠線の上に文字は載らないので 1.0（文字の色まで寄せきる）でもよい。1.0 なら「文字/パネル ≥ 3 のテーマでは必ず届く」と言える（寄せきった端点が文字の色そのもの）。0.5 のままだと保証の形は格子で測る必要がある
2. `distinct_from` を一般化する（下限と上限を引数に取る関数を作り、`distinct_from` はそれを 1.3 と 0.5 で呼ぶ）か、枠専用の関数を足すか
3. スクロールバーのつまみ（控えめな文字）とトラック（パネル）、hint の文字（控えめな文字）とパネルの比も同じく低い（hint/パネルは枠と同値）。issue の範囲は枠だけである。範囲外として残すことを PR に書く
4. （解消）これは仕様変更である。SPEC §11 の as-built（「`hint_text_color` の 1px の枠線」）が変わり、新しい規範として「フォーカス枠はパネルから 3:1 で見分けられる」を足す
5. 枠は、パネルだけでなく地にも接する。判定はパネルだけで行う（枠は入力欄の外形の内側に描かれ、輪郭を示す相手はパネルである）。4 プリセットでは、パネルで 3:1 に届いた時点で地との比も 3 を超える（敵対的調査で測定）。カスタムテーマで地との比が足りない場合は範囲外とし、PR に書く

1〜3 の決定は `plan.md`「設計」にある（上限 1.0・`lift` へ寄せて 2 つの公開関数・範囲外として残す）。

## 敵対的調査（`workspace/adversarial-1648.txt`）

壊せた項目は 0 件、壊せなかった項目は 5 件。前提が欠けていた点の所見（⚠️）が 4 件あった。

| 争点 | 結果 | 採否 |
|---|---|---|
| 枠の色の経路は `search_input_frame` の `weak_text_color` だけ | 壊せず（egui `text_edit/builder.rs` で `frame` を渡すと既定の枠は置き換わる。呼び出しは 1 か所） | — |
| プリセットの最小の割合（1/32・0・13/32・6/32） | 壊せず。`contrast.rs` と同じ f32 で再計算しても一致。Solarized は 13/32 で 3.0064、余裕 0.006 | 採る: 余裕が小さいので、settings のテストでプリセットの値そのものに当てる（計画どおり） |
| 枠の色を変えても hint の文字色は変わらない | 壊せず（別の引数で渡す形なら）。`weak_text_color` の値を変える形にすると hint まで変わる | 採る: 計画は `InputVisuals::focus_ring` を引数で渡す形で、style の 3 値は増やさない |
| 上限 1.0 なら文字/パネル ≥ 3 で必ず届く | 壊せず（`mix(.., 32/32) == toward` を確認。ただし文字が不透明なとき） | 採る（次の行） |
| 仕様変更で、永続形式は変えない | 壊せず | — |
| ⚠️ 文字が半透明だと端点の RGB が premultiply 後の値になる | `selection_on` は文字の alpha を見ないが、枠は端点が文字そのものなので同じ省略は当たらない | 採る: 枠の半透明ガードは控えめな文字・パネル・文字の 3 色を見る |
| ⚠️ 枠は地にも接する | カスタムテーマで地との比が足りないことがありうる | 範囲外として残す（上の 5） |
| ⚠️ 1px の線のアンチエイリアスで薄まる影響は測っていない | — | 採る: カテゴリ D の撮影で、描かれた画素の色を読む |
| ⚠️ `visual.rs` の `//!` の対応表が偽になる | — | 計画に既に入っている。style の 3 値の散文は、引数で渡す形なので偽にならない |

利用者の実 `config.toml` は Solarized プリセットと 5 色とも一致し、半透明もカスタムテーマも無かった（前提とのずれ無し）。
