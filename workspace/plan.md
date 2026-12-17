# 計画: #1678 インデックスタブをサブタブと絞り込みで、行が増えても扱える形にする

## 目的と受け入れ条件

対象・除外の行が数十〜数百件になっても、目当ての行を探せて、追加ボタンと他のセクションが遠くならない形にする。モック: https://claude.ai/artifact/BAKzS6VhhW9jNoYBoF2nvC （「行が多いとき② サブタブ」「案A 行＋条件チップ」）。

受け入れ条件（括弧はテスト・確かめ方）:

1. インデックスタブの上部にサブタブ「対象 N」「除外 N」「オプション」が並び、押すと中身が切り替わる。N は絞り込み前の全件数（kittest: 押すと除外の行が出て対象の行が消える）
2. 最終構築日時はサブタブと同じ行の右に出る（目視）
3. 対象・除外の各サブタブの一覧の上に、絞り込み欄・「N 件中 M 件」・追加ボタン（除外は「候補から追加 ▾」も）が並ぶ（kittest）
4. 絞り込みは、対象はパス、除外は値を、大文字小文字を区別しない部分一致で絞る。空なら全件。0 件なら「当てはまる行はありません」を出す（単体テスト: 絞り込みの純関数。kittest: 打つと行が減り件数表示が変わる）
5. 絞り込み中に行を追加・編集・削除しても、`config.paths.scan` / `config.paths.exclude` の正しい添字の要素が変わる（単体テスト: 絞った一覧の表示位置 → 元の添字の対応。kittest: 絞り込んで 2 件目の「編集」を押すとその行のモーダルが開く）
6. 対象の行は、パスの下に拡張子を 1 つずつチップで並べ、`include_folders` が真なら「フォルダも登録」のチップを足す。チップは折り返す（kittest: 長いパスの行で本文がボタンに重ならない既存テストを対象行にも当てる）
7. 「よく使う除外」のセクションは無くなり、除外サブタブの「候補から追加 ▾」のメニューに同じ候補が並ぶ。未登録の分だけ足し、全部登録済みの候補は「追加済み」で押せない。メニューは候補を押しても閉じず（続けて足せる）、外を押すと閉じる（既存の `kittest_exclude_preset_adds_rules_once` をメニュー経由に直す）
8. 「オプション」サブタブに `search.show_hidden_system` と `search.include_path_env` のチェックがあり、「検索」タブからは消える（kittest: オプションでチェックを押すと draft が変わる。検索タブに 2 つのラベルが無い）
9. ダーティ点: 上の 2 フィールドの変更はインデックスタブに点を付け、検索タブには付けない。検索タブで編集する `search` の他のフィールド（例 `migemo_enabled`）の変更は検索タブに付け、インデックスタブには付けない（単体テスト）。インスタントタブが描く `search.instant_command_prefix` が検索タブに点を付ける既存の不整合は、この issue では扱わない（敵対的調査 B1）
10. 語を「対象」に揃える: サブタブ・空のときの文言・モーダル題・除外の説明文（`i18n.rs` の文言。英語は "Targets"）
11. インデックスタブを開いたときの既定は「対象」サブタブ（`IndexTabState::new()` の既定）。初回起動（`--tab` 指定なし）でインデックスタブが開くので、§3.3「スキャン対象を確認させる」を保つ

## 変更するファイル

- `snotra-settings/src/tabs/index.rs`: `IndexTabState` に `pub(crate) sub_tab: IndexSubTab`（`IndexSubTab` も `pub(crate)`。kittest が選ぶため）・`scan_filter: String`・`exclude_filter: String` を足す。ダーティ判定の 2 関数 `index_owned_search_differs`・`search_differs_outside_index` を置く（後者は `d.search` の複製の 2 フィールドを `s` の値に揃えてから比べる。フィールドを並べて比べない——将来の `search` のフィールドが黙って点から落ちるため・敵対的調査 W1）。`ui` をサブタブの見出し行＋サブタブごとの描画（`targets_view`・`exclusions_view`・`options_view`）に組み替える。`exclude_presets_section` を `exclude_presets_menu`（メニューの中身）へ変える。絞り込みの純関数 `filtered_indices(items, query, key) -> Vec<usize>` を足す。対象行の本文をチップ描画へ変える
- `snotra-settings/src/tabs/search.rs`: 「Visibility」「PATH executables」の 2 節を消す。`//!` の責務から「隠しファイル」を外す
- `snotra-settings/src/style.rs`: `chip(ui, text, ChipKind)`（拡張子＝中立・条件＝アクセント）、`sub_tabs(ui, selected, items)`（`selectable_value` の並びを枠で包む）、`filter_field(ui, text, hint) -> Response` を足す。チップの色トークン `CHIP_BG`・`CHIP_FG`・`CHIP_FLAG_BG`・`CHIP_FLAG_FG` を足す
- `snotra-settings/src/i18n.rs`: 足す `SubTabTargets`（"対象 {n}" / "Targets {n}"）・`SubTabExclusions`（"除外 {n}" / "Exclusions {n}"）・`SubTabOptions`（"オプション" / "Options"）・`HintFilter`（"絞り込み" / "Filter"）・`LabelFilterCount`（"{total} 件中 {shown} 件" / "{shown} of {total}"）・`LabelNoFilterMatch`（"当てはまる行はありません。" / "No matching items."）・`BtnAddFromPresets`（"候補から追加" / "Add common"）・`ChipIncludeFolders`（"フォルダも登録" / "Folders too"）。消す `HeadingScanTargets`・`HeadingExclusions`・`HeadingExcludePresets`・`ExcludePresetDescription`・`IndexScanExtensionsWithFolders`。文言を変える `LabelNoScanPaths`（"対象が設定されていません。"）・`ModalAddScanPath`/`ModalEditScanPath`（"対象を追加"/"対象を編集"、"Add target"/"Edit target"）・`ExclusionDescription`（「対象に登録したフォルダは…」）
- `snotra-settings/src/app.rs`: `SECTION_TABLE` の検索行を「`search` のうちインデックスへ移した 2 フィールドを除いた差」に、インデックス行を「`paths` の差か 2 フィールドの差」にする（判定は `index.rs` に置く関数 `index_owned_search_differs(d, s)` と `search_differs_outside_index(d, s)` を呼ぶ）。テスト: `field_mutations` に `search` の別フィールド（`migemo_enabled`）の変異を足す。新テスト `index_owned_search_fields_light_only_the_index_tab`。既存の kittest 3 本をサブタブ経由に直す（`kittest_exclude_modal_rejects_an_invalid_value` は絞り込み欄も TextInput になるので、モーダルの欄を `get_all_by_role(TextInput).last()` で取る・敵対的調査 B2。候補のテストはメニューを開く手順を足す）。新 kittest（サブタブ切替・絞り込み・絞り込み中の編集・オプションのチェック・検索タブに 2 つが無い）を足す
- `snotra-settings/SETTINGS-DESIGN.md`: レイアウト規約に「サブタブ」「絞り込み欄」「チップ」、共有ヘルパー表に 3 関数、カラートークンにチップの 4 色を足す。「長くなりうる行（よく使う除外）」の例を、候補メニューの行に合わせて直す
- `snotra-settings/CLAUDE.md`: 「draft / saved 二重状態モデル」の「更新は 1 箇所で足りる」を、`search` のうちインデックスへ移した 2 フィールドは `index.rs` の 2 関数が持つ旨に直す。タブ状態の表の `IndexTabState` の行にサブタブと絞り込みを足す
- `SPEC.md`: §7.2 の `[検索]` タブから 2 項目を消し、`[インデックス]` タブをサブタブ（対象／除外／オプション）・絞り込み・候補メニュー・2 項目の記述へ書き換える

## 実装の順序

1. 純関数とダーティ判定（`filtered_indices`・2 つの差の関数・`SECTION_TABLE`）を、失敗するテストから書く
2. `style.rs` のヘルパーとトークン、`SETTINGS-DESIGN.md`
3. `i18n.rs` のキー
4. `index.rs` の組み替え、`search.rs` の削除
5. kittest の修正と追加
6. `SPEC.md` §7.2

## 不変条件と異常系

- サブタブ・絞り込み文字列は `IndexTabState` だけに持ち、`Config` に入れない（`draft != saved` に影響しない。`config.toml`・`index.bin` の `config_hash` を変えない）
- 行の操作は必ず元の添字で行う。絞り込んだ一覧の位置を `config.paths.*[i]` に使わない（`filtered_indices` が元の添字を返す）
- 行ごとの `push_id` は元の添字で取る（対象行は今は包んでいないので新設・敵対的調査 B7）。各行の親 id が互いに違うので、絞り込みで行が出入りしても id 衝突と `warn_if_rect_changes_id` の赤枠は起きない見込み。行の中のボタンの id は先行行の数で変わりうるが、行に状態を持たないので害は無い（敵対的調査 B3）
- 絞り込み欄は対象・除外で別の明示 id を持つ（入力中に前置きのウィジェットが出入りしてもフォーカスを失わない・サブタブ間で同じ欄にならない。W3）。サブタブごとの描画を `push_id(sub_tab)` で包み、スクロール位置をサブタブごとに分ける（W7）
- 最小幅 520 でもサブタブ行が崩れないよう、見出し行は折り返せる並びにする（目視で確かめる。W4）
- 追加を保存したら・候補メニューで足したら、その一覧の絞り込みを空にする（足した行が絞り込みで隠れて「追加できていない」と見えるのを防ぐ・W5）。編集・削除では絞り込みを保つ
- Reset to default は `IndexTabState::new()` で作り直すので、サブタブは「対象」へ戻り絞り込みは空になる。Discard では保つ（Discard は `IndexTabState` を作り直さない）
- 0 件の一覧と、絞り込みで 0 件になった一覧は別の文言（`LabelNoScanPaths` / `LabelNoExclusions` と `LabelNoFilterMatch`）
- スキャンパスのフォルダ選択（`picker`）の結果はモーダルのパス欄へ入る。サブタブを切り替えても `poll` は毎フレーム呼ぶ（今の `ui` 冒頭の位置を保つ）
- 検索タブのダーティ点が、2 フィールドだけ変えたときに付かないこと（受け入れ条件 9）

## テスト方針と検証コマンド

- 単体テスト（`index.rs`）: `filtered_indices`（空クエリ・大文字小文字・0 件・元の添字）、ダーティの 2 関数
- 単体テスト（`app.rs`）: `index_owned_search_fields_light_only_the_index_tab`、`section_table_covers_all_config_fields`（変異を足して緑）
- kittest（`app.rs`）: 上の受け入れ条件 1・3・4・5・7・8
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」のうち当てはまるカテゴリを実行する。クラウドでは `cargo check/clippy -p snotra-settings --tests --target x86_64-pc-windows-gnu` まで。`cargo test -p snotra-settings` は PR CI（windows-latest）で走らせる。視覚は GPD 実機の Remote Control で `verify:tree` と目視

## SPEC.md・関連文書の更新

- `SPEC.md` §7.2（上記）。§3.3 の「設定画面をインデックスタブで自動表示し、ユーザーにスキャン対象を確認させる」は、初回は「対象」サブタブで開くので真のまま
- `snotra-settings/SETTINGS-DESIGN.md`（上記）
- `snotra-settings/CLAUDE.md`（上記。ファイルの増減は無く、7 タブのまま）

## 新しく導入する用語

- サブタブ（タブの中の切り替え。原語 sub-tab）: (A) 標準の語として通じる。初出の `SETTINGS-DESIGN.md` で一言添える
- 絞り込み（filter）・チップ（chip）: (A)

## 作業項目

### フェーズ 1: 判定とテスト

- [x] `filtered_indices` の失敗するテストを書き、実装する
- [x] ダーティ判定の 2 関数と `SECTION_TABLE` の失敗するテストを書き、実装する

### フェーズ 2: 見た目の部品

- [x] `style.rs` に `chip`・`sub_tabs`・`filter_field` とチップの色トークンを足す
- [x] `SETTINGS-DESIGN.md` に規約・ヘルパー・トークンを足す
- [x] `i18n.rs` のキーを足す・消す・文言を変える（日英）

### フェーズ 3: タブの組み替え

- [x] `index.rs` をサブタブ・絞り込み・チップ・候補メニュー・オプションへ組み替える
- [x] `search.rs` から 2 節を消し、`//!` を直す
- [x] 既存 kittest 3 本をサブタブ経由に直し、新 kittest を足す

### フェーズ 4: 仕様

- [x] `SPEC.md` §7.2 を書き換える
- [x] `snotra-settings/CLAUDE.md` のダーティ点の記述とタブ状態の表を直す

## 未確定（実装前に潰す）

- [x] （裁定）隠し/システム項目と `include_path_env` を検索タブからオプションへ移すか — 2026-12-17 決定カード「隠し/システム項目とPATHの設定を、検索タブからオプションタブへ移しますか」に Fine が「オプションタブへ移す」を選んだ
- [x] （裁定）サブタブ方式で進めるか、語を「対象」に揃えるか — 2026-12-17 スレッドでモックを比べ、Fine「このサブタブの方式で進めようか」「単語を揃えよう」（タブ名もモック上で「対象」に直した）
- [x] サブタブ見出しの件数は絞り込み前か後か — 前（全件）。絞り込み後の数は「N 件中 M 件」が持つ
- [x] 追加した行が絞り込みで隠れる問題 — 追加の保存で絞り込みを空にする（不変条件に記載）
- [x] Reset to default でサブタブが「対象」へ戻る — 許容する。Reset は全タブを既定へ戻す操作で、タブ状態も作り直す今の作法に揃う（W9）
- [x] 候補メニューを押したあと閉じるか — 閉じない（続けて足せる）。外を押すと閉じる（B5）
- [x] 絞り込みの照合 — `str::to_lowercase` の部分一致。`lower_composed` は `pub(crate)` で、探す補助に NFC の正確さは要らない

## 承認

- [x] 承認済み — 2026-12-17 / 問い: "この実装計画で実装に進めてよいですか" / 回答: "承認して実装へ進む"

## セルフレビュー

- リスク: 通常（永続形式・設定キー・公開 API・非同期・ガバナンス文書・網羅性要件のいずれにも当たらない。Config のフィールドは動かさず、UI の置き場所だけを変える）
- plan-review: 該当なし（通常リスク）
- エージェント数: 1（`/start-issue`「3b. 敵対的調査」の 1 体）
- 要対処: 敵対的調査の 13 件を反映（`workspace/research.md`「敵対的調査（adversarial-1678.txt）の採否」）
- 未検証: kittest と目視はクラウドで走らない。PR CI と GPD 実機で確かめる
- check スキル: なし（`/state-check` の母集団は検索 UI のモードで、設定アプリのタブ内状態は対象外。サブタブのリセット経路は不変条件に手で書いた。`/dry-check` は新しく足す `style.rs` の 3 関数を実装時に当てる）
- 散文の全件列挙: 該当なし（通常リスク）
