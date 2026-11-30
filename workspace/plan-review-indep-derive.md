# #1563 独立導出（issue の WHAT だけからコードを読んで導出）

**workspace/ の計画（plan.md・research.md・adversarial-1563.txt）は読んでいない・目にしていない。**
読んだのは issue #1563 本文と、指定ディレクトリ内のコード・文書だけ（行番号は 2026-11-30 の作業ツリー `8d6eb71d` 時点）。指定外で触れたのは `snotra-core/Cargo.toml` の grep 1 回（`memmap2` が Windows 限定の依存であることの確認）と、`scripts/` の grep だけ。**`snotra-settings/` は範囲外で読んでいない**（穴 C・K に関係）。

凡例: 【新】新規ファイル／【変】変更／⚠️ 確信が持てない所見

---

## 1. 変更が要るファイルとシンボル

### 1.1 snotra-core — 形式・読み書き（P1）

| ファイル / シンボル | なぜ要るか | 根拠 |
|---|---|---|
| 【新】列ファイルの読み書きモジュール（例 `snotra-core/src/index_file.rs` か `indexer/cache/` の子）: ヘッダ（`INDX`・11・件数・目次）、8 B 境界の列配置、書き出し、`Backing`（マップ／8 B 境界の所有バッファ）、全件並列検証 | 設計 2・4・6・7。既存は postcard の `IndexCache` 構造体しか無い | `indexer/cache.rs:164-204`（`IndexCache<'a>`）、`binfmt.rs:138-205`（postcard 前提） |
| 【新】`Col<T>`（ポインタ + 長さ）と `SAFETY` | 設計 2 | — |
| 【変】`indexer/cache.rs` `INDEX_CACHE_VERSION`（10→11） | 版上げ | `cache.rs:49` |
| 【変】`indexer/cache.rs` `IndexCache<'a>` → `IndexCacheV10` へ改名（読むだけ。`Serialize` は凍結バイト列の治具用に `cfg(test)`） | v10 からの昇格（設計 10）とチェックリスト 3 | `cache.rs:164` |
| 【変】`indexer/cache.rs` `INDEX_WIRE_SINCE` と `cache/breakdown.rs` `cache_byte_breakdown_in` | 線上表現が変わる版上げなので `INDEX_WIRE_SINCE` の doc の規則（「線上表現を変えて版を上げるときだけ、これを上げる」）が発火。`INDEX_WIRE_SINCE..=INDEX_CACHE_VERSION` を `IndexCache` 1 構造体で読むループ（breakdown.rs:267-270）は v11 を読めず、v7〜v10 は別構造体の範囲へ分ける必要がある。v11 の節ごとの内訳は新規 | `cache.rs:51-58`、`breakdown.rs:17,259-302` |
| 【変】`indexer/cache.rs` `load_cache_in` | 先頭に v11 分岐（マップ → 検証 → `config_hash` 照合 → 材料）、続いて v10 分岐（postcard）。各分岐で `version` を入れる（チェックリスト 4） | `cache.rs:1083-1126` |
| 【変】`indexer/cache.rs` `upgrade_legacy_cache_in` / `finish_legacy_read` / `LegacyRead` | 書き先が v11 になる。v2〜v6 の昇格も v11（kana 込み）を書くので migemo の設定が要る。**v10 は `entries` を持たないので `LegacyRead{entries}` の経路に載せられない**（下 5 章の穴 A） | `cache.rs:979-1070`、`snotra-core/CLAUDE.md`「indexer.rs の索引更新の契機」 |
| 【変】`indexer/cache.rs` `save_cache_sorted` / `save_cache_sorted_in` | v11 は `assemble` 後の形を書く（設計 1）。kana を保存の前へ移す（設計 8）→ migemo を引数に取る。返り値 `(IndexTree, CachedMasks, bool)` は「マップした材料 or 所有のまま」へ変わる | `cache.rs:753-812` |
| 【変】`indexer/cache.rs` `rebuild_and_save` | 「走査 → assemble → kana → v11 保存 → マップ」（設計 8）。migemo を受け取る。保存失敗時は所有のまま返す | `cache.rs:849-878` |
| 【変】`load_cache_with_stats` / `load_cache_with_stats_in` / `try_load_with_stats_in` / `load_or_scan_with_stats(_in)` / `load_cached_material(_in)` / `load_cached_entries(_in)` | v10 昇格と kana の書き戻しに migemo が要る（設計 9・10）→ 引数追加。`load_cached_entries` は mapped 材料から `materialize` する口が要る | `cache.rs:371-421,495-708,827-835` |
| 【変】`LegacyUpgrade`（`Write`/`Skip`） | kana の書き戻し（設計 9）は「読み直して建てる」drain（`load_cached_material` = `Skip`）で起きる必要があるが、同じ `Skip` を corpus テストの入口（`load_cached_entries`）も使い、そちらは**絶対に書いてはならない**。2 値では足りない（穴 B） | `cache.rs:947-959,414-417,821-822` |
| 【変】`LoadOrScanStats`（`cache_read` の意味、検証・書き戻しの区間） | 「`cache_load` と `total` の間に処理を足すときは項目を作ること」の規則。マップは「読む」ではなくなり、全件検証・kana の書き戻し save が新しい区間 | `cache.rs:60-130`（特に 62-65・75-82・85-105） |
| 【変】`index_built_at_in` | `peek_first_field::<u64>(10)` で**ヘッダ直後の postcard varint** を `built_at` として読む。v11 のヘッダが「件数・目次」を先に置くと設定アプリの最終構築日時が壊れる（穴 C） | `cache.rs:342-345`、`binfmt.rs:117-179` |
| 【変】`indexer.rs` `IndexMaterial`（`tree`・`masks`・`from_untrusted`・`extend_with_path_entries`・`tree()`・`into_parts`・`has_masks`） | ロード結果がマップした engine 形になるので、材料に新しい表現（variant）が要る。PATH の末尾追記もこの型の責務（設計 2「PATH の末尾だけ `Vec<T>`」） | `indexer.rs:56-130` |
| 【変】`indexer/path_env.rs` `scan_path_env` / `scan_path_dirs` / `reject_existing` | 引数が `&IndexTree`。ロード経路（main と drain の Loaded）で `IndexTree` を所有で作ると、マップで消したはずの名前アリーナ等が戻る（穴 D）。マップした列の上で `file_key_into` / `path_into` 相当を呼べる形が要る | `path_env.rs:185-271`、呼び手 `src-tauri/src/main.rs:290`・`src-tauri/src/indexing.rs:137` |
| 【変】`indexer/columns.rs` `extend_cached_masks`（と PATH 末尾の lower/mask/kana の導出） | 末尾は所有の列。kana の末尾分も要る | `columns.rs:234` |
| 【変】`binfmt.rs` | ほぼ不要だが、`BinFile::save_bytes`（`pub(crate)`）を v11 の書き手が使う。`peek_first_field` の doc「17 MiB の index.bin」 | `binfmt.rs:97-107,111-112` |
| 【変】`index_tree.rs` `IndexTree::columns` / `TreeColumns` / `from_parts` | `columns()` は v10 の保存にしか使っていない → v11 保存が engine 形から書くなら非テストで dead_code になりうる（`.claude/rules/rust.md` の「公開面を狭めるとき」）。`from_parts` は v10 読みで残る | `index_tree.rs:286-304,489-534,558` |

### 1.2 snotra-core — `SearchEngine` の列（P2）

| ファイル / シンボル | なぜ要るか | 根拠 |
|---|---|---|
| 【変】`search.rs` `SearchEngine` のフィールド（`entries`・`lower_names`・`lower_file_names`・`char_masks`・`file_name_char_masks`・`kana_lower_names`・`kana_char_masks`・`any_name_has_path_sep`）+ `Backing` | 設計 2 | `search.rs:116-171` |
| 【変】`search/path_store.rs` `CompactEntry` | `is_folder: bool` / `file_name_is_lower_name: bool` を `u8` のフラグへ（設計 3「`bool` は直接読まない」）。`#[repr(C)]`・明示パディング（golden を決定的にするため 0 で書く） | `path_store.rs:73-104` |
| 【変】`path_store.rs` `PathStore`（`entries`・`names`・`table`・`sorted_prefix_len`・`generation`）と `get` / `name_at` / `names_blob` / `mark_file_name_is_lower_name` / `adopt` / `shrink_to_fit` / `footprint_rows` / `TreeNodes for PathStore` / `push_own_segment` / `cmp_paths` | 列の型が `Col<T>` + 末尾 `Vec<T>` になり、読み口で `i < base_len` 分岐（設計 2）。マップ側は不変なので `mark_file_name_is_lower_name` は書き出し側専用になる | `path_store.rs:106-200,338-357` |
| 【変】`search/scoring.rs` `entry_view` / `score_one_entry` / `result_at` | `result_at`（342-350 行）が `paths.get(i).is_folder` を、`score_one_entry` が `v.entry.is_folder`（625 行）・`v.entry.file_name_is_lower_name`（529 行）を、`entry_view` が `entry.file_name_is_lower_name`（423 行）をフィールドで直読み → アクセサへ。`self.char_masks[i]` / `file_name_char_masks[i]` / `kana_char_masks[i]`（465-471 行）と `kana_lower_names.get(i)`（552 行）→ 読み口。`HistoryLookup::may_hit`（171-177 行・`paths.key_tail_into`）と `with_normalized_key`（141 行・`with_cursor`）は `PathStore` 経由なので、`PathStore` 側の読み口で済む | `scoring.rs:141,171-177,203-207,342-350,402-429,463-471,507,529,552,625` |
| 【変】`search/path_store.rs` `PathCursor::normalized` / `PathCursor::append` / `with_cursor` | `store.entries[i].parent`・`store.table[store.entries[idx].aux]` を**フィールドで直読み**している（path_store.rs 435 行付近・482-488 行付近）。末尾の分岐（`i < base_len`）が要る読み口で、`path_query_cost` の A/B が測る場所 | `path_store.rs:435-505` |
| 【変】`search/build.rs` `assemble` / `new` / `new_with_migemo` / `from_material` / `new_from_tree` / `new_with_cached_masks` / `kana_for_cached` / `compute_kana_char_masks` | 合流点が「所有の組み立て → v11 バイト列（`Backing::Owned`）または マップ」へ変わる。`shrink_to_fit` はマップ側に意味が無い | `build.rs:195-573` |
| 【変】`str_arena.rs` `LowerNameColumn` / `LowerFileColumn` / `OptionalStrArena` / `Bits` | 書き出し側（builder）としては残るが、engine の読み側はマップ上のビュー型が要る。`*_wire_format_is_identical_to_*` は v10 読みのために残す（issue「注意」） | `str_arena.rs:42-104,127-260,313-700` |
| 【変】`index_tree.rs` `NameArena` | 表示名と kana の読み側がマップ上のビューになる。serde impl は v10 読み用に残る | `index_tree.rs:50-283` |
| 【変】`search/footprint.rs` `SearchEngine::footprint_rows` | 網羅分解（`..` 禁止）なのでフィールド変更で必ず触る。マップ部はヒープ 0、所有バッファ・末尾は数える | `footprint.rs:107-125`、`path_store.rs:200-237` |
| 【変】`engine.rs` `PrebuiltIndex::from_material` / `Engine::from_material` / `apply_prebuilt_index` / `replace_entries` | 材料の表現変更が通る。差し替え（`apply_prebuilt_index`）はロック内の代入で旧 engine（旧マップ）が drop される＝設計 2 の前提を担う箇所 | `engine.rs:55-75,163-185,295-303,349-375` |
| 【変】`lib.rs` | 新モジュール宣言 | — |
| 【新】`SearchEngine`（または `Col<T>` / `Backing`）の `unsafe impl Send` / `unsafe impl Sync` と `SAFETY` | `Col<T>` を生ポインタで持つと既定で `!Send`/`!Sync` になる。現状は `Sync`（`search_with_options` と `recent_history` が rayon のクロージャから `&self` を読む・`search.rs:383-428,475-482`）と `Send`（index ビルドのスレッドで建てた `PrebuiltIndex` を `Mutex<Engine>` へ渡す・`indexing.rs:240-245`・`engine.rs:301-303`）に依存している。issue の `SAFETY` は破棄順しか述べていない。根拠は「マップは読み取り専用で、共有モードが他の書き手を拒む」 | 左記 |

### 1.3 src-tauri（P3）

| ファイル / シンボル | なぜ要るか | 根拠 |
|---|---|---|
| 【変】`src-tauri/src/main.rs` の `load_cache_with_stats` 呼び出しと PATH マージ | migemo 引数・`scan_path_env` の引数型 | `main.rs:252,288-292,318` |
| 【変】`src-tauri/src/indexing.rs` `build_index_from_material` / `drain_index` / `material_without_scan` | Loaded 経路は「マップするだけ」+ kana 書き戻し、Scanned 経路は `rebuild_and_save` が保存・マップまで行う | `indexing.rs:122-143,171-260` |
| 【変】`src-tauri/src/indexing.rs` のソース文字列テスト（`indexer::rebuild_and_save(` / `load_cached_material(` の出現を数える） | 呼び出しの綴りが変わると落ちる | `indexing.rs:395-434,459-485,552-569` |
| 確認のみ `src-tauri/src/egui_shell/search_worker.rs` | 検索が engine ロック内で走る前提（設計 2）の根拠 | `search_worker.rs:58-60` |
| 確認のみ `src-tauri/src/startup.rs` | `index_load` / `engine_build` の区間の中身が移る（構築がロードへ移る）。区間名は変えなくてよいが、P4 の受け入れの読み方に関係 | `startup.rs:175-178,304-342,454-460` |

### 1.4 計測・テストのハーネス（P2/P4）

- `snotra-core/tests/memory_footprint.rs`（`load_or_scan_with_stats`・`scan_path_env(material.tree())`・`has_masks`・`INDEX_CACHE_VERSION`・`cache_byte_breakdown_in`・`footprint_rows`。277-427・535-561 行）。計数アロケータはマップを数えないので、受け入れ（PrivComm）は `scripts/measure-memory-stages.ps1` 側で測ることになる
- `snotra-core/tests/match_cost.rs`（137-154 行）・`tests/path_query_cost.rs`（134-189・318-336・430-450・558-560 行）・`tests/search_allocations.rs`（509-515 行）: API 変更の追従と P2 の A/B
- `snotra-core/src/search/tests/path.rs:725`（`scan_path_env(material.tree())`）・`search/tests/build.rs`（`assemble_shrinks_parallel_vecs_to_fit` が `engine.entries.capacity()` 等を直読み 641-683 行、`path_merge_*` 系 266-573 行、`kana_column_survives_chunked_parallel_merge` 976 行）
- `snotra-core/src/indexer/cache/tests.rs` 全般（4 章参照）
- P4 の受け入れを測るスクリプト（確認のみ。区間名・項目名は変わらない見込み）: `scripts/measure-memory-stages.ps1`（段階ごとの commit）、`scripts/bench-startup.ps1`（65-66 行の区間名・187 行の `index_load_unattributed_ms`）、`scripts/lib/SnotraStartupContract.psm1`（98・168-172 行の `index_load_unattributed_ms` の非負の契約。`LoadOrScanStats.total` の範囲を変えると影響しうる）

---

## 2. 変更で偽になる散文

### コード内
- `search.rs:1-6`（「並列 Vec で保持」）、`:94-115`（struct doc「parallel Vecs」「`new()` を更新」）、`:120-131`（`lower_names` の型はアリーナ）、`:138-145`（`char_masks: Vec<u64>`）、**`:146-150`（kana は「インデックスキャッシュには保存しない」→偽）**、`:154-166`（`any_name_has_path_sep` は「構築時に測った結果」→ファイルのメタになる）
- `search/build.rs:1-15`（//!: kana は毎回構築・`assemble` 集約）、`:196-208`（`shrink_to_fit` の理由「index.bin 経由の Vec」）、**`:448-456`（「kana 列はディスクを通らない…index.bin に保存しない」→偽）**、**`:477`（「kana は毎起動再計算する（キャッシュに持たない）」→偽）**、`:131-136`
- `search/path_store.rs:1-20`（//!: `adopt` で move・「1 件 12 B の構造体の列」）、`:58-104`（`CompactEntry` の 2 つの `bool`・「この bool は無料」）、`:106-112`（`adopt` は「1 バイトも写さない」）、`:130-136`（`generation` の「構築後に書き換える口を足すなら世代も進める」— 末尾追記がその口になりうる）
- `index_tree.rs:55-62`（**`NameArena`「ディスクを通らない消費者が 1 つある——`kana_lower_names`」→偽**）、`:77-80`（不変条件は「構成から従う」— マップ側では検証で担保に変わる）
- `str_arena.rs:1-25`（//! 線上表現は変わっていない — v10 読みについては真のまま残る。⚠️ 適用範囲を「v10 の読み」へ書き直す要あり）、`:119-124`
- `indexer/cache.rs:1-13`（//!: 書き込みロック・「旧版を読んだ起動は中身を変えないまま現行版で書き直す」— kana 書き戻しは旧版でない v11 でも書く）、`:42-58`（`INDEX_CACHE_VERSION` / `INDEX_WIRE_SINCE`）、`:75-82`（`cache_read`「バイト列として読む時間」）、`:136-140`（`LoadOrScanResult.material` は「v7 は〜」）、`:150-204`（`IndexCache` の doc 全体）、`:335-341`（`index_built_at_in`「17 MiB」・先頭フィールドの依存）、`:741-812`（`save_cache_sorted(_in)` の返り値の説明）、**`:814-826`（`load_cached_material`「その 2 つは index.bin の中身を変えない（…migemo の列は構築が足す）」「`Skip` で読む…起動の後に index.bin を書くのは走査だけに保つ」→偽）**、`:902-945`（`LoadCacheResult.material`）、**`:947-959`（`LegacyUpgrade` の `Skip` の理由）**、`:1128-1134`（v7〜v9 のコメント「現行版と線上表現が同じ」）、**`:1276-1291`（`INDEX_WRITE_LOCK`: 書き手の列挙、「索引ビルドのスレッドも…`Skip` で読むのでこの経路を通らない」→偽、「ロード後に走りうる書き手をこの経路へ足す日には、ウィンドウが戻る」が発火）**
- `indexer.rs:1-11,49-98`（`IndexMaterial` / `from_untrusted` の「`load_cache_in` が `from_parts` で」）
- `indexer/columns.rs:20-38`（`CachedMasks` の出所）
- `binfmt.rs:111-112`（「17 MiB の index.bin」）
- `engine.rs:53-75,178`（`PrebuiltIndex` / `from_material` の分岐の正本の説明）
- `src-tauri/src/indexing.rs:180-182`（**「`include_path_env` と migemo の切り替えは `index.bin` の中身を変えないので」→ migemo ON では書き戻すので偽**）、`:228-237`

### 文書
- `snotra-core/CLAUDE.md`
  - 「モジュール構成」: 新ファイルの追加（`governance:check` が照合）。「並列の列は添字で対応づけて持つ…`lower_names` / `lower_file_names` は `str_arena`、表示名と `kana_lower_names` は `NameArena`」→偽
  - 「実装前チェック」: 「並列の列を足すときは…`shrink_to_fit()`」「キャッシュに載る列は…載らない列は `Collapsed` / `Raw` 分岐で別に建てる（`kana_for_cached` の形）」→ kana はキャッシュに載る。「kana 2 列…構築の分岐は `compute_wave1` と `new_with_cached_masks` の `CachedLower` 両 variant へ同時に入れる」→ v11 経路が加わる
  - 「IndexCache バージョン変更チェックリスト」: 項目 1・5・6・7 は postcard の `IndexCache<'a>` / `CachedMasks` を前提にしており、v11 の列ファイルには当てはまらない → 書き直し
  - 「版を上げずに型を替えるなら…」: 対象が v10 の読みに限られる旨
  - 「index.bin 書き込みの排他」: 「形式昇格の分岐は読みがロックの外…ロード後に走りうる書き手を足すときは見直す」→ kana の書き戻しがその書き手
  - 「indexer.rs の索引更新の契機」: issue 設計 9 が名指しで書き直しを要求
  - 「engine.rs のロック最小化パターン」: `PrebuiltIndex` の入口の記述（材料の表現が変わる）
- `SPEC.md`
  - §3（79-86 行）: 「読めた `index.bin` が旧形式だったときは、ロード時にその場で現行形式へ書き戻す」→ migemo 有効で kana 節が無い現行形式も書き戻す
  - §7.5 付近（438 行）: migemo 有効化の切り替えで `index.bin` を書くようになる（走査はしない点は真のまま）⚠️ 書き足すかは判断
  - §13.2（762-768 行）: 「起動時整合性チェックは軽量: ヘッダ検証・deserialize 可否」→ 全件の並列検証になる
  - §13.2: フォント（331・712 行）と同じく「起動中は `index.bin` をメモリマップして持つ。書き換えられない（削除・置き換えは可）」の利用者に見える挙動が新しく生じる（書き足しが要る）
- `PERFORMANCE.md`: 1715 行「第二段（mmap ゼロコピー）は**この反復の外**」は歴史の記録として真のまま。P4 で新しい節（起動の区間・段階ごとの commit・ファイルサイズ）を足す。`docs/build-commands.md:295`（`scan_ms + sort_ms + save_ms`、`build_ms`）は kana と assemble が save 側へ移ると区間の中身が変わる ⚠️
- `docs/architecture.md`: 偽になる行は見つからなかった（100・109 行は真のまま）。⚠️ `SearchEngine` がファイルを持つ（寿命がファイルに縛られる）ことを横断パターンとして書くかは判断
- `src-tauri/CLAUDE.md`: 偽になる行は見つからなかった

---

## 3. 守るべき不変条件と検知するテスト

| 不変条件 | 既存の検知器 | 新設が要るもの |
|---|---|---|
| 列は `Backing` より先に破棄されない／検索中に旧マップが解放されない（差し替えはロック内） | 無し（構造で担保） | ⚠️ 型で担保（`Col` を `Backing` の外へ出さない）。テストは置きにくい |
| `SearchEngine: Send + Sync`（rayon の並列走査と、スレッドをまたぐ `PrebuiltIndex` の受け渡し） | コンパイラ（今は自動導出） | `unsafe impl` の `SAFETY` を書く。`fn assert_send_sync<T: Send + Sync>()` を呼ぶ compile-time の検知器 |
| 壊れた v11 は cache-miss（panic しない）: オフセット単調・範囲・文字境界・UTF-8・`parent < i`・`aux < table.len()`・列長・**深さ < `CHAIN_CAP`**・`table` 非空・目次の範囲と 8 B 整列・`sorted_prefix_len <= n`・`Bits` の語数・kana 節の長さ ∈ {0, n} | `index_tree::from_parts_rejects_each_broken_invariant`（v10 側） | 各項目 1 本ずつの破損コピー → `load_cache_in` が `None`。並列検証の塊の定数を跨ぐ fixture（`snotra-core/CLAUDE.md`「開発ルール」の定数を跨ぐ規則） |
| マップ版と所有版で検索結果が一致（PATH 末尾 `i >= base_len` と kana を含む） | `search/tests/build.rs` の `assert_engines_agree`・`path_merge_after_cache_miss_agrees_with_deriving_over_the_extended_tree`・`path_merge_extends_the_tree_even_without_derived_data`・`save_side_collapse_and_assemble_measurement_agree_at_entry_view` | マップ（v11 往復）対 `SearchEngine::new` の A/B、末尾あり |
| 記録側と照合側の潰し方の一致（`measure_derived_sharing`） | `save_side_collapse_*`、`collapsed_cache_is_not_remeasured_and_absent_file_names_stay_absent`、`shared_file_name_flag_is_measured_not_inferred_from_is_folder` | v11 経路でも通す |
| `any_name_has_path_sep` が偽なら名前に区切りは無い（`skip_name` の証明） | `search/tests/path.rs` 系 | ⚠️ メタから信じるなら、偽を書いた破損ファイルで結果が欠けることの扱い（下 5 章 E） |
| `sorted_prefix_len` の範囲内で index 順 = パス順 | `sorted_prefix_fast_path_changes_nothing_over_real_index`、`path_merge_keeps_the_sorted_prefix_*` | メタから読んだ値でも通す |
| kana 2 列は {0, n}、migemo OFF で kana を使わない | `apply_prebuilt_index_rebuilds_kana_per_migemo`・`prebuilt_index_migemo_disabled_no_kana_match_no_panic`（engine.rs）・`kana_column_survives_chunked_parallel_merge` | kana 節の有無 × migemo ON/OFF の 4 通り |
| kana の書き戻し: migemo ON・kana 無しの v11 を読んだら書き戻す。corpus 入口では書かない | `load_cache_skip_does_not_upgrade_a_legacy_format`・`cached_entries_does_not_rewrite_a_legacy_index`・`load_cached_material_in_does_not_upgrade_a_legacy_format`（類型） | 書き戻しの新テスト 2 本（書く側・書かない側） |
| 旧版昇格で `built_at` を持ち越す | `upgrade_carries_the_built_at_it_read` | v10 → v11 でも |
| `built_at` が先頭フィールド | `index_cache_on_disk_format_is_stable` の assertion・`index_built_at_reads_*` 2 本 | v11 golden に同じ assertion |
| 旧版昇格は整列してから保存 | `legacy_upgrade_sorts_before_saving_so_the_tree_stays_shared` | v2〜v6 → v11 でも |
| 書き込みは `INDEX_WRITE_LOCK` 下 | `with_index_write_lock_holds_lock_during_closure` | kana 書き戻しの経路 |
| マップ中の置き換えが成功し、古いマップは古い中身を読む（NTFS） | 無し（P0 の使い捨て計測のみ） | `cfg(windows)` のテスト（`font_file/tests.rs` の前例） |
| 共有モードで他の書き手を拒む | `font_file/tests.rs`（フォント） | `index.bin` 版 |
| マップできないときは所有バッファへ写して同じ検証を通る | 無し | 写す経路を強制して同じ破損セットを通す |
| 線上表現の同一性（v10 読み） | `arena_wire_format_is_identical_to_vec_of_string`・`lower_name_column_wire_format_is_identical_to_vec_of_option_string`・`lower_file_column_wire_format_is_identical_to_vec_of_lower_file_name` | 残す（issue「注意」） |
| 空の索引でも `index.bin` が書かれる（smoke の前提） | `scripts/smoke-egui.ps1:979`・`visual-check-colors.ps1:314` が観測 | 長さ 0 の列のマップ（`Col` の dangling） |
| `to_kana` / `normalize_for_match` の意味を変えたら版を上げる（kana もディスクに載る） | `normalize_for_match_*` の検知器は意味の不変を守るだけ | ⚠️ `snotra-core/CLAUDE.md` の `query.rs` 項に「版を上げる」を足すか |

---

## 4. 永続形式の版上げ作業（`snotra-core/CLAUDE.md`「IndexCache バージョン変更チェックリスト」を当てた結果）

1. **`IndexCache<'a>` に `Cow<[T]>` で追加** — 当てはまらない（v11 は postcard の構造体ではない）。現 `IndexCache` は `IndexCacheV10` として読み専用で残す。チェックリスト自体の書き直しが要る
2. **`INDEX_CACHE_VERSION` をバンプ** — 10 → 11。読み手 `tests/memory_footprint.rs:301,557`・`tests/path_query_cost.rs:123-144` はリテラルを焼いていないので追従不要（確認）
3. **旧スキーマを `IndexCacheVN` で残す** — `IndexCacheV10`
4. **`load_cache_in` のフォールバックチェーン** — v11（マップ）→ v10（postcard。`Write` は v11 へ昇格、`Skip` は所有の材料）→ v6〜v2（既存。`Write` の書き先が v11 になる）。各分岐で `version`
5. **`save_cache_sorted` に新フィールドの計算** — kana（migemo 有効時）・`sorted_prefix_len`・`any_name_has_path_sep`・`table`・フラグ。`assemble` を保存の前へ
6. **`CachedMasks` に `Option<T>`** — v11 経路は `CachedMasks` を通らない（engine 形を直に持つ）。v10/v6〜v3 の経路では kana は従来どおり `None` 相当で計算
7. **`new_with_cached_masks` で受け取る** — v10 以前の `Skip` 経路と、昇格で engine を組む経路で残る
8. **直前の版（v10）を受け取る側を数え直す**
   - (a) `cache_byte_breakdown_in`: `INDEX_WIRE_SINCE..=INDEX_CACHE_VERSION` を 1 構造体で読むループを分ける（v7〜v10 は `IndexCacheV10`、v11 は節ごと）。`breakdown_still_reads_the_frozen_v7/v8/v9` に v10 を足す
   - (b) `load_cache_in_reports_the_version_it_actually_read`（`cache/tests.rs:1669`）に v10 と v11 の分岐
   - (c) **v10 の凍結バイト列を `load_cache_in` 経由で読むテストは今は無い**（grep で確認: `GOLDEN_V10` の使用は `cache/tests.rs:180,196` の 2 か所だけで、どちらも `try_serialize_with_header` との比較と `try_deserialize_with_header` の直呼び。`load_cache_in` を通るテストは `current_index_bytes`（2072 行）の現行版で作っている）。`GOLDEN_V10`（276 行）は magic・版・`built_at = 1_700_000_000`・`config_hash = 12345` を持つファイル全体のバイト列なので、v7〜v9 と同じく `fs::write(dir.join("index.bin"), GOLDEN_V10)` → `load_cache_in(&dir, 12345, ..)` の形で凍結 v10 標本へ転用できる。`Write`（v11 へ昇格・`built_at` 持ち越し・`version == 10`）と `Skip`（書かない）を通す。なお `index_cache_on_disk_format_is_stable` は `INDEX_CACHE_VERSION` で読み書きしている（171・196 行）ので、版を上げるとリテラル 10 へ直さないと落ちる。`GOLDEN_V9` / `GOLDEN_V8` の doc（291・312 行）は「`GOLDEN_V10` との差は版のバイトだけ」と書いており、v10 標本を残す限り真のまま
9. **golden bytes** — v11 の golden を新設（ヘッダ・目次・パディングの 0・`built_at` の位置を固定）。v10 の golden は凍結標本へ

チェックリストの外で要るもの:
- `index_built_at_in`（設定アプリ）が v11 から読める（穴 C）
- `classify_cache_miss`（v10 は `Older`）と `CachedEntriesMiss` の各テスト（`cache/tests.rs:2093-2169`）
- `frozen_v7/8/9_is_a_cache_miss_and_is_not_rewritten` は残る（v7〜v9 は今後も読まない）
- 旧版の Snotra へ戻すと v11 は `VersionMismatch` → 全走査（issue「注意」どおり。データ損失は無い）
- `/persistence-check` の「デコード失敗で空データを即保存しない」: 検証失敗は cache-miss → 背景の走査で書き直す流れなので満たす

---

## 5. issue の設計の穴・矛盾

**A. v10 からの昇格の経路が既存の旧版の分岐と噛み合わない。** 設計 10 は「今の旧版の分岐（`LegacyUpgrade::Write`）で v10 を読み、v11 を書いて戻す。ツリーから作り直して昇格しない（#1326）」。しかし既存の旧版の分岐（`finish_legacy_read` → `upgrade_legacy_cache_in` → `save_cache_sorted_in(entries)` → `derive_columns(entries)`）は `Vec<AppEntry>` を入力に取る（`cache.rs:979-1070`）。v10 は `entries` を持たないので、この経路に載せるにはツリーを実体化するしかなく、それこそ #1326 が禁じる形。v10 は「ツリー + `CachedMasks(Collapsed)` → `assemble` → kana → v11 書き出し」という別経路が要る。「今の旧版の分岐で」は `match upgrade` の判定を共有するという意味でしか成り立たない。

**B. kana の書き戻し（設計 9）が、既存の `LegacyUpgrade::Skip` の 2 つの利用者の片方とぶつかる。** 書き戻しが要る主な場面は、起動後の migemo OFF→ON（drain の `Loaded` = `load_cached_material` = `Skip`）。同じ `Skip` を corpus テストの入口 `load_cached_entries` も使い、そちらは開発者の実 `index.bin` を書いてはならない（`cache.rs:414-417,949-954`）。モードを 3 つに分けるか、別の引数が要る。あわせて `INDEX_WRITE_LOCK` の doc（`cache.rs:1281-1288`）が「ロード後に走りうる書き手をこの経路へ足す日には、ウィンドウが戻る」と書いている状況そのものになる。今日は drain が 1 本のスレッドで直列なので開かないが、⚠️ 書き戻しをロックの中で「読んだファイルがまだ同じか」（`built_at` か目次）を確かめてから書くのが安全。書き戻した後、新しい engine が古いファイル（kana 無し）のマップ + 所有の kana を持つのか、書いた新ファイルをマップし直すのかも決まっていない（前者だと kana 30.8 MiB がその回はヒープに残る）。

**C. `built_at` と `config_hash` の置き場所が「形式」（設計 4）に無い。** `index_built_at_in` は版を問わず「ヘッダ 8 B の直後の postcard varint」を `built_at` として読む（`cache.rs:342-345`、`binfmt.rs:169-179`）。v11 がヘッダの直後に「件数・目次」を置くと、設定アプリの「最終構築日時」が黙って誤値になる。`built_at` をヘッダ直後に postcard varint で置くか、`index_built_at_in` を版で分岐させる必要がある。golden の assertion（`index_cache_on_disk_format_is_stable`）がこの依存を固定している。`index_built_at_in` の消費者は設定アプリ（`cache.rs:337` の doc）だが、**`snotra-settings/` は範囲外で読んでいない**ので、他の読み方をしていないかは確かめていない。

**M. `Send` / `Sync` が `SAFETY` に無い。** 1.2 の最終行のとおり。`Col<T>` を生ポインタで持つと `SearchEngine` の `Send`/`Sync` の自動導出が外れ、rayon の並列走査と `PrebuiltIndex` のスレッド間の受け渡しがコンパイルを通らなくなる。`unsafe impl` の根拠（読み取り専用のマップ・書き手を拒む共有モード・所有バッファは不変）を `SAFETY` に足す必要がある。

**D. 設計 1 は PATH の事前フィルタを「所有の `IndexTree` が使う」側に置いているが、マップでロードした経路には、その所有のツリーが無い。** 起動（`main.rs:288-292`）と drain の Loaded（`indexing.rs:136-139`）は、ロードした材料に対して `scan_path_env(material.tree())`（引数は `&IndexTree`・`path_env.rs:269`）を呼ぶ。**Scanned 経路にも及ぶ**: 設計 8 は `rebuild_and_save` の中で `assemble` まで済ませるが、`assemble` の中の `PathStore::adopt(tree)`（`build.rs:231`・`path_store.rs:574-607`）はツリーを値で消費する（`into_columns`）。今は `assemble` が `build_index_from_material` の PATH マージの**後**（`PrebuiltIndex::from_material`）で走るので問題にならないが、順序が逆になると `indexing.rs:137` の時点でツリーはもう無い。
- 対処の選択肢は 2 つで、効き方が違う:
  - (i) v11 から所有の `IndexTree` を組み直して**持ち続ける**: 名前アリーナ・`parent`・`aux`・`table` がヒープへ戻り、PrivComm の削減（受け入れ 1）を直接削る
  - (ii) 事前フィルタの**間だけ**組んで捨てる: 常駐は戻らないが、ロード時のピークと時間（受け入れ 2）に乗る
  - (iii) `scan_path_env` / `reject_existing` をマップした列（`TreeNodes` 相当 + `file_key_into` + `path_into`）の上で動かす: どちらにも乗らないが、`path_env.rs` のシグネチャと呼び手（`main.rs`・`indexing.rs`・`tests/match_cost.rs`・`tests/memory_footprint.rs`・`tests/path_query_cost.rs`・`search/tests/path.rs`）が変わる
- **この経路を通るのは `include_path_env` が真のときだけ**（`main.rs:288`・`indexing.rs:136`。`main.rs` のコメントによれば既定は偽）。既定の利用者には効かないが、真の利用者では受け入れの数字が (i)〜(iii) の選択で動く。

**E. 構築時に測る値をファイルから信じることの被害範囲が値ごとに違う。** `sorted_prefix_len` は誤っても tie-break の順序だけ（`IndexTree::from_parts` の doc と同じ扱いでよいが、`<= n` の検査は要る）。**`any_name_has_path_sep` は偽が書かれていると `skip_name` が名前の照合を飛ばし、結果が黙って欠ける**（`search.rs:159-163`「false のとき…証明として飛ばせる」）。今のコードはこの値を必ず測り、保守側（`true`）で初期化している（`build.rs:348-352`）。検証は全ページに触るので、`contains_path_sep` をそのついでに測り直せばほぼ無料のはず ⚠️（並列検証との相性は未確認）。`file_name_is_lower_name` のフラグも、立つべきでないところで立つと `entry_view` が別の文字列を返す（マスクの中身を信じている現状と同程度の局所的な誤り）。

**F. 検証項目に「深さ < `CHAIN_CAP`」が無い。** 設計 6 の列挙は `parent < i` までで、`IndexTree::from_parts` が見ている深さの上限（`index_tree.rs:507-523`）と `table` 非空が抜けている。深さ 64 以上のチェーンは `walk_to_root` の固定長配列で添字 panic（`panic = "abort"`）になる。`parent < i` は停止性しか与えない。

**G. migemo OFF で kana 節を持つファイルの扱いが書かれていない。** 設計 3 は「migemo を有効にして建てたときだけ持つ」。OFF に切り替えた後の Loaded は kana 付きのファイルを読む。kana を使わない（空として扱う）のか、検証の対象から外すのか（外さないと 30.8 MiB ぶん余計に触る）が未定。`snotra-core/CLAUDE.md` の「kana 2 列は migemo 有効時だけ建つ」との整合も要る。

**H. 所有経路の表現が暗黙。** `Backing` が「マップ、または 8 B 境界の所有バッファ」なら、`SearchEngine::new` / `new_with_migemo`（テスト・ベンチ・`Engine::new`・`replace_entries`）や保存に失敗した Scanned も「v11 のバイト列を組んでから同じ解析を通す」ことになる。⚠️ そう読むのが自然だが、issue は所有経路の組み立て方を書いていない。そうしない（`Col` と `Vec` の 2 表現を持つ）なら読み口の分岐が増える。

**I. 区間の意味が動く。** 設計 8 で kana と `assemble` が `rebuild_and_save` の中（保存の前）へ移ると、`RebuildStats.save` と `scan-log.jsonl` の `save_ms` / `build_ms`（`docs/build-commands.md:295`）の中身が変わる。起動では `engine_build` の仕事が `index_load` 側（検証）へ移る。受け入れは両者の合計なので影響しないが、`LoadOrScanStats` に検証の項目を足す規則（`cache.rs:62-65`）を満たす必要がある。

**J. ⚠️ エンディアン・`cfg(windows)` 外。** `memmap2` は Windows 限定の依存（`snotra-core/Cargo.toml:25-27`）なので、Windows 以外は常に所有バッファへ写す経路になる。リトルエンディアン前提を `cfg(target_endian)` か compile-time assert で固定するのが安全。

**K. ⚠️ 書き手が別プロセスの場合。** マップ中の `index.bin` は `FILE_SHARE_WRITE` を拒むので、別プロセスが `index.bin` を書きのために開くと共有違反になる。この製品の書き手は `save_bytes` の「tmp を書く → remove → rename」なので通る（P0 で確認済み）。設定アプリ（`snotra-settings`）が `index.bin` を開く経路は `index_built_at_in`（読みのみ・std の既定の共有モード）だけと読んだが、`snotra-settings` は今回の検索範囲の外なので確かめていない。

**L. `PathStore.generation`。** 末尾（PATH）の追記を `PathStore` を組んだ後に行う形にすると、doc（`path_store.rs:130-136`）の「構築後に…書き換える口を足すなら、そこで世代も進める」が発火する。追記を材料の段階（`SearchEngine` を組む前）に閉じるなら不要。
