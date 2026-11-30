# 調査: issue #1563（索引の列を index.bin のメモリマップで持つ）

## issue の要約

- 実運用点（784,020 件・`index.bin` v10 28.14 MiB・migemo 有効・`include_path_env = true`）で、アイドルの PrivComm 84.9〜88.6 MiB のうち索引の常駐が 77.35 MiB。起動の `index_load` 39〜52 ms・`engine_build` 74〜110 ms
- `index.bin` を「メモリ上の表現そのままの列ファイル」（v11）にし、`SearchEngine` の列をメモリマップで持つ。kana の 2 列も migemo 有効で建てたときはファイルに持つ
- P0 スパイク（製品コード外）で実測済み: マップ＋並列の全件検証 p50 5.0 ms、commit 増分 +0.15〜0.29 MiB、全件走査はマップとヒープで同等、本体＋末尾 252 件の読み口に代償なし、マップ中の `index.bin` を tmp→remove→rename で置き換えられる（NTFS）
- 決定済み（会話で裁定）: kana を入れる／kana の節の書き戻しは旧版の昇格と同じ扱い

## 関連するファイル・モジュール・関数

### 永続形式（snotra-core/src/indexer/cache.rs ほか）

- `INDEX_CACHE_VERSION = 10`・`INDEX_MAGIC = *b"INDX"`・`INDEX_WIRE_SINCE = 7`（`cache.rs:41-58`）
- `struct IndexCache<'a>`（`cache.rs:165`）: postcard。フィールド順は `built_at, names(NameArena), is_folder, parent, aux, table, sorted_by_path(bool), config_hash, char_masks, file_name_char_masks, lower_names(LowerNameColumn), lower_file_names(LowerFileColumn)`
- 旧版: `IndexCacheV6/V5/V4/V3/V2`（`cache.rs:214-284`）。v7〜v9 は読まない（cache-miss）
- `load_cache_in(dir, config_hash, LegacyUpgrade)`（`cache.rs:1083`）: 現行版は `IndexTree::from_parts` で検証→`IndexMaterial::from_untrusted`。旧版は `upgrade_legacy_cache_in`（`cache.rs:979`）で `target_path` から derive し直して現行版を書く（`Write` のときだけ）
- `LegacyUpgrade::{Write, Skip}`（`cache.rs:956`）: `Skip` は corpus テストの入口と、起動後の走査しない再構築（`load_cached_material`）。「起動の後に index.bin を書くのは走査だけ」（`load_cached_material` の doc・`cache.rs:810-826`）
- 保存: `save_cache_sorted_in`（`cache.rs:778`）→ `derive_columns` → `BinFile::save`。`rebuild_and_save`（`cache.rs:849`）と cache-miss の `load_or_scan_with_stats_in`（`cache.rs:495`）が `with_index_write_lock`（`cache.rs:1294`）の内側で呼ぶ
- `BinFile::save_bytes`（`binfmt.rs:97`）: `.bin.tmp` へ write → `remove_file` → `rename`
- golden: `index_cache_on_disk_format_is_stable`（`indexer/cache/tests.rs`）。内訳: `cache_byte_breakdown_in`（`indexer/cache/breakdown.rs`）
- 線上表現の検知器: `arena_wire_format_is_identical_to_vec_of_string`（`index_tree.rs`）・`lower_name_column_wire_format_is_identical_to_vec_of_option_string`・`lower_file_column_wire_format_is_identical_to_vec_of_lower_file_name`（`str_arena.rs`）

### 材料と索引（snotra-core/src/indexer.rs・index_tree.rs・search/）

- `IndexMaterial { tree: IndexTree, masks: Option<CachedMasks> }`（`indexer.rs:56`）。`extend_with_path_entries`（`indexer.rs:105`）がマスクとツリーを対で伸ばす
- `IndexTree`（`index_tree.rs:418`）: `names: NameArena, is_folder, parent, aux, table: Vec<String>, sorted_prefix_len`。`extend_with_roots`（`index_tree.rs:747`）は PATH エントリを根（`parent = NO_PARENT`・`aux` は `table` のフルパス）として末尾へ足し、`sorted_prefix_len` に触れない
- `trait TreeNodes`（`index_tree.rs:313`）: `parent_of / aux_of / name_of / table_str`。実装は `IndexTree`（`index_tree.rs:445`）と `PathStore`（`search/path_store.rs:373`）
- `IndexTree::file_key_into`（`index_tree.rs:804`）: PATH の事前フィルタが使う。`scan_path_env(existing: &IndexTree, ..)`（`indexer/path_env.rs:269`）
- `NameArena { blob: String, offsets: Vec<u32> }`（`index_tree.rs:82`）。`LowerNameColumn`（`str_arena.rs:313`）・`LowerFileColumn`（`str_arena.rs:472`）・`OptionalStrArena`（`str_arena.rs:127`）
- `SearchEngine`（`search.rs:116`）: `entries: PathStore, lower_names, lower_file_names, char_masks: Vec<u64>, file_name_char_masks: Vec<u64>, kana_lower_names: NameArena, kana_char_masks: Vec<u64>, any_name_has_path_sep: bool, incremental_cache`
- `PathStore` と `CompactEntry`（`search/path_store.rs:73`）: `parent: u32, aux: u32, is_folder: bool, file_name_is_lower_name: bool`（12 B）。`PathStore::adopt(tree)` がツリーの列から組み替える
- 構築: `SearchEngine::from_material`（`search/build.rs:406`）→ `new_with_cached_masks`（`search/build.rs:462`。kana を `KANA_CHUNK` 単位で並列に建てる）→ `assemble`（`search/build.rs:209`。`file_name_is_lower_name` を `LowerFileSlot::SameAsLowerName` から立てる）
- 走査の読み口: `search/scoring.rs:403-471`（`self.entries.get(i)`・`self.char_masks[i]`・`self.kana_char_masks[i]`）、`search.rs:384`・`search.rs:475`（`(0..len).into_par_iter()`）
- 計測: `search/footprint.rs`（`footprint_rows`）・`tests/memory_footprint.rs`・`tests/match_cost.rs`・`tests/path_query_cost.rs`

### 呼び出し元（src-tauri）

- 起動: `main.rs:287-291` で `scan_path_env(material.tree(), ..)` → `material.extend_with_path_entries`、`main.rs:318` で `Engine::from_material`
- 再構築: `indexing.rs` の drain ループ。走査しない分岐は `load_cached_material` → `build_index_from_material` → `complete_index_drain(.., DrainOutcome::Loaded)`。走査する分岐は `rebuild_and_save` → `build_index_from_material` → `complete_index_drain(.., Scanned)`。`build_index_from_material`（`indexing.rs:133`）が PATH マージと `PrebuiltIndex::from_material` を行う
- 検索: `search_worker.rs:58` で `state.engine.lock()` を握ったまま `engine.search`。差し替え（`complete_index_drain`）も同じロックの内側

### メモリマップの前例

- `font_file.rs` の `map_font_file`: `OpenOptions::share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)` で開いて `memmap2::Mmap::map`。ローカル固定ドライブでない・クラウドのプレースホルダ・長さ 0 は読んで写す。`memmap2 = "0.9"` は `snotra-core/Cargo.toml` に既にある

## 再利用できる既存のパターン

- 共有モードと `SAFETY` の論証、マップできないときの「読んで写す」分岐: `font_file.rs`
- 「線上表現は不変、メモリ上の型だけ替える」検知器の形: `*_wire_format_is_identical_to_*`（v10 を読む経路のために残す）
- 旧版を読んで現行版へ書き戻す分岐: `upgrade_legacy_cache_in` / `finish_legacy_read`
- ツリーの辿り方を 1 つに保つ trait: `TreeNodes`（`PathStore` も実装済み）。`file_key_into` を `TreeNodes` 上へ移せば、PATH の事前フィルタがマップした列でも動く
- kana の並列構築: `new_with_cached_masks` の `kana_for_cached`（`KANA_CHUNK` と `NameArena::from_chunks`）

## 技術的な制約

- **版を上げる**: `snotra-core/CLAUDE.md`「IndexCache バージョン変更チェックリスト」の全項目。とくに 8（直前の版 v10 を受け取る側を数え直す: `cache_byte_breakdown_in` のチェーン・`load_cache_in_reports_the_version_it_actually_read`・v10 の凍結バイト列を `load_cache_in` 経由で読むテスト）と 9（golden）
- **v10 からの昇格でツリーを `target_path` から作り直さない**（#1326・`snotra-core/CLAUDE.md`「indexer.rs の索引更新の契機」）。v10 はツリーと潰し済みの派生列を持つので、そこから v11 を組める
- **起動の後に `index.bin` を書くのは走査だけ**（`load_cached_material` の doc）。kana の節の書き戻しは「旧版の昇格と同じ扱い」＝ `LegacyUpgrade::Write` の起動経路でだけ行い、起動後の再構築（`Skip`）では書かない
- **`index.bin` を書く経路は `with_index_write_lock` を通る**（`snotra-core/CLAUDE.md`「index.bin 書き込みの排他」）
- **並列の列は添字で対応する**。列を足す・型を替えるときは `EntryView`・`entry_view()`・`assemble()` の `debug_assert!` を同時に触る（`snotra-core/CLAUDE.md`「実装前チェック」）
- **kana の 2 列は migemo 有効時だけ建つ**。`is_empty()` ガードを通す（同上）
- **マップした `&[T]` / `&str` の健全性**: 他の書き手を共有モードで拒み、自プロセスの書き手は tmp→rename だけ。全件を検証してから `&str` として読む（検証しないと未定義動作）
- **`bool` をファイルから直接読まない**（不正なバイトで未定義動作）。フラグは `u8`
- **アラインメント**: 列を 8 バイト境界に置く。マップの先頭はページ境界
- テストから実 `%APPDATA%\Snotra` に触れない（`snotra-core/CLAUDE.md`「開発ルール」）。`load_cache_in` 系は dir 注入
- `rust-toolchain.toml` は rustc 1.100.1

## 敵対的調査の反映（`workspace/adversarial-1563.txt`）

採るのは所見であって、添えられた機序ではない。機序は一次資料で裁定した。

| 所見 | 採否 | 反映 |
|---|---|---|
| 実データ一致（784,020 件・v10・migemo 有効・`include_path_env = true`・起動区間の和） | 採る（壊せず） | 前提はそのまま |
| `tests/memory_footprint.rs` は cache-hit の分岐の、計数アロケータの live ヒープしか測らない。マップは見えず、PATH 末尾も含まない | 採る | 受け入れの「commit が下がる」はプロセスの PrivComm で測る（段階計測）。`memory_footprint` はマップ後に「ヒープに残るもの」を測る道具として使い、77.35 MiB と比べない |
| PATH マージの手順は `main.rs`・`indexing.rs::build_index_from_material` と、`tests/match_cost.rs`・`tests/path_query_cost.rs` の写しの計 4 か所 | 採る | 4 か所を同じ変更で直す（`grep -rn extend_with_path_entries` で確認） |
| 命題 1（書き手はすべて書き込みロックの内側・起動後に書くのは走査だけ） | 壊せず（限定 2 つ） | ロックはプロセス内のみ。昇格の読みはロックの外で、起動順序だけが閉じている。kana の書き戻しも同じ窓を持つ——昇格と同じ場所（起動の load 経路）に置くので、窓の性質は変わらない |
| 命題 2（PATH は保存の後にだけ足す） | 壊せず | `index.bin` の根 157 件は PATH 由来ではない。「根＝PATH」と読まない |
| 命題 3（列をロックの外へ持ち出す読み手は無い） | 壊せず | 旧 `SearchEngine` の破棄（マップの解除）が `complete_index_drain` のロックの中で起きる。解除の所要を P3 で測る |
| 命題 4（PATH の事前フィルタは `TreeNodes` の 4 メソッドだけで読む） | **壊れた** | `reject_existing` は `existing: &IndexTree` の `len()` と `path_into` も呼ぶ。`scan_path_env` を `TreeNodes` 上へ移すには、`len` を trait へ足し、`path_into` を既存のジェネリックな `raw_path_into` へ替える |
| 命題 5（v11 に要る値は v10 から導ける） | 壊せず | `file_name_is_lower_name` は `SameAsLowerName` から、`any_name_has_path_sep` は 3 本の blob から、`sorted_prefix_len` は `sorted_by_path` なら件数・でなければ 0、kana は表示名から |
| 「`upgrade_legacy_cache_in` / `finish_legacy_read` を流用できる」 | **壊れた** | 両者は `Vec<AppEntry>` 前提で `derive_columns` を再導出する。v10→v11 はツリーと派生列を直に読む昇格の分岐を新設する。流用するのは `Write`/`Skip` の区別・ロックの取り方・`version` の規約・`upgrade_save` の計測だけ |
| `any_name_has_path_sep` は「lower 列を全件測る」 | **壊れた** | 実装（`search/build.rs` の `assemble` 付近）は表示名の blob を含む 3 本を測る。v11 の昇格でも同じ 3 本から求める |
| 行番号のずれ（`build_index_from_material` は `indexing.rs:130`、並列走査は `search.rs:384`・`search.rs:476`） | 採る | 計画ではシンボル名で指す |
| `CompactEntry` の doc に古い「32 B」の記述 | 採る | 列の型を替えるときに同じ doc を直す |
| ⚠️ マップ中のファイルへの上書き rename は .NET の `File.Move`（overwrite）では Access denied | 採る（機序は裁定済み） | P0 では Rust の `fs::rename` で上書きも成功した。`save_bytes` は remove → rename で、remove が失敗すると rename も失敗し `saved = false` になる。製品の `BinFile::save_bytes` を通して「マップ中に保存できる」ことをテストで固定し、失敗時は ledger の `cache_in_sync = false`（次の走査しない再構築が読まない）で安全側に倒れることを確かめる |
| ⚠️ `Vec<bool>`（`IndexTree`）と `bool`（`CompactEntry`）が現にある | 採る | ファイル上は `u8`。メモリ上の `IndexTree` は所有のまま変えない |
| ⚠️ フォルダリダイレクトでは「読んで写す」に落ちて削減が出ない。`font_file.rs` の判定は private | 採る | 判定（`drive_type_of` / `maps_on`）を `snotra-core` の中で共有できる位置へ上げる（同じ crate なので `pub(crate)`） |
| `scan-log.jsonl` の件数は古い | 採る | 母集団の根拠に使わない |

## 未解決の疑問

1. `SearchEngine::new(entries)`（テスト・`PrebuiltIndex` の `#[cfg(test)]` 経路）は所有の `Backing` で建てるが、列の型を `Col<T>` に統一するとき所有バッファのアラインメントをどう保つか（`Vec<u64>` を土台にする案）
2. （解消）`any_name_has_path_sep` は表示名・lower・lower_file の 3 本の blob から求める。v11 のメタに持たせ、PATH の末尾の分は読み込み時に OR する
3. （解消）`sorted_prefix_len` は保存側が常に PATH マージ前のツリーを書くので、件数か 0 になる。v11 は件数で持つ
4. `cache_byte_breakdown_in` と `footprint_rows` は v11 の列をどう数えるか（計測コードの改修範囲）
5. 冷えた起動（ディスクから読む）で、全件検証が全ページを読む所要
6. `index.bin` は Roaming の `%APPDATA%`。77 MiB を置いたままでよいか（issue では別に扱う）
7. ローカル固定ドライブ以外（フォルダリダイレクト）での読み写しの分岐の検出方法（`font_file.rs` の判定を共有できるか）
