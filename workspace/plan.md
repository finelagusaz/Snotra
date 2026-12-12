# 計画: 走査から除外するフォルダを設定できるようにする（issue #1632）

## 目的

フォルダごと索引する根で、ランチャーから開かない中身（`.git` の下・`%TEMP%` の下・アプリのキャッシュ）を走査で降りずに済ませる。除外の候補を設定画面に用意し、利用者は押して足すか、自分で書き足す。

## 受け入れ条件

1. `config.toml` の `[paths]` に `exclude = ["name:.git", 'path:%TEMP%']` の形で除外を書ける。空（既定）のときはキーを書き出さない
2. `name:<glob>` は、走査中に出会うフォルダの名前に当たる（どの深さでも）。`*`（0 文字以上）と `?`（1 文字）だけを特別扱いし、大文字と小文字・Unicode の正準等価（NFC/NFD）を区別しない
3. `path:<絶対パス>` は、そのフォルダ（とその下）に当たる。値の `%VAR%` は走査のたびに展開し、`~` を含む 8.3 短縮名は長い形へ直してから照合する。照合はフォルダ単位で行う（`C:\Temp` は `C:\Temp2` に当たらない。末尾の `\` の有無は区別しない）。大文字と小文字・正準等価を区別しない
4. 当たったフォルダには降りない。フォルダ自身の項目は、根が `include_folders` なら今までどおり登録する
5. 除外は登録された根そのものには当たらない。`path:` が根と同じか根の祖先を指すなら、その根の走査には当てない（例: `path:%APPDATA%` を足しても、`AppData\...\Start Menu` の根は今までどおり走査される。`path:C:\` はどの根にも当たらない）。`name:` も根そのものの名前には当てない
6. 隠し/システム項目の表示（`show_hidden_system`）とは独立に効く
7. 除外を変えて保存すると、本体が走査をやり直す（スキャンパスを変えたときと同じ）。除外が空の既存の利用者は、この版へ上げても `index.bin` が無効にならない（`config_hash` が変わらない）
8. 手書きの読めない除外（未知の種別・空の値・`name:` の値に `\` か `/` を含む・`%` を含まない `path:` の値が `X:\` か `\\` で始まらない・`\\?\` で始まる）は、その要素だけを走査に使わずに読み込みを続け、要素ごとに stderr に出す。設定全体は壊れた扱いにしない。保存するときは書かれたまま書き戻す（未確定欄の裁定 2 件で決めた）
9. 設定画面の [インデックス] タブに「除外」の節を置く。一覧・追加・編集・削除ができ、モーダルで種別（名前 / パス）と値を入れる。不正な値は保存できず、モーダルに理由を出して閉じない
10. 同じ節の上に「よく使う除外」の候補を出す。押すと、候補のうち未登録の除外だけを足す（照合キーが同じものは足さない）。候補の除外がすべて登録済みなら「追加済み」としてボタンを無効にする。モーダルからの追加も、照合キーが同じ除外が既にあれば足さない。候補は次の 6 つ
    - バージョン管理のフォルダ: `name:.git`・`name:.svn`・`name:.hg`
    - Node.js のパッケージ: `name:node_modules`
    - Python のキャッシュ: `name:__pycache__`
    - Chromium / Electron のキャッシュ: `name:Cache`・`name:Code Cache`・`name:GPUCache`・`name:CacheStorage`・`name:IndexedDB`・`name:Service Worker`
    - 一時フォルダ: `path:%TEMP%`
    - Windows Update の作業フォルダ: `path:%WINDIR%\WinSxS\Temp`
11. フォルダ展開は除外の影響を受けない（除外したフォルダの中も展開すれば見える）。`folder.rs` の列挙は除外を受け取らないので、型で成り立つ

## 変更するファイル

- `SPEC.md` — §3.1（除外の意味）・§7.2（[インデックス] タブ）・§7.5（走査対象に除外を含める）・§13.1（`paths.exclude` の読めない要素の扱い）
- `snotra-core/src/exclude.rs`（新規）— `ExcludeRule`（`Name(String)` / `Path(String)`）・`ExcludeRule::parse` / `Display` / `Serialize`・`ExcludeRuleError`・寛容に読む `deserialize_exclude_rules`・`name_glob_matches`・`ExcludeRule::match_key`・`ExcludePreset` / `ExcludePresetId` / `exclude_presets` / `missing_preset_rules`
- `snotra-core/src/env_expand.rs`（新規）— `expand_env`（`src-tauri/src/commands/launch.rs` から移す）と `long_path`（`GetLongPathNameW`。失敗したら入力のまま返す）
- `snotra-core/src/query.rs` — `lower_composed` を `opener.rs` から移す（`pub(crate)`）
- `snotra-core/src/opener.rs` — `lower_composed` を `query.rs` から使う
- `snotra-core/src/lib.rs` — 2 モジュールの宣言
- `snotra-core/src/config.rs` — `ExcludeRule` 等の re-export
- `snotra-core/src/config/paths.rs` — `PathsConfig::exclude: Vec<ExcludeRule>`（`#[serde(default, deserialize_with = "deserialize_exclude_rules", skip_serializing_if = "Vec::is_empty")]`）
- `snotra-core/src/indexer/scan.rs` — `ScanTarget`・根ごとの `RootExclusions`（名前の照合と、根からの相対の成分で組む木 `ExcludeNode`）・`scan_all` / `scan_all_with_threads` / `scan_directory` の判定
- `snotra-core/src/indexer/cache.rs` — `compute_config_hash` / `scan_identity_hash` / `load_cached_entries` / `load_cached_material` と、`(scan, show_hidden_system)` の組を受け渡すすべての関数を `ScanTarget` へ
- `snotra-core/src/indexer.rs` — re-export（`ScanTarget`）
- `snotra-core/src/engine.rs` — `IndexInputs::exclude` と `IndexInputs::scan_target()`
- `src-tauri/src/indexing.rs`（`drain_index` の `load_cached_material`・`scan_identity_hash`・`rebuild_and_save` の呼び）・`src-tauri/src/main.rs`・`src-tauri/src/icon.rs`（計測プローブ）— 呼び出しを `ScanTarget` へ
- `src-tauri/src/commands/launch.rs` — `expand_env` を core のものへ置き換える（呼び手 `launch_exec_core`）
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs` — `crate::commands::launch::expand_env` を関数値として渡している箇所を core のものへ
- `snotra-core/src/indexer/cache/tests.rs`・`snotra-core/src/indexer/cache/tests/rederive_cost.rs` — `compute_config_hash` と走査対象の組の呼びを `ScanTarget` へ（`rederive_cost.rs` は実設定から組むので `ScanTarget::from_config`）
- 上記のテスト（`indexer/scan/tests.rs`・`search/tests/common.rs`・`config/io/tests.rs`・`engine.rs` の `mod tests`・`opener.rs` の `mod tests`）と、`snotra-core/tests/` の `match_cost.rs`・`memory_footprint.rs`・`path_query_cost.rs`・`search_allocations.rs`
- `snotra-settings/src/tabs/index.rs` — 「よく使う除外」と「除外」の節・モーダル
- `snotra-settings/src/i18n.rs` — 見出し・ラベル・候補の名前・モーダルのエラー文
- `snotra-settings/src/app.rs` — kittest 2 本（`#[cfg(test)] mod tests`）
- `snotra-core/CLAUDE.md` — モジュール構成へ `exclude.rs`・`env_expand.rs` を足す
- `snotra-settings/CLAUDE.md` — タブ別ステートの表（`IndexTabState` のモーダルが 2 つになる）

`ScanTarget` へ置き換えるのは走査対象の組だけである。`indexer/path_env.rs` と `folder.rs` の `show_hidden_system: bool` は対象にしない。

## 設計

### 型と文字列の形（`exclude.rs`）

- `pub enum ExcludeRule { Name(String), Path(String) }`。TOML では `"name:<値>"` / `"path:<値>"` の文字列 1 つで持つ（`Serialize` は `Display`）。種別の前置は小文字だけを受ける
- `parse` は値の前後の空白を除き、空なら `Empty`、`name:` の値が `\` か `/` を含めば `NameHasSeparator`、`path:` の値が `\\?\` で始まれば `PathVerbatim`、`%` を含まない `path:` の値が `X:\` か `\\` で始まらなければ `PathNotAbsolute`、前置が無いか未知なら `UnknownKind` を返す
- `deserialize_exclude_rules` は文字列の配列として読み、`parse` に通らない要素を捨てて件数を stderr に出す。文字列でない要素（数など）は TOML の型の誤りとして今までどおり読み込みの失敗になる。新しい種別を足した版の設定を古い版が読んでも、その要素だけが捨てられる
- `ExcludeRuleError` は文言を持たない（`snotra-core/CLAUDE.md`「開発ルール」）。モーダルの文言は `i18n.rs` が組み立て、stderr には種別の名前だけを出す
- 値は書かれたまま持つ（小文字化や展開をしない）。`config_hash` も書かれたままの文字列で取る。`%TEMP%` の指す先や短縮名の解決結果が変わっても `config_hash` は変わらず、次の走査まで反映されない（`compute_config_hash` の doc に書く）
- `match_key()`: 照合と重複の判定に使うキー。`Name` は `query::lower_composed`（小文字化してから NFC）、`Path` は展開しないまま `normalize_scan_path_key` の後に `lower_composed`。走査中の名前のキーも同じ `lower_composed` を通す（`normalize_entry_key` は小文字化の規則が違うので流用しない）
- `name_glob_matches(pattern_key, name_key) -> bool`: `*` と `?` だけの照合（文字〈`char`〉単位。最後の `*` の位置だけを覚えるバックトラックで、最悪でも O(n·m)）。`name:*` はすべてのフォルダに当たる（受け付ける）
- `missing_preset_rules(preset, current) -> Vec<ExcludeRule>`: 候補のうち、照合キーが `current` に無いものを返す。空なら「追加済み」

### 走査（`scan.rs`）

- `ScanTarget<'a> { scan: &'a [ScanPath], exclude: &'a [ExcludeRule], show_hidden_system: bool }` と、`ScanTarget::from_config(&Config)`。製品の呼び手とテスト（実 `index.bin` を読むものを含む）は、設定から組むときは必ず `from_config` を通す
- 根ごとに `RootExclusions` を作る（`scan_all_with_threads` の根のループで 1 回）:
  - 名前: `Name` の照合キーを、`*` / `?` を含まないもの（そのまま比べる）と含むもの（`name_glob_matches`）に分けて持つ
  - パス: 根の照合キーを `path:` と同じ関数列（`long_path`〈`~` を含むときだけ〉→ `normalize_scan_path_key` → `lower_composed`）で作る。各 `Path` を `expand_env` → `long_path`（`~` を含むときだけ）→ 絶対パスでなければ捨てる → 照合キーにし、根より深い（`is_ancestor_or_same(root, p) && root != p`）ものだけを、根からの相対の成分に割って木 `ExcludeNode`（成分の照合キー → 子の節・終端の印）に積む
  - 走査に渡す根の文字列は変えない（キーを揃えるのは照合のためだけ）
- `scan_directory` は `Option<&ExcludeNode>` を再帰で持ち回す。子フォルダを見つけたとき:
  - 名前の判定: 除外の名前があれば当てる。ASCII の名前は確保せずに大文字小文字を無視して比べ、非 ASCII の名前だけ `lower_composed` を通す
  - 木の判定: 節が `Some` のときだけ、子の名前の照合キーで子の節を引く。終端なら当たり、そうでなければ子の節を子の再帰へ渡す。節が `None` のディレクトリでは確保も照合もしない
  - 当たれば降下側を持たない（`par_iter` のタスクにも載せない）。項目（`folder`）は今までどおり
- 除外が空の根では何もしない（文字列の確保もしない）
- 当たったフォルダは `read_dir` しないので、`dirs`（走査したフォルダの数）にも数えない

### 同一性と再構築

- `compute_config_hash` は `ScanTarget` を分解して読み（`ScanPath` と同じ形）、`show_hidden_system` の後に `if !exclude.is_empty()` のときだけ各要素の文字列を足す（無条件に `Vec` を足すと長さが入り、空でも値が変わる）
- `IndexInputs` に `exclude: Vec<ExcludeRule>` を足す。差分は `PartialEq` で出るので、設定を変えると再構築が起動する
- 走査か読み直しかは、`drain_index` が `load_cached_material(scan_target)` の `config_hash` の照合で決める（`must_scan` は設定変更では偽）。除外が `config_hash` に入るので、除外を変えると照合が外れて走査する。`must_scan`（`begin_index_drain`）は変えない
- 除外を変えると、進捗の分母（`scan_identity_hash` で引く前回の記録）は出なくなる。無害で、`scan_identity_hash` の doc に書く
- `indexing.rs` にはソーステキストで綴りを数える検査がある（`drain_index_appends_start_before_the_scan`・`drain_index_invalidates_the_icon_cache_before_the_scan`・`drain_index_loads_the_cache_only_through_the_scan_check`）。`drain_index` を書き換えたら、これらが通ることを確かめ、通らなければ検査の意図を保つ形で直す

### 設定画面（`tabs/index.rs`）

- スキャン対象の節の後に「よく使う除外」（`ui.horizontal` の行・オープナーのプリセットと同じ形）と「除外」（`list_item` の一覧 + 追加ボタン）を置く。並び替えは持たない（順序は意味を持たない）
- モーダルは `ModalState<ExcludeFields>`（種別のラジオ + 値の入力）。Save で `ExcludeRule::parse` を通し、失敗ならモーダルに理由を出して閉じない。照合キーが同じ除外が既にあれば、足さずに閉じる
- 候補の表示名と説明は `i18n.rs` が `ExcludePresetId` から引く。行には名前と、足す除外の文字列を副次テキストで出す
- 説明文（副次テキスト）で、除外は登録した根そのものと、根より上を指す `path:` には効かないことを一文で伝える

## 実装の順序

1. `lower_composed` を `query.rs` へ移す（挙動は変えない）
2. `env_expand.rs` を作り、`launch.rs` の `expand_env` を置き換える（挙動は変えない）
3. `ScanTarget` を導入し、走査対象の組の受け渡しをすべて置き換える（除外はまだ空で、挙動は変えない）
4. `exclude.rs`（型・parse・serde・glob・照合キー・候補）とテスト
5. `PathsConfig::exclude` と設定の往復テスト
6. `scan.rs` の除外の判定とテスト
7. `compute_config_hash` と `IndexInputs` に除外を足す
8. 設定画面
9. `SPEC.md` と `CLAUDE.md`

## 不変条件と異常系

- 除外が空のとき、走査の結果・`config_hash`・`scan_identity_hash` は変更前と同じ（検知: 下の `cache.rs` の参照比較と、空の除外で `scan_all` の結果が変わらないテスト）
- 登録した根は、どの除外でも消えない（検知: 根の祖先・根そのもの・ドライブ根を指す `path:` と、根と同じ名前の `name:` を当てても、根の中身が出るテスト）
- 根が短縮名や大文字小文字の違う綴りで登録されていても、その根より深い `path:` は当たる（検知: 大文字小文字の違う綴りの根で確かめるテスト。短縮名は取れる機でだけ確かめる）
- 入れ子の根: 外側の根で除外したフォルダが内側の根として登録されていれば、内側の根から中身が入る（検知: テスト）
- 読めない除外の要素は捨てられ、残りの設定と残りの除外は生きる（検知: `config/io` のテスト）
- 未定義の環境変数を含む `path:` は、どのフォルダにも当たらない（検知: テスト）
- `name:` の照合は区切りの境界をまたがない（値に区切りを許さないので構造的に成り立つ）

## テスト方針と検証コマンド

- `exclude.rs`: parse の各誤り（`\\?\` を含む）・往復（`Display` → `parse`）・glob（`*` の先頭/中間/末尾・`?`・`*` だけ・大文字小文字・NFD の名前・小文字化で長さが変わる字〈`İ`〉に `?` を当てる 1 件）・照合キー・`missing_preset_rules`（全部未登録・一部登録済み・全部登録済み）
- `scan.rs`: 一時ディレクトリに木を作り、`name:` / `path:` / `C:\Temp` と `C:\Temp2` の境界 / 末尾 `\` / 大文字小文字の違う `path:` と根 / 入れ子の根 / 根そのもの / 祖先とドライブ根の `path:` / `include_folders` の有無 / 隠し属性との組み合わせ / `dirs` の数を確かめる。`scan_directory` を直接呼ぶ既存のテストは `None` の節で呼ぶ形へ直す
- `cache.rs`: 空の除外で `compute_config_hash` が変わらない（`DefaultHasher` の値はツールチェインで変わりうるので、値のリテラルではなく、変更前の式〈`path`・`extensions`・`include_folders`・`show_hidden_system` の順に足す〉をテストの中に置いた参照と比べる）・空でなければ変わる・除外だけが違う 2 つの `ScanTarget` から作った `config_hash` で、片方で保存した索引をもう片方の `load_cached_material_in` が読まない（設定変更が読み直しで済まされず走査になることの検知器）
- `env_expand.rs`: 未定義の変数が残ること・`long_path` が存在しないパスを入力のまま返すこと（短縮名の展開は環境に依るので `#[cfg(windows)]` で、短縮名が取れない機ではスキップ）
- `engine.rs`: `IndexInputs` の差分に `exclude` が出る
- `config/io`: 空のとき TOML にキーが出ない（既存の golden `GOLDEN_CONFIG_TOML` と凍結 `FROZEN_CONFIG_TOMLS` のテストが手を入れずに通る）・往復・`[paths]` を書いて `exclude` だけ書かない TOML で、同じ節の `scan` が反映され `exclude` が空になる（#646 の形）・読めない要素を含む `exclude` で、読める要素と他の節が残り、`LoadOutcome` が壊れた扱いにならない
- 設定画面（kittest・`app.rs`）: 候補のボタンを押すと `draft.paths.exclude` に足され、2 度目は無効になる。モーダルに不正な値を入れて Save を押しても閉じず、`draft` が変わらない
- 検証は `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリから当てはまるものをすべて実行する（コマンドはここに写さない）
- 実機: 開発機で「除外なし / `name:` の候補だけ / `path:` の候補も」の 3 通りで `/s` の再構築を測り、件数と所要を記録する（除外なしは変更前と比べ、悪化していないことを確かめる。基準値は置かない）

## 永続化の判定（`/persistence-check`）

- `config.toml`: キーの追加だけで、既存のキーの意味は変えない。`#[serde(default)]` で旧い設定（キー無し）は空として読める（凍結 `FROZEN_CONFIG_TOMLS` が旧形式の読み込みを守る）。旧い版の Snotra は未知のキーを無視して読む（`deny_unknown_fields` は無い）。旧い版の設定アプリで保存すると `exclude` は消える——版を戻したときの帰結として受け入れる
- 読めない除外の要素は走査に使わずに読み込みを続ける。新しい種別を足した将来の版の設定を、この版が読んでも設定全体は壊れない。保存するときは書かれたまま書き戻す（`ExcludeList`。実装の後の裁定で、計画の「保存すると消える」を改めた）
- `index.bin`: 形式は変えないので版は上げない。`config_hash` の入力は除外が空なら変わらない。除外が空でない設定へ変えると、照合が外れて走査する（意図した挙動）

## SPEC.md・関連文書の更新

- `SPEC.md` §3.1・§7.2・§7.5・§13.1（上の「変更するファイル」）
- `snotra-core/CLAUDE.md` のモジュール構成・`snotra-settings/CLAUDE.md` のタブ別ステート
- `docs/architecture.md` は変えない（未確定欄で確かめた）

## 用語

- 「除外」（原語 exclusion）: 標準の語で、判定 (A)。括弧書きは要らない。他のファイルに同じ意味で既にある語ではないので、`docs/glossary.md` には足さない
- 「よく使う除外」（preset）: オープナーの「よく使うツール」に揃えた UI の語。標準の語で、判定 (A)

## 作業項目

### フェーズ 1: 土台（挙動を変えない）

- [x] `lower_composed` を `query.rs` へ移し、`opener.rs` から使う
- [x] `env_expand.rs` を作り、`launch.rs` の `expand_env` を core のものへ置き換える
- [x] `ScanTarget` と `ScanTarget::from_config` を導入し、走査対象の組の受け渡しをすべて置き換える。呼び手は LSP とコンパイラで数える

### フェーズ 2: 型と設定

- [x] `exclude.rs`（`ExcludeRule`・parse・寛容な読み込み・glob・照合キー・候補）とテスト
- [x] `PathsConfig::exclude` と `config/io` のテスト

### フェーズ 3: 走査と再構築

- [x] `scan.rs` の `RootExclusions`・`ExcludeNode` と判定、テスト
- [x] `compute_config_hash`・`IndexInputs` に除外を足し、テストと doc（`compute_config_hash`・`scan_identity_hash`）
- [x] `indexing.rs` のソーステキスト検査が通ることを確かめる

### フェーズ 4: 設定画面

- [x] [インデックス] タブの「よく使う除外」と「除外」の節・モーダル・i18n
- [x] kittest 2 本

### フェーズ 5: 文書と検証

- [x] `SPEC.md` を更新する
- [x] `snotra-core/CLAUDE.md`・`snotra-settings/CLAUDE.md` を更新する
- [x] 検証チェックリストを実行する
- [x] 実機で 3 通りの再構築を測り、件数と所要を記録する

### 実施記録

- ラウンド 1（5292fd0c）: verify:tree green（A・C・E・F。D は目視で人へ申し送り）。委譲の指摘 High 1（⚠️ 用語「照合キー」）・Medium 2・Low 12。変異 21（殺した 15・同値 2・穴 4）。実地の確かめ: 計画の TOML の形が 2 件として読めること・書き出しの往復を一時テストで確認。直したもの: テストの穴 4 本（製品の結線 2 つ・兄弟の接頭辞・`path:` の NFD・モーダルの重複）を足し、4 つの変異が赤になることを測った。非 ASCII の名前の照合キーをフォルダごとに 1 回だけ作る（`PreparedName`）。SPEC §3.1 の `path:` に大文字小文字・正準等価を明記。説明文に「その上のフォルダには効かない」を足した。用語集に「照合キー」。doc 2 件（stderr の出し方・`env_expand` の `//!`）。残したもの: 同値変異 2（`if !exclude.is_empty()` と根と同じキーの除外）は意図を示すために残す。L-9（届かない UNC の `path:` が根の数だけ待つ）は `~` を含むときだけ `long_path` を呼ぶ形で露出が狭く、再現していないので残す。L-10（`[[paths.scan]]` の後に書いた `exclude` は TOML の意味で無視される）はコードの欠陥ではない。計画の文面と実装の食い違い（モーダルの重複は閉じずに理由を示す・候補の節は一覧の後・stderr は要素ごと）は、SPEC と実装が一致しているので計画の文面が古いだけ
- ラウンド 2（7bef8102）: verify:tree green（A・C・E・F）。前回の所見はすべて解消。変異 9（殺した 9）。新しい所見 Low 3: 計測の件数の書き誤り（11 件が正しい）と変更前との比較の欠けは直した。規則ごとに `pattern_key` を `char` に割り直す確保（非 ASCII の名前だけ）は挙動を変えず、額も測っていないので残す
- 軸の違うレビュー（`/code-review high feat/index-exclusion`、f958dede）: 条件 (1)（委譲の所見 L-9・L-10・同値変異を主が退けた）で通した。所見 5（important 1・nit 4）。直したもの 2: 読めない除外が保存で消える（裁定を問い、「ファイルには残す」で `ExcludeList` へ）・`.`／`..` を含む `path:` が黙って効かない（読めない除外として拒む）。残したもの 3: config_hash が展開前の `path:` で取られる（再走査は明示の操作だけという前提で、走査の結果がファイルシステムの状態に依るのと同じ類）・候補の登録済み判定が展開を見ない（重複した行が 1 つ増えるだけで、`match_key` を展開しない設計どおり）・非 ASCII の名前で規則ごとの確保（挙動を変えない）
- ラウンド 3（5ce44c88）: verify:tree green（A・C・E・F）。委譲の指摘 Medium 1・Low 4・⚠️ 3。変異 R1〜R3 は赤（主の測定を追認）、R2b（`skip_serializing_if` を `Vec::is_empty` に戻す）と R4（手書きの Clone で読めない要素を落とす）が生き残り。実地の確かめ: 一時ディレクトリで 5 つの形の config.toml を load → save → load し、読めない要素が残ることを確認。直したもの: R2b を殺すテスト（読めない要素だけの `Config` の書き出し往復。変異で赤を測った）と、`paths.rs` の doc。残したもの: R4（Clone は derive で実害が無い）・保存で並びが変わる（SPEC の「書かれたまま」は文字列を指す）・展開した後に現れる `.`／`..`（未定義の変数と同じく、どのフォルダにも当たらない）・呼び名の揺れ・「既定値に戻す」で読めない要素も消える（明示の初期化として意図どおり）
- ラウンド 4（148d81ad）: verify:tree green（A・E・F）。委譲は M-r3-1 の解消を追認（R2b が assert で赤）。Low 1（新しいテストが既存の doc とその対象の間に入った）を d58950c4 で直した
- 軸の違うレビューの 2 回目（`/code-review high`、d58950c4。前の回で直した所見があるため）: 所見 nit 2。直したもの 1: `name:.`／`name:..` が検証を通り黙って効かない（`NameIsDot` で拒む。変異で赤を測った）。残したもの 1: 読めない除外が設定画面に出ず、stderr でしか知らされない（SPEC の「表示しない」の範囲を越える UI の追加なので、PR 本文で人へ申し送る）
- ラウンド 5（c2a6cbf5）: verify:tree green（A・E・F）。委譲の指摘 0。変異 2（`NameIsDot` の判定を外す・`.` だけ落とす）とも赤。L-r4-1 の解消を追認。軸の違うレビューの 3 回目（c2a6cbf5）は所見 0
- 実機計測（2026-12-12・release・実 config・2 回目の値）: 除外なし 1,215,657 件 / 1,332,779 フォルダ / 13,416 ms、`name:` の候補すべて（11 件） 1,145,370 件 / 1,241,264 フォルダ / 11,814 ms、候補すべて（`path:%TEMP%` を含む）312,649 件 / 415,611 フォルダ / 3,930 ms。変更前の基準（origin/main 6b4b38c9 を使い捨ての worktree で同じ手順・3 回）: 1,217,090 件 / 1,334,221 フォルダ / 12,973・13,418・13,140 ms。除外なしの所要は変更前と差が無い（件数の差は計測の間に一時フォルダの中身が変わったため）。計測の足場（一時の `#[ignore]` テストと worktree）は測ったあとに消した

## 未確定（実装前に潰す）

- [x] 設定の変更で「走査するか、保存済みの索引を読み直すか」を決める判定の所在を確かめる — 敵対的調査の所見を `indexing.rs` の `drain_index` で確かめた。設定変更では `must_scan` が偽で、`load_cached_material` の `config_hash` 照合が決める。除外を `compute_config_hash` に入れ、`load_cached_material` へ `ScanTarget` で渡せば足りる（「同一性と再構築」へ反映）
- [x] `docs/architecture.md` に走査の構造の記述があるか — grep で確かめた。走査に触れるのは「config↔派生状態のコヒーレンシ」の段落で、`IndexInputs` の差分と ledger を一般的に書いているだけである。欄を足しても偽にならないので、変更ファイルに含めない
- [x] （裁定）照合の形・除外の範囲・候補の出し方 — 会話で「種別付きの照合（`name:` / `path:`）、全体で 1 つの除外（別の根の内側には及ばない）、候補は押して足す形（暗黙の既定値なし）、フォルダ自身は残す」の骨格を示し、「計画書に進めて」の回答を得た（2026-12-12）
- [x] （裁定）除外の効果の事前表示（何件外れるか）と、索引の件数上位から候補を出す案を、この計画に含めるか — 問い「除外の効果の事前表示（候補や条件ごとに何件外れるか）と、索引の件数上位のフォルダを候補に出す案を、今回の #1632 の計画に含めますか？」に、回答「別の issue にする」（2026-12-12）。本計画には含めない
- [x] （裁定）手書きの読めない除外の扱い — 問い「config.toml に手で書いた除外が読めない（未知の種別・空の値など）とき、どう扱いますか？」に、回答「その要素だけ捨てる」（2026-12-12）。受け入れ条件 8 と「型と文字列の形」のとおり
- [x] （裁定）読めない除外を保存で消すか — `/code-review high` の所見（保存すると `config.toml` から消え、`.bak` も残らない）を受けて、問い「…次に config.toml を保存したとき…その要素はファイルからも消えます。`.bak` も残りません。どうしますか？」に、回答「ファイルには残す」（2026-12-12）。`PathsConfig.exclude` を `ExcludeList`（読めた除外と、読めなかった要素の生の文字列）にし、書き出しで書き戻す

## 承認

- [x] 承認済み — 2026-12-12 / 問い: "上の 2 点の答えを反映した workspace/plan.md で、実装（/implement）に進んでよろしいですか？" / 回答: "承認して実装へ"

## セルフレビュー

- リスク: 高（設定キーの追加・モジュール間のインターフェース〈`ScanTarget`〉の変更）
- plan-review: 独立レビュー 1 体（計画準拠・Step 2。会話で決めた裁定が前提にあるため）
- エージェント数: 2（敵対的調査 1・計画レビュー 1）
- 要対処: 4 件をすべて反映した。`path:` の判定を根からの相対の木で持ち回す形へ（性能）・根のキーを `path:` と同じ関数列で作る・読めない除外を要素単位で捨てる案を前提にし裁定へ回す・`lower_composed` を `query.rs` へ移して依存の輪を避ける。軽微のうち、`ScanTarget::from_config`・ハッシュの分解と空の条件・ソーステキスト検査の確認・テストの対応漏れ（境界・候補の一部登録・モーダル）・`\\?\` の拒否・`long_path` を `~` のときだけ呼ぶ、を反映した
- 未検証: `GetLongPathNameW` が到達できない UNC で止まりうる点（`~` を含むときだけ呼ぶ形で露出を狭めた。再現はしていない）・実機の所要（フェーズ 5 で測る）
- check スキル: /persistence-check（`/race-check` は計画段階では起動しない。`/dry-check` は関数の新設時に実装側で当てる）
- 散文の全件列挙: 語 8 / 総件数 239 行 / ★未掲載 22（計画へ足した 3: `search_flow.rs`・`cache/tests.rs`・`rederive_cost.rs`） / ☆行未掲載 0（計画へ足した 0）。足さなかった 19 の判定: `tests/` の 4 本と `search/tests/common.rs` は計画が短い綴りで既に名指している。`PERFORMANCE.md` は計測の記録で、「照合キーは走査対象だけから作る」は除外を走査対象に含めても真のまま。`docs/design/` は凍結の記録。`instant.rs` の 2 行は「`launch_exec_core` が `expand_env` を通す」で移設後も真。`config_watcher.rs`・`scan_log.rs` は `IndexInputs` と走査対象を一般的に書くだけ。`schema.rs`・`config/tests.rs`・`tabs/search.rs`・`folder.rs`・`path_env.rs`・`search/tests/path.rs` は `show_hidden_system` の設定そのものか、走査対象の組の外。`v11.rs` は `load_cached_material_in(dir, u64)` で形が変わらない。`race-boundaries.test.mjs` は文字列の fixture
