# 調査: #1678 インデックスタブをサブタブと絞り込みで、行が増えても扱える形にする

## issue の要約

- インデックスタブ（`snotra-settings/src/tabs/index.rs`）は「スキャン対象」「除外」「よく使う除外」を 1 本のスクロールに縦へ並べている。行が数十〜数百件に増えると、下のセクションが遠くなり、探す手段も無い。
- 合意した形（モック https://claude.ai/artifact/BAKzS6VhhW9jNoYBoF2nvC の「行が多いとき② サブタブ」「案A」）:
  - タブ上部にサブタブ「対象 N／除外 N／オプション」。最終構築日時は右上
  - 対象・除外の一覧の上に、絞り込み欄（部分一致）・「N 件中 M 件」・追加ボタン
  - 対象の行は `style::list_item` のまま。条件（拡張子・フォルダも登録）はパスの下にチップで並べて折り返す。既定値の条件は出さない
  - 「よく使う除外」はセクションをやめ、除外タブの「候補から追加 ▾」メニューへ
  - `search.show_hidden_system` と `search.include_path_env` のチェックを「オプション」へ移し、「検索」タブから消す（2026-12-17 Fine がカードで「オプションタブへ移す」を選んだ）
  - 語は「対象」に揃える（2026-12-17 Fine「単語を揃えよう」）

## 関連するファイル・シンボル

- `snotra-settings/src/tabs/index.rs`: `IndexTabState`（`picker`・`modal`・`built_at`・`exclude_modal`）、`ui`、`exclusions_section`、`exclude_presets_section`、`exclude_preset_summary`、`show_modal`、`show_exclude_modal`、`ListAction`
- `snotra-settings/src/tabs/search.rs`: `ui` の「Visibility」「PATH executables」の 2 節（`HeadingVisibility`・`CbShowHiddenSystem`・`HeadingPathEnv`・`CbIncludePathEnv`）
- `snotra-settings/src/app.rs`:
  - `SECTION_TABLE`（Config セクション → TabId。ダーティ点の正本）。`(TabId::Search, |d, s| d.search != s.search)` と `(TabId::Index, |d, s| d.paths != s.paths)`
  - `SettingsApp::new`（初回起動は `TabId::Index`）、Reset to default で `index_state = IndexTabState::new()`（261 行付近）
  - テスト: `field_mutations`（search の変異は `show_hidden_system` を反転する）、`section_table_covers_all_config_fields`、`index_harness`、`kittest_exclude_preset_adds_rules_once`、`kittest_long_list_item_does_not_overlap_its_button`、`kittest_exclude_modal_rejects_an_invalid_value`（「追加…」が 2 つあり `.last()` で除外側を取る前提）
- `snotra-settings/src/style.rs`: `list_item`、`hint`、`section_heading`、`tab_scroll_area`、トークン
- `snotra-settings/src/i18n.rs`: `HeadingScanTargets`・`LabelNoScanPaths`・`IndexScanExtensionsWithFolders`・`HeadingExcludePresets`・`ExcludePresetDescription`・`BtnAddPreset`・`LabelAlreadyAdded`・`ModalAddScanPath`/`ModalEditScanPath`・`HeadingVisibility`・`CbShowHiddenSystem`・`HeadingPathEnv`・`CbIncludePathEnv`
- `snotra-settings/SETTINGS-DESIGN.md`: レイアウト規約・共有ヘルパー表・新タブ追加チェックリスト
- `SPEC.md` §7.2（`[検索]` タブに「隠し/システム項目表示」「PATH の実行ファイル…」、`[インデックス]` タブに「インデックス条件一覧」「除外の一覧」「よく使う除外」）、§3.3（初回起動はインデックスタブを自動表示）

## 再利用できる既存のパターン

- 行: `style::list_item(ui, body, actions)`、行ごとの `push_id`
- モーダル: `ModalState` / `modal_header` / `modal_buttons` / `danger_button`（変えない）
- 候補を足す処理: `missing_preset_rules` → `config.paths.exclude.extend`（場所だけメニューへ移す）
- 状態をタブ状態に持つ形: `IndexTabState` に UI だけの状態を足す（`draft`/`saved` に参加しない）
- egui 0.37: `ui.selectable_value`、`egui::TextEdit::singleline(..).hint_text(..)`、`egui::Popup::menu(&response)` / `ui.menu_button`、`ui.horizontal_wrapped`、`egui::Frame`

## 技術的な制約

- 色・ScrollArea の構築子は `clippy.toml` が直書きを禁じる。チップの色はトークンを足して使う（`SETTINGS-DESIGN.md` に書く）
- `snotra-core::query::lower_composed` は `pub(crate)` で設定アプリから使えない。絞り込みは `str::to_lowercase` の部分一致で足りる（照合の正確さではなく探す補助なので、NFC の差は扱わない）
- ダーティ点はセクション単位。`search` の 2 フィールドをインデックスタブへ移すと、`SECTION_TABLE` をフィールド単位に分けないと、インデックスタブに点が付かず検索タブに付く
- サブタブ・絞り込み文字列は UI だけの状態。保存しない（`config.toml` も `index.bin` の `config_hash` も変えない）
- クラウドでは snotra-settings のテストを走らせられない（Windows 向け）。PR CI（windows-latest）で走る
- 既定のウィンドウ 760×560、最小 520×360（`app.rs` の `with_inner_size` / `with_min_inner_size`）

## 未解決の疑問

- サブタブ見出しの件数は、絞り込み前の全件か（全件にする）
- 絞り込み中に追加した行が絞り込みに当たらないと見えなくなる。追加したら絞り込みを空にするか
- Reset to default でサブタブが先頭へ戻る（`IndexTabState::new()`）。許容するか
- 英語の語（Targets / Exclusions / Options）

## 敵対的調査（adversarial-1678.txt）の採否

- B1 採る: `search.instant_command_prefix` はインスタントタブが描くが、ダーティ点は検索タブに付く（既存の不整合）。この issue では扱わないと計画の受け入れ条件 9 に明記した
- B2 採る: 絞り込み欄も TextInput になるので、除外モーダルの kittest はモーダルの欄を `.last()` で取る
- B3 採る（文言を直す）: 元の添字の `push_id` で行ごとの親 id は分かれるが、行内のボタンの id は先行行の数で変わりうる。赤枠・id 衝突は起きない見込み。行に状態を持たないので害は無い
- B4 採る: 初回起動でインデックスタブが開くのは `--tab` 指定なしのとき。受け入れ条件 11 を直した
- B5 採る: 候補メニューは押しても閉じない形に決め、kittest はメニューを開く手順を足す
- B6 採る: `snotra-settings/CLAUDE.md`（ダーティ点の「1 箇所で足りる」・タブ状態の表）と `SETTINGS-DESIGN.md` の「よく使う除外」の例を変更ファイルに足した
- B7 採る: 対象行の `push_id` は新設
- W1 採る: `search_differs_outside_index` は複製の 2 フィールドを揃えて比べる方式にする
- W2 実装で確かめる: `list_item` の本文でのチップの折り返し（既存の重なりテストを対象行にも当てる）
- W3・W7 採る: 絞り込み欄に明示 id、サブタブごとに `push_id` で包む
- W4 実装で確かめる: 最小幅 520 での見出し行（折り返せる並びにして目視）
- W5 採る: 候補メニューで足したときも絞り込みを空にする
- W6 採る: kittest はロールと順序で欄を探す
- W8 採る: `IndexSubTab` と `sub_tab` を `pub(crate)` にする
- W9 許容: Reset to default で「対象」へ戻る
