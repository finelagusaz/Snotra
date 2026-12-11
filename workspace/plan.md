# 計画: #1648 フォーカス枠と入力欄のコントラストを 3:1 以上にする

## 目的と受け入れ条件

検索入力欄のフォーカス枠を、パネル（入力欄背景色）から WCAG 1.4.11 の 3:1 で見分けられる色で描く。プリセットの値は変えず、描画のときに派生させる（カスタムテーマにも効く）。

- 4 プリセットで、描かれるフォーカス枠と入力欄背景色の比が 3:1 以上である（設定画面のテストで、プリセットの値そのものに派生を当てて固定する）
- 比が既に 3:1 以上の色（Paper）は 1 ビットも変えない（同じテストで「寄せたか」を固定する）
- hint の文字色・スクロールバーのつまみ・その他の控えめな文字の用途は変えない
- 文字色がパネルに対して 3:1 以上のテーマでは、控えめな文字が何色でも枠は 3:1 に届く（core のテストで格子の上で確かめる）

## 設計

選択の帯の派生（`distinct_from`、#1578）と同じ形にする。

- 枠の色 = 控えめな文字を、パネルの上で 3:1 に届くまで文字の色へ sRGB の値の上で寄せた色。届いていれば変えない
- 寄せる上限は 1.0（文字の色まで寄せきってよい）。選択の帯の上限 0.5 は「帯の上に文字が載る」ためで、枠線の上には何も載らない。上限 1.0 なら、文字とパネルの比が 3:1 以上のテーマでは必ず届く（寄せきった端点が文字の色そのもの）
- 控えめな文字・入力欄背景色・文字のどれかが半透明なら寄せない。premultiply 後の RGB の比には意味が無く、上限 1.0 では端点が文字そのものになるので、`selection_on` と違って文字の alpha も見る（敵対的調査の所見）
- 判定の相手はパネルだけにする。枠は地にも接するが、4 プリセットではパネルで届いた時点で地とも 3 を超える。カスタムテーマで地との比が足りない場合は範囲外とし、PR に書く
- 判定と寄せ方の本体は `contrast.rs` に 1 本だけ置き、下限と上限だけが違う 2 つの公開関数（`distinct_from` と新しい `focus_ring_from`）がそれを呼ぶ

プリセットでの結果（調査の実測）: Obsidian `#808080`→`#838383`（3.09）、Paper 不変（5.13）、Solarized `#586e75`→`#697d82`（3.01）、Monokai `#75715e`→`#8e8a7a`（3.16）。

## 変更するファイル

- `snotra-core/src/config/contrast.rs`
  - 新設: `pub const MIN_FOCUS_RING_CONTRAST: f32 = 3.0`、`pub fn focus_ring_from(ring, under, toward) -> [u8; 3]`
  - 新設（private）: `lift(fill, under, toward, floor, max_steps)`。`distinct_from` の本体をここへ移し、`distinct_from` は `lift(.., MIN_SELECTION_CONTRAST, MAX_MIX 相当)` を呼ぶだけにする。`distinct_from` の結果は 1 ビットも変えない
  - `//!`（冒頭の 1 文）に枠の派生を足す。`MAX_MIX` の doc（理由が選択の帯に固有であること）と、`distinct_from` の doc の「保証の範囲」は、枠の上限と保証が別であることが読めるよう、`focus_ring_from` の doc と書き分ける
- `snotra-core/src/config/contrast/tests.rs`: `focus_ring_from` のテストを足す。冒頭の doc に枠を足す
- `src-tauri/src/egui_shell/visual.rs`
  - `VisualSnapshot` に `focus_ring: egui::Color32` を足し、`visual_snapshot` で `focus_ring_from` から導く（private 関数 `focus_ring_on(hint, input_bg, text)`。3 色のどれかが半透明なら `hint` を素通し）
  - `selection_on` は変えない（文字の alpha を見ない判断のまま。ガードの対象が違うので共有しない）
  - `//!` の対応表: 「hint・フォーカス枠 | 控えめな文字」を「hint | 控えめな文字」と「フォーカス枠 | パネルの上の控えめな文字（`VisualSnapshot::focus_ring`）」に分ける。寄せる規則の段落（「選択は『どこに置くか』で色が変わる」と半透明の段落）に枠を足す。役割の表の「控えめな文字」の行は、枠が控えめな文字から導かれるので変えない
  - テストを足す。あわせて「寄せるテーマでも `s.hint` は config の値のまま」を assert する（`hint` に寄せた色を詰める取り違えを、今のテストは捕まえない）
- `src-tauri/src/egui_shell/view.rs`
  - `SearchInputParams` に `focus_ring: egui::Color32` を足し、`update()` の `params` の構築で `visual.focus_ring` を詰める。`InputVisuals`（ui へ適用する style の 3 値）には足さない。枠は `TextEdit::frame` へ渡す値で、`SearchInputParams` の「TextEdit へ渡す値」の側に属する。これで view.rs の `//!` と `src-tauri/CLAUDE.md` の「3 値」の散文は真のまま残る
  - `search_input_frame` の引数に枠の色を足し、`visuals.weak_text_color()` を読まないようにする。`search_input_ui` は `params.focus_ring` を渡す
  - `search_input_frame` の doc（「枠線は `weak_text_color`（= `hint_text_color`）」）を直す
  - テスト `search_input_frame_uses_theme_focus_ring_and_corner_radius`（期待値と doc）と `search_input_frame_keeps_outer_margin_and_derives_corner_radius_from_inset`（直接の呼び出し 2 か所）、補助 `test_params` を直す。`test_params` の `focus_ring` は `test_visuals().hint` とも `TEST_TEXT_COLOR` とも違う色にし、枠が `hint` を読む取り違えで赤になるようにする
- `snotra-settings/src/tabs/visual.rs`: テスト `presets_keep_focus_ring_visible` を足す。4 プリセットで枠/パネル ≥ 3、寄せるのは Paper 以外の 3 つ、あわせて枠/地 ≥ 3（地との比をパネルで判定しない前提を、プリセットについては固定する）
- `snotra-settings/CLAUDE.md`: 例外 4 の例に新しいテストを足すかを確かめる（例の列挙ではなく「例」なので、足さずに済むならそのまま）
- `SPEC.md` §11
  - 規範: フォーカス枠はパネルから 3:1 で見分けられなければならない（不透明なときに限る）。届かないときだけテキスト色の側へ寄せる。届いている色・config・色見本は変えない。テキスト色がパネルに対して 3:1 以上なら必ず届く。正本は `contrast.rs` の `focus_ring_from`
  - 役割の規範のヒント文字色の括弧（「補助の文字・フォーカス枠・押せない状態」）は、枠がヒント文字色から導かれるので残す
  - as-built「検索入力欄の枠」: 「`hint_text_color` の 1px の枠線」を「パネルの上の控えめな文字（上の規範）の 1px の枠線」に直す

## 実装の順序

1. core: `lift` へ移す（`distinct_from` の既存テストが緑のまま）→ `focus_ring_from` を足す（Red → Green）
2. settings: プリセットのテストを足す
3. src-tauri: `visual.rs` → `view.rs`（テストを先に直して赤にしてから配線する）
4. SPEC §11 と各 `//!` / doc

## 不変条件と異常系

- `distinct_from` の出力は変えない（既存のテストと設定画面の `presets_keep_selection_distinguishable` が守る）
- `MIN_SELECTION_CONTRAST` は変えない
- hint の文字色は `weak_text_color` のまま（`input_frame_shapes` 系のテストで hint の色の assert が残る）
- 半透明（`#RRGGBBAA`）の控えめな文字か入力欄背景色では、枠は控えめな文字のまま
- 退化入力（3 色が同じ・文字とパネルが同じ）でも panic せず値を返す
- `contrast.rs` は確保しない・panic しない（config の read guard の中で毎フレーム呼ばれる）

## テスト方針と検証コマンド

- core（`contrast/tests.rs`）
  - 届いている色は変えない
  - 届かない色は 3:1 に届き、寄せる割合は最小の刻み（1 つ手前の刻みは届かない）
  - 格子の上で、文字/パネル ≥ 3 なら必ず届く
  - 退化入力で値を返す
  - `distinct_from` が上限 0.5 で止まることの既存テストが残る（`lift` へ移しても上限が混ざらない）
- settings: 4 プリセットで比 ≥ 3、寄せるのは Paper 以外の 3 つ
- src-tauri（`visual.rs`）: `focus_ring` が `focus_ring_from` と等しい、半透明の素通し（控えめな文字・入力欄背景色・文字のそれぞれが半透明）、届いている色は不変、寄せても `hint` は config のまま
  - 半透明の fixture は、ガードを消すと寄せて落ちる alpha を選ぶ（選択の帯の `selection_on_a_translucent_surface_is_passed_through` が `F0` を選んだのと同じ理由。下限が 3.0 なので閾値が違う。実装時に測り、テストの doc に値を書く）
- src-tauri（`view.rs`）: フォーカス中の枠が `SearchInputParams::focus_ring` で描かれ、`hint` では描かれない
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A・E・F（`verify:tree`）。カテゴリ D: 4 プリセットで入力欄にフォーカスがある main を撮り、枠の色を画素で読む
- 変異注入（委譲先が行う。`/implement`「3b. 委譲へ渡すもの」）: 恒等の `focus_ring_from`、下限 2.9、上限 0.5、`lift` で `distinct_from` の上限と枠の上限を取り違える、枠に `hint` を渡す取り違え、`VisualSnapshot::hint` に寄せた色を詰める取り違え、半透明ガードの除去（3 色それぞれ）
  - `update()` で `params.focus_ring` に `visual.hint` を詰める取り違えは、main view をヘッドレスで動かす仕組みが無いので、どのテストも捕まえない（#1649）。カテゴリ D の撮影だけが見る。PR に書く

## SPEC.md・関連文書の更新

- `SPEC.md` §11（上記）。仕様変更である
- `docs/glossary.md`: 新しい語は足さない（「フォーカス枠」「控えめな文字」「パネル」は既出）

## 作業項目

### Phase 1 — core

- [x] `contrast.rs` の本体を `lift` へ移し、`distinct_from` を薄くする（既存テスト緑）
- [x] `focus_ring_from` と `MIN_FOCUS_RING_CONTRAST` のテストを書き（Red）、実装する（Green）
- [x] `contrast.rs` の `//!` を直す

### Phase 2 — settings

- [x] `presets_keep_focus_ring_visible` を足す

### Phase 3 — src-tauri

- [x] `visual.rs`: テスト → `focus_ring` の派生 → `//!` の表
- [x] `view.rs`: テストを直して赤 → `SearchInputParams`・`search_input_frame`・`update()` の配線 → doc

### Phase 4 — 文書と検証

- [x] `SPEC.md` §11 の規範と as-built
- [x] `snotra-settings/CLAUDE.md` 例外 4 の要否を確かめる — 不要（例として 1 件を挙げる書き方で、列挙ではない）
- [x] `verify:tree`（カテゴリ A・E・F） — R1 abe22e1a: green（A 9 本・E・F 全 exit 0、warnings 0）。委譲: 指摘 Critical/High/Medium 0・Low 3（いずれも挙動を変えない ⚠️: 下限 2.9 を core は前提の assert でしか捕まえず settings が捕まえる／1px のAAは撮影でしか見えない／update() の詰め違いは検知器なし）。変異 11 本中 10 本赤（assert）、緑 1 本は update() で focus_ring に hint を詰める変異（予想どおり・#1649）。巻き戻しは sha256 で一致。実地の確かめは該当なし（手順・ツールの挙動を述べない）
- [x] カテゴリ D: 4 プリセットのフォーカス枠を撮影して画素で読む（1px の線がアンチエイリアスで薄まっていないかも見る） — 開発版・倍率 100%・隔離プロファイル。4 辺とも外側 1px が枠の色（±1）、内側 1px がパネルとの中間色。期待色は Obsidian #838383・Paper #666666・Solarized #697D82・Monokai #8E8A7A で一致し、hint の文字はヒント色のまま。ラスタの ±1 の揺れ込みの実画素の比は Obsidian 3.05・Paper 5.13・Solarized 2.96〜3.01・Monokai 3.12（Solarized は名目 3.006 の余裕を ±1 が食う。PR の残余へ）

## 範囲外として PR に書くもの

- hint の文字・スクロールバーのつまみとパネルの比（控えめな文字の他の用途）
- 枠と地（背景色）の比（カスタムテーマで足りないことがありうる）

## 未確定（実装前に潰す）

- [x] 敵対的調査の所見を反映する — 壊せた項目 0・⚠️ 4 件。文字の半透明ガードを設計へ足し、地との比を範囲外に置いた（`research.md`「敵対的調査」）
- [x] 独立導出（`workspace/plan-review-1648-derive.txt`）と突き合わせる — 下の「セルフレビュー」に結果を書いた
- [x] `formal/` が `distinct_from` を名指していないか — `git grep "distinct_from\|contrast" formal/` は 0 件。`lift` へ移しても指紋は動かない

## セルフレビュー

- リスク: 高（`snotra-core` に公開関数を足し、`src-tauri` と `snotra-settings` の 2 crate から呼ぶ。複数モジュール間のインターフェースの新設）
- plan-review: 独立導出（Step 2b）1 体。計画を見せず、issue の WHAT だけを渡した。委譲先は workspace/ の計画を読んでいない・目にしていないと申告した。Grep の path にルートを 1 度渡したが、glob で許可ディレクトリへ絞っており、結果に workspace/ は出ていないと申告した
- エージェント数: 2（3b の敵対的調査 1・独立導出 1）
- 要対処: 4 件を反映した
  - 枠の色を運ぶ経路を `InputVisuals` から `SearchInputParams` へ替えた（`InputVisuals` は ui へ適用する style の値で、枠は TextEdit へ渡す値。替えないと「3 値」の散文が 7 か所で偽になる）
  - `MAX_MIX` の doc と `distinct_from` の「保証の範囲」を直す対象に足した
  - `VisualSnapshot::hint` が寄せても config のままであることのテストを足した
  - 半透明の fixture の alpha を、下限 3.0 で測り直すことを足した
- 判断の不一致: 寄せる上限。導出は 0.5 の共有を推した（⚠️ 確信は中程度と自己申告）。計画は 1.0 のままにする。0.5 の理由は「帯の上に文字が載る」で枠には当たらず、1.0 なら「文字/パネル ≥ 3 で必ず届く」という格子に頼らない保証が言える。4 プリセットの結果はどちらでも同じ（最大の Solarized で 13/32 < 16/32）
- plan ∖ 導出: 無し（導出は `SearchInputParams` の 2 か所と `test_params` を挙げ、計画の対象と一致した）
- 未検証: 1px の線のアンチエイリアス（カテゴリ D で見る）。`update()` での詰め違い（検知器が無い・#1649）
- check スキル: なし（`/dry-check` は実装時。新しい関数は `distinct_from` と本体を共有する設計にしてある。`/persistence-check` は該当しない。永続形式を変えない）
- 散文の全件列挙: 語 5（`search_input_frame`・`weak_text_color`・フォーカス枠・`distinct_from`・`MAX_MIX`） / 総件数 56 行 / ★未掲載 0（計画へ足した 0） / ☆行未掲載 0（計画へ足した 0）。`src-tauri/CLAUDE.md` の「3 値」の行は、枠を `SearchInputParams` で運ぶので真のまま残る。独立導出も概念語で別に数え、偽になる 4 か所と不完全になる 5 か所がすべて計画の変更対象に入っていることを確かめた

## 承認

- [x] 承認済み — 2026-12-11 / 問い: "この計画でよろしければ、承認のお言葉をくださいませ。そのまま実装へ進みます。直したい点があれば、`plan.md` へ注釈を書いていただいても構いません。" / 回答: "ok"
