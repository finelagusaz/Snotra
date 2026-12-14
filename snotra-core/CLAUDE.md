# snotra-core

UI 非依存の純ロジック lib crate（Win32 を使うモジュールもある）。新規ロジックは可能な限りここへ置き、ユニットテストで守る。

各項目は編集の瞬間に守る指示である。理由・経緯・測定値は書かず、正本（`//!` / `///` / `docs/adr/` / `PERFORMANCE.md`）を指す。

## モジュール構成

責務は各ファイルの `//!` が正本。ここはファイルの索引と、1 ファイルの `//!` に収まらない不変条件だけを置く。ユニットテストは対象モジュールの子（`tests.rs` / `tests/`、またはインラインの `mod tests`）に置き、親の private を直接読む（テストのために可視性を広げない）。

- `lib.rs`（宣言のみ）・`engine.rs`・`error.rs`・`binfmt.rs`・`window_data.rs`・`instant.rs`・`ui_types.rs`・`folder.rs`・`history.rs`・`query.rs`・`str_arena.rs`・`index_tree.rs`・`win_registry.rs`
- `env_expand.rs` — `%VAR%` の展開と 8.3 短縮名の解決。起動（`src-tauri`）と走査の除外が同じものを通す
- `exclude.rs`（テスト `exclude/tests.rs`）— 除外の照合キーは、設定の側と走査（`indexer/scan.rs`）の側が同じ関数（`match_key` / `path_key` / `PreparedName`）を通す
- `columns.rs`（テスト `columns/tests.rs`）
- `font_file.rs`（テスト `font_file/tests.rs`）— フォントファイルを開いてバイト列にするときは、検索ウィンドウでも設定画面でもここを通す（下流でファイルを読んで写さない。設定画面の側には見張る検知器が無い）
- `autostart.rs`（テスト `autostart/tests.rs` は純粋部のみ——OS I/O は開発機の実登録を書き換える）
- `hotkey.rs` — 永続ホットキー文字列の parser はここだけに置き、設定検証・UI・Win32 platform は `ParsedHotkey` を消費する（下流へ複製しない）
- `opener.rs` — **依存方向は `config.rs` → `opener.rs` に保つ**（型は `opener.rs` に置き `config.rs` が re-export）。逆向きは `config/paths.rs` の `normalize_scan_path_key` / `normalize_extensions`（`pub(crate)`）を使う 1 本だけ
- `config.rs` と子 `config/schema.rs`・`config/paths.rs`・`config/location.rs`・`config/io.rs`・`config/migrate.rs`・`config/validate.rs`・`config/contrast.rs`（テストは `config/tests.rs` と各子の `tests.rs`）
  - 件数パラメータの名前の索引: `appearance.visible_rows` = 可視行数 / `search.result_limit` = 検索・フォルダの結果リスト最大長（`Engine::search` と `capture_folder_list_context` の fetch_limit）/ `search.recent_limit` = 空クエリの recent 件数
- `search.rs` と子 `search/build.rs`・`search/query_plan.rs`・`search/scoring.rs`（private の関数を読むテストは `search/scoring/tests.rs`）・`search/path_store.rs`・`search/footprint.rs`。テストは `search/tests/` に機能別（`mod.rs`・`common.rs`・`basic.rs`・`ranking.rs`・`incremental.rs`・`migemo.rs`・`path.rs`・`build.rs`・`performance.rs`）
  - **並列の列は添字で対応づけて持つ**: `entries` / `lower_names` / `lower_file_names` / `char_masks` / `file_name_char_masks` / `kana_lower_names`。すべてが `Vec` ではない（`lower_names` / `lower_file_names` は `str_arena`、表示名と `kana_lower_names` は `index_tree` の `NameArena`、マスクは `columns` の `SegVec`）。記憶域は列ファイルを指す本体と所有の末尾に分かれる（`columns.rs`）。列を足すときは下の「実装前チェック（必須）」
- `indexer.rs` と子 `indexer/scan.rs`・`indexer/keys.rs`・`indexer/columns.rs`・`indexer/cache.rs`・`indexer/cache/breakdown.rs`（列ファイルのテストは `indexer/cache/tests/v11.rs`、派生の列を導き直す費用の計測は `indexer/cache/tests/rederive_cost.rs`）・`indexer/colfile.rs`（テスト `indexer/colfile/tests.rs`）・`indexer/path_env.rs`。共有治具は `indexer/test_support.rs` の 1 つだけ（ガードを写すと相互排除が消える）
## 開発ルール

- **UI 表示文字列を持たない。** エラーは `is_error: true` や専用の error 型で返し、文言は UI 層（`src-tauri/src/egui_shell/strings.rs`・`snotra-settings/src/i18n.rs`）が組み立てる。理由は UI 非依存であること（Win32 非依存ではない）
- **テストから実 `%APPDATA%\Snotra` に触れない。** 読む側: fixture に `HistoryStore::load()` を使わない（空は `HistoryStore::empty()`、内容は `HistoryStore::load_in` へ注入。食い違いは CI では緑のまま開発機でだけ出る・#963）。書く側: `Config::config_dir()` を内部で解決する製品の入口を通るテストへ記録を足すと、テストは緑のまま実ファイルを書く。dir を注入する入口（`load_cache_in` / `save_cache_sorted_in` の形）へ寄せ、`SNOTRA_CONFIG_DIR` で迂回しない（プロセス大域ゆえ並列の他テストを動かす）。検算はフルテスト前後で実ファイルが変わらないことを測る。`tests/` の `#[ignore]` 計測コードだけは `load()` でよい
- **定数（塊の大きさ・バッファ長・閾値）で分岐する実装では、fixture がその定数を跨ぐようにする。** 跨がない fixture では、片側の分岐が一度も走らない（#1056 の `KANA_CHUNK`）。到達していないのか、到達したが分岐を見ていないのかは、塊が 1 つでも効く対照の変異が赤くなるかで切り分ける。テストは定数を参照し、値を写さない
- `#[cfg(windows)]` のテストは `#[cfg(windows)]` で囲むか `if let Some(..) =` でスキップする。`assert!(value.is_some())` のような環境前提のアサーションを書かない

## 実装前チェック（必須）

- `Ord` / `Reverse` / `BinaryHeap` を扱う変更では、`BinaryHeap` の先頭が最良/最悪のどちらかを実装前に明記する。top-k 更新を変えたら入力順を変えても結果が不変なテストを足す/直す
- `SearchEngine` にフィールドを足す前に、既存の列で代替できないか・導出できないかを検討する。導出の可否は「その読みが早期 return の前か後か」で決まる（`PERFORMANCE.md`「パスクエリ全走査のコスト — `normalized_keys` を保持するか導出するか」）
- 並列の列を足すときは同時に触る: `EntryView`・`entry_view()`。Wave 1 の文字列正規化は `compute_wave1`、Wave 2 のマスクは `compute_wave2` に足す。**`new_with_cached_masks` は `compute_wave1` も `compute_wave2` も通らない（派生文字列とマスクは `CachedMasks` から来る）**——キャッシュに載る列は下の「IndexCache バージョン変更チェックリスト」も当て、載らない列は `new_with_cached_masks` の中で別に建てる（`kana_for_cached` の形）。要素ごとの確保を持つ列（`Vec<String>` 等）にせず、`str_arena` / `NameArena` の表現で持つ
- kana の列（`kana_lower_names`）は、製品の経路では migemo 有効時だけ建つ。アクセスは `is_empty()` ガードを通し、構築の分岐は `compute_wave1(.., migemo_enabled)` と `new_with_cached_masks` へ**同時に**入れる（片方だけだと migemo ON でも空になる）。列ファイルから組む経路では `SearchEngine::set_kana` が kana を migemo に合わせ、PATH の末尾では `extend_with_path_entries` が kana も伸ばす。migemo の切り替えは `IndexInputs` の差分による再構築で反映される
- 列ファイル（`indexer/colfile.rs`）に列を足す・並べ替えるときは、解析と全件検証（`parse`）・内訳（`byte_rows` の `LABELS`）を同時に直し、版を上げる（下の「IndexCache バージョン変更チェックリスト」）。検証は、ファイルから読む値をすべて確かめてから `&str` や添字として使う形を保つ
- 派生文字列の潰しは、ビットマスクを確定した**後**に行う（理由と検知器は `indexer/columns.rs` の `derive_entry_lowers` / `derive_entry_collapsed` の doc）

## クロスモジュール不変条件

### `normalize_entry_key` の冪等性契約

- `indexer::normalize_entry_key` は**冪等**である（規則の定義は `indexer/keys.rs` の `//!` と `normalize_entry_key_into`、検知器は `migrate_normalize_keys_is_idempotent`）。依存するモジュールは `git grep normalize_entry_key` で数える
- **記録側と照合側は同じ関数を通す。別実装を足さない。** 1 バイトずれても結果は黙ってずれる（ブーストやスコアだけが消える）。パスキーは `normalize_entry_key_into`（末尾セグメント版 `normalize_file_name_key_into` も含む）、照合用の名前とクエリは `query::normalize_for_match`、派生文字列の共有判定は `query::measure_derived_sharing` を通す。照合側の `search/path_store.rs` だけは、性能のためにパスキーの規則を再実装している（一致は `search/tests/path.rs` の `path_store_cursor_matches_*` の 2 本が守る）。パスクエリの照合も、性能のために子のキーを組み立てずに親の照合状態から決める（`search/path_store.rs` の `with_parent_match`）。キーを組み立てて `find` する経路との一致は、`formal/Snotra/Search/PathBoundary.lean` の `child_find_eq` と、`search/tests/path.rs` の `path_boundary_*` が守る（製品が通る照合オートマトンは Lean の外にあり、`path_boundary_automaton_matches_reference_exhaustively` が守る）。パスキーの規則を変えたら、`search/path_store.rs`（写しの所在は同ファイルの `push_segment` の doc）と `tests/path_query_cost.rs` の写しも直す。クエリ側の `path_query`（`search/query_plan.rs`）は照合用の名前とも別の正規化である。パスマッチの照合用の合成（NFC）だけは、パス側とクエリ側が `query::compose_for_path_match` を通す（識別用のパスキーには当てない）
- 規則を変えるときは、依存するモジュールすべてと冪等性を確かめる

### `char_bitmask` は `query.rs` に一元化済み

`char_bitmask` 系のマスクとその派生（`name_char_mask` / `file_char_mask` / `lower_file_name`）は `query.rs` だけが定義する。`search.rs` と `indexer/columns.rs` は import して使い、手書きしない。

### incremental cache とパスクエリ

パスクエリの再利用は、`norm_query` ではなく `path_query` の実値の接頭辞で決める（`IncrementalCache::can_reuse`）。非パス → パスの遷移は再利用しない。収集は `IncrementalCache::candidate_cap` の上限を超えたら、集めた分を全部捨てる（一部だけ残すと次の打鍵が一致を落とす）。正しさは read 側の述語と全部捨てることが担い、上限の値は費用だけを決める（論証は `can_reuse` / `candidate_cap` の doc、計測は `PERFORMANCE.md`「採用: パスクエリでも伸ばしたクエリで前回の候補を使い回す（#1669）」、却下した経路は `PERFORMANCE.md`「採用: パスクエリで再利用されえない候補を集めない」）。

## データ永続化の注意

満たしたかの検証は `/persistence-check` で行う（失敗の型もそこが持つ）。

- シリアライザを替えるとき・**データの意味を変えるとき**は、どちらも版をバンプし旧形式のフォールバックを足す（バイト列が同じでも解釈が変われば破損と同じ）
- `deserialize_failed → save()`（デコード失敗で空データを即保存）をしない。フォールバック読み込みを先に試し、次の通常 save で新形式へ昇格させる
- **読み込み失敗は種類で扱いを分ける**（区分と各分岐の保全は `config/io.rs` の `LoadOutcome` / `load_from_dir_reporting` の doc）。1 分岐を直すときは同じ `match` の兄弟分岐の保全方針も揃える
- TOML フィールドを別 struct へ移すときは削除せず `#[serde(default, skip_serializing)] pub field: Option<T>` で残し、`apply_migrations()` で `take()` して移す。`Config::default()` の明示初期化に `field: None` を足す。部分的なテストでも他の移行の副作用を踏まえてアサーションを組む
- serde 表現（variant・`untagged` / `flatten` / `tag`）を変えるときは、旧形式が deserialize できるテストを新形式の往復とは別に足す。旧形式が parse に失敗すると `.bak` 退避で全設定が消え、`apply_migrations()` では救えない。旧形式は `Legacy { .. }` variant 等で受理する
- オンディスク struct を触るときは（「バイト形式不変」を主張する場合も）、後方互換を**旧形式の凍結バイト列**からの load で証明する。新コードの出力を golden にしても forward-stability しか示さない。形式を変える計画は、着手前に最小 spike で往復バイト一致を確かめてから建てる

## history.rs のキー正規化に関するチェックリスト

パスキーの形式を変えたら 3 者を同時に揃える（片方だけ直すと互換性バグが残る）:

1. 新規記録（`record_launch` / `record_folder_expansion`）で正規化しているか
2. 既存データ移行（`load()` 内 `migrate_normalize_keys`）で全キーを正規化しているか
3. 外部向け参照 API（`get_global_stats` / `query_count_normalized` 等）が正規化を内部で完結させているか

クエリキーは `query::normalize_history_query_key` を使う。raw なマップを返して呼び出し側にキー形式を知らせる pub API を作らず、`query_count_normalized` の形で包む。

## IndexCache バージョン変更チェックリスト

現行版は列ファイル（`indexer/colfile.rs`・v11 から）である。列を足す・形を変えるときは全部を揃える（1 つ欠けるとキャッシュヒット時とミス時で結果が違う）:

1. `colfile.rs` の列の並び（`col`）・書き出し（`write`）・解析と全件検証（`parse`）・内訳（`LABELS`）へ足す
2. `INDEX_CACHE_VERSION` をバンプ
3. 直前の版を読む分岐を残す（列ファイルの版なら、その版の `parse` を残す）
4. `load_cache_in_with` のフォールバックチェーンへ分岐を足し、各分岐で `LoadCacheResult.version` に読めた版を入れる。直前の版は `Write` で現行版へ書き戻す（読んだ形に無い全件の `Vec<AppEntry>` を作り直さない・下の「indexer.rs の索引更新の契機」）
5. 検証に壊れた入力を与えるテスト（`indexer/colfile/tests.rs`）へ、足した列の壊れ方を 1 件ずつ足す
6. 走査して建てる経路（`new_with_cached_masks` → `save_columns_in`）で、足した列も伸ばす
7. **直前の版を受け取る側を数え直す**（版を上げた瞬間、直前の版が全ユーザーの手元の版になる）: (a) `cache_byte_breakdown_in` のチェーン、(b) `load_cache_in_reports_the_version_it_actually_read` の分岐、(c) 直前の版の凍結バイト列を `load_cache_in` 経由で読むテスト（`try_deserialize_with_header` の直呼びでは分岐選択を通らない）。分岐の数を散文に書かない
8. golden bytes（`indexer/cache/tests/v11.rs` の `v11_on_disk_format_is_stable`。kana の節の有無の 2 つ）を更新する。線上表現を変えない版上げでは、直前の版の凍結バイト列の版の欄だけを差し替えて比べる（`indexer/cache/tests.rs` の `with_version`）

データの意味だけを変えて版を上げるときも、直前の版を受け取る側の数え直しと golden bytes の更新は要る。派生の列の意味を変えたときは、直前の版の派生の列をそのまま書き戻さない（旧い意味のまま現行版になる・`load_cache_in_with` の旧版の分岐のコメント）。3 と 4 を当て、旧版の分岐で派生の列を 1 件ずつ導き直す（`raw_path_into` でフルパスを組み直し、`derive_entry_collapsed` で導く。kana は旧い列を捨ててから `set_kana` で建て直す。`set_kana` は kana が揃っていると何もしない）。導き直しは `Write` と `Skip` のどちらでも行い、書き戻すのは `Write` のときだけにする。書き戻しは、導き直した索引から `write_back_engine_in` で書く（`upgrade_legacy_cache_in` は `Vec<AppEntry>` を受け取るので通さない）。kana だけを導き直す経路は `load_cache_in_with` の v12 の分岐にある（#1658）。照合用の名前とマスクを導き直す経路はまだ無く、最初にそれらの意味を変える版上げをする PR で作る（#1640。検算の雛形は `indexer/cache/tests/rederive_cost.rs` の `rederived_columns_match_the_column_file`）。列を廃止するときは、目次の位置を残して長さ 0 で書いてよい（`indexer/colfile.rs` の `col::RETIRED_KANA_MASKS`）。

**postcard の旧版（v2〜v6）を読む型は残す。** 派生文字列 2 列（`str_arena`）の serde の実装は、v6 の線上表現と 1 バイトも違わないことを `*_wire_format_is_identical_to_*` の検知器が守る（適用範囲は `str_arena.rs` の `//!`）。製品は v7〜v11 を読まない。内訳の計測コード（`cache_byte_breakdown_in`）は v7〜v10 を読まない（v11 は列ファイルとして読む・#1597）。

## engine.rs のロック最小化パターン

- `Config` だけは `Mutex<Engine>` の外から読める（`config_handle()`）が、書き（`update_config`）は `&mut self` のまま内側に置く。この非対称を崩さない（理由は `engine.rs` の `config` フィールドの doc）
- `FolderListContext`: ロック内でスナップショット → ロック外で I/O → ロック内で `finalize_folder_list_unlimited()`
- `PrebuiltIndex`: ロック外で構築 → ロック内でスワップ → 外した索引（`RetiredIndex`）はロック外で drop。入口は `PrebuiltIndex::from_material` の 1 つ
- `PreparedHistorySave`: ロック内で snapshot → ロック外で `save()`
- 新しい `Engine` メソッドで I/O や索引構築をロック内に入れない

## index.bin 書き込みの排他（INDEX_WRITE_LOCK）

- **`index.bin` を書く新しい経路は必ず `with_index_write_lock` を経由させる**（固定 tmp 名の置換ゆえ単一書き手が前提）。`save_cache_sorted` 自身はロックを取らない
- 形式昇格と kana の書き戻しの分岐は読みがロックの外にあり、そのウィンドウは起動順序だけで閉じている（`INDEX_WRITE_LOCK` の doc）。ロード後に走りうる書き手を足すときは見直す
- 自プロセスがマップしている `index.bin` も tmp → rename で置き換えてよい（古いマップは古い中身を読み続ける・`font_file.rs` の `map_shared` の `SAFETY`）。置き換えられないボリュームではマップしない形（`columns.rs` の `Backing::open`）を崩さない。`index.bin` をその場で書き換える（切り詰める・上書きで開く）書き方は、マップした列の中身を変えるので採らない

## indexer.rs の索引更新の契機

- 更新の契機と `index.bin` を書く契機は別である（`indexer/cache.rs` の `//!`）。旧版の書き戻しは `load_cache_in_with` の旧版の分岐に置く（postcard の旧版は `upgrade_legacy_cache_in`、列ファイルの旧版は `write_back_engine_in`）
- **migemo 有効なのに kana の節を持たない列ファイルを読んだときの kana の書き戻しは、旧版の昇格と同じ扱いである**（`LegacyUpgrade::Write` の起動の経路だけ・#1563）。起動後の走査しない再構築（`Skip`）では書き戻さない。組み立てが所有の kana を建て、次の起動で書き戻す
- **旧版の分岐で、読んだ形に無い全件の `Vec<AppEntry>` を作り直してから導いて昇格させない**——ロード直後に全エントリの複製が戻る（#970）。v2〜v6 の分岐は読んだ `entries` をそのまま使うので当たらない。列ファイルの旧版から 1 件ずつ導き直す形は当たらない（`PERFORMANCE.md`「列ファイルから派生の列を導き直す費用（#1638・2026-12-10 計測・GPDWINMini）」）

## `scan_all` の重複排除

根ごとの役割（`root_roles`）で照合と記録を分けている（機序は `indexer/scan.rs` の `root_roles` の doc）。CI が守らない退行の適用範囲は `Dedup::accept` の doc。

**重複排除を並列の走査の中へ入れない**——根を歩き終えてから、その根の前順の列へ順に当てる（勝者が今と同じである根拠は `scan_all_with_threads` の doc）。

## エントリ名の導出ルール

`indexer/scan.rs` はファイルを `file_stem()`（拡張子なし）、フォルダを `file_name()` で名付ける。`folder.rs` のフォルダ内列挙は拡張子付きの `file_name()`（展開時は拡張子が手がかりになるため）。この導出は共通関数へ括り出さない（各処理に隣接しており束ねる消費者が無い・#997。別モジュールに消費者が生じたら再検討）。

## Config のフィールドと既定値

config のフィールドには到達性の検出器が無い（`docs/development-principles.md`「config の値は、読まれなくても誰も気づかない」）。

- **新しい config フィールドには、追加と同じ変更で消費者を与える。** 読まないなら、理由をフィールドの doc コメントに書く。機械検査は無い（#894）
- **既定値のリテラルを写さない。** フォールバックの正本は、各セクションの `Default` 実装である（#680・#795）。ただし、読み元が違えば同じ数でも写しではない（#826）
## Config のデシリアライズ経路

- `Config` をデシリアライズする新しい経路（インポート・テスト用ファクトリ等）は `apply_migrations()` の要否を明示的に判断する（迂回すると旧版の移行が漏れる）
- `Option<T>` を「明示設定か」の sentinel に使うなら、`Default` は `None` を返す（`Some` だと `[search]` 不在でも `is_none()` が偽になり移行が起きない）。使う側は `effective_*()` で既定へ解決し、`get_or_insert_with` は `apply_migrations()` の最後にまとめる。既定へ戻すときは `Config::normalized_default()`（移行を通した既定値）を使う（検知器 `normalized_default_resolves_all_migration_sentinels`）
