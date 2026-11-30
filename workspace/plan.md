# 計画: issue #1563（索引の列を index.bin のメモリマップで持つ）

調査は `workspace/research.md`、反証は `workspace/adversarial-1563.txt`。

## 目的と受け入れ条件

`index.bin` を、`SearchEngine` のメモリ上の表現そのままの列ファイル（v11）にし、索引の列をそのメモリマップで持つ。kana の 2 列は、migemo を有効にして建てたときだけファイルに持つ。

受け入れ条件（すべてテストか計測で確かめる）:

1. 実運用点（784k 件・migemo 有効）の段階計測で、アイドルの PrivComm が索引の常駐の分（約 70 MiB）下がる。測るのはプロセスの PrivComm で、`tests/memory_footprint.rs` の live ヒープではない
2. `npm run bench:startup`（実プロファイルの複製）の `index_load` と `engine_build` の合計が、113〜162 ms から縮む
3. `tests/match_cost.rs` と `tests/path_query_cost.rs` の実運用点で、全件走査の退行が揺れの幅（同日・交互の A/B）を超えない
4. 検索結果が変わらない: 既存の `snotra-core` のテスト全件と、マップから建てた索引と所有から建てた索引の結果一致テストが緑
5. v10 の凍結バイト列から v11 へ昇格でき、ツリーを `target_path` から作り直さない（#1326）
6. 壊れた v11（オフセットの単調性・範囲・文字境界、UTF-8、`parent`、`aux`、列の長さ、目次の範囲とアラインメント、未知の版）をすべて cache-miss として扱い、panic しない
7. 自プロセスが `index.bin` をマップしている間に、`BinFile::save_bytes` で `index.bin` を置き換えられる。古いマップは古い中身を読み続ける
8. migemo 有効で kana の節を持たない `index.bin` を起動で読んだら、kana の節を足した v11 を書き戻す。起動後の走査しない再構築（`LegacyUpgrade::Skip`）では書かない
9. ローカルの固定ドライブでない場所・マップや検証の失敗では、読んで所有バッファへ写し、同じ解析と検証を通る

## 設計

### 列ファイル（v11）

- ヘッダ: magic `INDX`・版 `11`（u32 LE。`binfmt` の 8 バイトのヘッダと同じ位置）・件数 u64・目次の数 u64・目次（列ごとに offset u64・len u64）
- 列は 8 バイト境界・リトルエンディアン。並び:
  - 表示名のアリーナ（blob・offsets `u32` n+1）
  - `CompactEntry`（`#[repr(C)]`・`parent u32`・`aux u32`・`flags u8`〈bit0 is_folder・bit1 file_name_is_lower_name〉・pad 3）
  - `lower_names`（blob・offsets・present ビット `u64` 語）
  - `lower_file_names`（blob・offsets・present ビット）
  - `char_masks` `u64`・`file_name_char_masks` `u64`
  - kana（blob・offsets・`kana_char_masks` `u64`）— 任意の節。目次の len 0 で「無い」を表す
  - メタの節（postcard・所有で読む）: `config_hash`・`table: Vec<String>`・`sorted_prefix_len: u64`
- **`built_at` は 8 バイトのヘッダの直後に postcard の varint で置き、そのあと 8 バイト境界まで詰める。** `index_built_at_in`（`peek_first_field::<u64>`）は版を問わずヘッダ直後の varint を読み、設定画面（`snotra-settings/src/tabs/index.rs`）が最終構築日時に使う。位置を変えると黙って誤った日時を出す
- **`any_name_has_path_sep` はファイルに持たない。** 全件検証が全ページに触るついでに 3 本の blob から測り直す。ファイルの値を信じると、偽が書かれた壊れたファイルで `skip_name` が照合を飛ばし、結果が黙って欠ける
- 件数・目次はその後に置く（目次の数・offset・len は u64）
- 新しいモジュール `snotra-core/src/indexer/colfile.rs` が、書き出し・目次の解析・全件検証を持つ。書くのは `assemble` 済みの `SearchEngine` の列から

### 列の持ち方

- 新しいモジュール `snotra-core/src/columns.rs`（**実装で変えた点**: 置き場所を `search/` から crate ルートへ移した。`index_tree.rs`・`str_arena.rs` のアリーナも使うので、下位の層に置く）:
  - `Backing`: `Mapped(memmap2::Mmap)` か `Owned { words: Vec<u64>, len }`（8 バイト境界の所有バッファ）
  - `Col<T>`: `Backing` の中を指すポインタと長さ。`Deref<Target = [T]>` は分岐を持たない。**各 `Col` が `Arc<Backing>` を持って記憶を生かす**（実装で変えた点: `SearchEngine` が 1 つ持つ形より、破棄の順序に頼る `SAFETY` が要らない）
  - `SegVec<T>` / `SegStr`（計画の `TailCol` / `StrCol` に当たる）: 本体の `Col` と所有の末尾。読み口は添字 1 本で `i < base_len` で分岐する（P0 で代償が雑音の幅と実測）
  - **アリーナ（`NameArena`・`OptionalStrArena`・`Bits`）は API を変えずに記憶域だけを `SegStr` / `SegVec` へ替える**（実装で変えた点: 読み口の型を別に作らない。本体を持たないアリーナは末尾だけで全要素を持ち、`IndexTree` と v10 の読みは今までどおり動く）
- `SearchEngine` の列は本体と末尾を持つ。`SAFETY`: 本体の要素型は `Pod`（どのバイト列も正当）に限り、文字列の本体は UTF-8 を検証してから包む。マップの中身は共有モードで他の書き手を拒み、自プロセスは tmp→rename でしか書かない
- **`Col` は生ポインタを持つので `Send` / `Sync` の自動導出が外れる。** rayon の並列走査と `PrebuiltIndex` のスレッド間の受け渡しのため、`unsafe impl Send/Sync` を `SAFETY`（読みだけ・中身は不変）とともに置き、`SearchEngine: Send + Sync` をコンパイル時に確かめる関数を置く
- **所有の経路はすべて「v11 のバイト列を組んで同じ解析と検証を通す」1 本にする。** `SearchEngine::new(entries)`（テストと `#[cfg(test)]` の経路）、保存に失敗したとき、マップできない場所。所有とマップで型を分けない
- **リトルエンディアンを前提にする。** `#[cfg(not(target_endian = "little"))]` で `compile_error!`。Windows 以外は `memmap2` が依存に無いので、常に読み写しの経路を通る
- `IndexTree`（走査・保存・PATH の事前フィルタ用）は所有のまま変えない

### ロードと構築

- `load_cache_in` の現行版の分岐: 共有モード（`FILE_SHARE_READ | FILE_SHARE_DELETE`）で開いてマップし、`colfile` で解析と並列の全件検証。落ちたら `None`（cache-miss）。マップできない場所では `fs::read` して `Owned` で同じ処理
- マップの可否の判定は `font_file.rs` の `drive_type_of` / `maps_on` を `pub(crate)` の共有関数へ上げて使う
- `IndexMaterial` は「マップした列（`Prepared`）」か「ツリーとマスク（今の形）」のどちらかを持つ enum にする。`extend_with_path_entries` は前者では PATH の末尾を別に持つ
- `SearchEngine::from_material`: `Prepared` なら列をそのまま受け取り、PATH の末尾だけ所有で建てて付ける（マスク・lower・kana は今の `extend_cached_masks` と `kana_for_cached` の per-entry 導出を通す）。`any_name_has_path_sep` は末尾の分を OR する
- migemo 有効で kana の節が無いときは、今の `kana_for_cached` で所有の kana を建てる（`Backing` とは別の所有の列）
- migemo 無効のときは kana の節を読まず、検証もしない（触らないページは物理にも commit にも載らない）。後で migemo を入れると、走査しない再構築が同じファイルをマップし直し、そのとき検証する（**実装で変えた点**: 検証は migemo に依らず kana の節も含めて全件行う。`parse` は migemo を知らず、節の検証は全件検証の中で並列に走るので額は小さい。読まない列のページは検証のときに 1 度読まれる）
- **全件検証は `IndexTree::from_parts` が確かめている条件をすべて含む**（列の長さ・`parent < i`・`aux` の範囲・**深さ < `CHAIN_CAP`**・**`table` が空でない**）。深さを外すと `walk_to_root` の固定長配列で添字 panic になる。加えてオフセット・UTF-8・文字境界・Bits の語数・`sorted_prefix_len <= n`・kana の長さ
- `PathStore` を組んだ後に PATH の末尾を足すときは、`PathStore::generation` を進める（`PathCursor` が古いチェーンを捨てる契約・#1442）。`PathCursor::normalized` / `append` が `entries[i].parent` と `table` を直に読むので、末尾の分岐をここにも入れる

### 計測の区間

- `LoadOrScanStats` に検証の区間を足す（`cache_read` はマップでは「読み」が消えるので、意味を doc に書き直す）
- `assemble` と kana が保存の側へ移るので、`RebuildStats.save` と `scan-log.jsonl` の `save_ms` / `build_ms` の中身が変わる。`docs/build-commands.md` の `scan-log.jsonl` の読み方の節を直す
- 起動の `index_load` / `engine_build` の配分も変わる。`PERFORMANCE.md` に記録するとき、前後の値を同じ区間として比べない旨を書く

### PATH の事前フィルタ

- `TreeNodes` に `len` を足し、`file_key_into` を `TreeNodes` のデフォルトメソッド（またはジェネリック関数）へ移す。`reject_existing` の `path_into` を既存の `raw_path_into` に替え、`scan_path_env` / `scan_path_dirs` を `&impl TreeNodes` で受ける
- `IndexMaterial` の `tree()` の代わりに、どちらの形でも `TreeNodes` を返す口を置く。マップした材料（ロードでも、走査して保存した後でも）は `PathStore` 相当の列の上で `TreeNodes` を実装するので、所有の `IndexTree` を組み直さない（組み直すと削減とピークが戻る）

### 保存と再構築

- `save_cache_sorted_in` は `derive_columns` の後に `assemble` 相当（`file_name_is_lower_name`・`any_name_has_path_sep`・kana）を行い、`colfile` で書く。返すのは保存したファイルをマップした `Prepared`（保存に失敗したら所有の `Owned` の `Prepared`）
- `rebuild_and_save` / `load_or_scan_with_stats` / `load_cache_with_stats` / `load_cached_material` は `migemo_enabled` を受け取る（kana を書くか、読んだ kana を使うか）
- 起動後の走査しない再構築（`DrainOutcome::Loaded`）は新しいファイルをマップするだけ。走査する再構築（`Scanned`）は保存後のマップを受け取って差し替える

### 昇格

- v10 → v11: 新設の分岐。v10 を今の `IndexCache` で読み、`IndexTree::from_parts` で検証したツリーと潰し済みの派生列から v11 の列を組む（`file_name_is_lower_name` は `SameAsLowerName` から、`any_name_has_path_sep` は 3 本の blob から、`sorted_prefix_len` は `sorted_by_path` なら件数・でなければ 0、kana は migemo 有効なら表示名から）。`target_path` から作り直さない。`LegacyUpgrade::Write` のときだけ書き、`built_at` は持ち越す（`BuiltAt::Carried`）
- v6 以前の旧版: 今の `upgrade_legacy_cache_in` のまま（v11 を書く）
- kana の書き戻し: v11 を読んで「migemo 有効・kana の節が無い」とき、`LegacyUpgrade::Write` なら kana を建てて v11 を書き戻す（同じロックの取り方・`upgrade_save` の計測）。書けたら新しいファイルをマップし直して使う。`Skip` なら書かず、所有の kana で建てる
  - **`Write` を通るのは起動の経路だけである**（今の昇格と同じ）。起動後に migemo を入れた場合は走査しない再構築（`Skip`）が所有の kana で建て、次の起動で書き戻す。これで `LegacyUpgrade` の 2 値のままで済み、corpus テストの入口（`Skip`）も書かない
  - `INDEX_WRITE_LOCK` の doc の「ロード後の書き手」に当たらない（起動の段で、索引ビルドのスレッドはまだ居ない。今の昇格と同じ窓）。doc にこの書き手を足す
- 書き戻しに失敗してもロードは成功させる（今の昇格と同じ）

## 変更するファイル

- `snotra-core/src/indexer/colfile.rs`（新規）— 列ファイルの書き出し・目次の解析・全件検証
- `snotra-core/src/columns.rs`（新規）と `snotra-core/src/columns/tests.rs` — `Backing`・`Col`・`SegVec`・`SegStr`
- `snotra-core/src/indexer/cache.rs` — `INDEX_CACHE_VERSION = 11`、v10 を `IndexCacheV10` として残す、`load_cache_in` の現行版・v10 の分岐、`save_cache_sorted_in`、`rebuild_and_save`・`load_or_scan_with_stats`・`load_cache_with_stats`・`load_cached_material` の引数、kana の書き戻し
- `snotra-core/src/indexer/cache/breakdown.rs` — v11 の内訳と、v10 を数えるチェーン
- `snotra-core/src/indexer/cache/tests.rs` — v11 の golden、v10 の凍結バイト列からの昇格、壊れた v11、マップ中の保存、kana の書き戻し（Write / Skip）
- `snotra-core/src/indexer.rs` — `IndexMaterial` の形、`extend_with_path_entries`、`TreeNodes` を返す口
- `snotra-core/src/indexer/path_env.rs` — `scan_path_env` / `scan_path_dirs` / `reject_existing` を `TreeNodes` で受ける
- `snotra-core/src/index_tree.rs` — `TreeNodes::len`、`file_key_into` の移設、`//!` の「`search` は索引本体としてこれを抱える」を直す（索引はマップした列を持ち、`IndexTree` は建てる側と v10 の読みに残る）
- `snotra-core/src/indexer/columns.rs` — `extend_cached_masks` を PATH の末尾の導出に使えるようにする
- `snotra-core/src/search.rs` — `SearchEngine` のフィールドの型
- `snotra-core/src/search/build.rs` — `from_material`・`new_with_cached_masks`・`assemble`・`new`
- `snotra-core/src/search/path_store.rs` — `PathStore` を列の上に、`CompactEntry` を `#[repr(C)]` とフラグの `u8` に、古い「32 B」の doc を直す
- `snotra-core/src/search/scoring.rs` — 列の読み口
- `snotra-core/src/search/footprint.rs` — 内訳の行（マップとヒープを分けて出す）
- `snotra-core/src/search/tests/build.rs` — マップから建てた索引と所有から建てた索引の一致、PATH の末尾
- `snotra-core/src/str_arena.rs` — `//!` を直す（`LowerNameColumn` / `LowerFileColumn` は v10 を読むためと建てる側の表現になり、索引の列ではなくなる。「線上表現は変わっていない」は v10 の話として残す）
- `snotra-core/src/search/tests/path.rs` — `file_key_into` の移設と、`scan_path_env(material.tree(), ..)` の口の変更に追従
- `snotra-core/src/search/tests/basic.rs`・`snotra-core/src/search/tests/migemo.rs` — `kana_lower_names` の `is_empty` / `len` の読み口に追従
- `snotra-core/src/search/tests/performance.rs` — 「`kana_lower_names` は `NameArena` になり」のコメントを列の型に合わせる
- `snotra-core/src/font_file.rs` — マップの可否の判定を共有関数へ
- `snotra-core/src/engine.rs` — `PrebuiltIndex::from_material` と `Engine::from_material` の受け取り
- `snotra-core/tests/memory_footprint.rs`・`snotra-core/tests/match_cost.rs`・`snotra-core/tests/path_query_cost.rs` — ロードの引数、PATH マージの写し
- `src-tauri/src/main.rs` — 起動のロード（migemo を渡す）と PATH マージ
- `src-tauri/src/indexing.rs` — `build_index_from_material`・drain ループの 2 分岐
- `snotra-core/CLAUDE.md` — モジュール構成（新規 2 ファイル）、IndexCache バージョン変更チェックリストを v11 の形へ、「indexer.rs の索引更新の契機」に kana の書き戻しを足す
- `SPEC.md` — 「通常起動時は」の箇条に「migemo 有効なのに保存済みの索引が kana を持たないときも、ロード時に書き戻す」を足す。§13.2「起動時整合性チェックは軽量」を、`index.bin` は全件を検証する形に直す。`index.bin` をメモリマップで持つ挙動を、フォントの記述と同じ形で書く
- `docs/build-commands.md` — `scan-log.jsonl` の区間の読み方（`save_ms` に `assemble` と kana が入る）
- `src-tauri/src/indexing.rs` のソース文字列のテスト（`rebuild_and_save(` と `load_cached_material(` の出現を数えるもの）を引数の変更に追従させる
- `snotra-core/src/indexer/cache.rs` の doc: `load_cached_material`（「index.bin の中身を変えない」）・`LegacyUpgrade`・`INDEX_WRITE_LOCK`（ロード後の書き手）・`index_built_at_in`・kana を「保存しない」と書く箇所（`search.rs` の `kana_lower_names` の doc、`search/build.rs` の `kana_for_cached` 付近、`index_tree.rs` の kana の記述）
- `PERFORMANCE.md` — 採用の節（P0 と P4 の実測）と、「第二段（mmap ゼロコピー）」の行の撤去
- `docs/architecture.md` — 索引の持ち方（`index.bin` をマップして使う）の 1 文

## 実装の順序

1. P1 形式: `colfile.rs` と `columns.rs` を単体で（書き出し→解析→検証の往復、壊れた入力）
2. P2 索引: `SearchEngine` を列の型へ移す。`new(entries)` も同じ経路を通す。既存テスト全件と A/B
3. P3 ロード・保存・昇格・再構築・PATH の事前フィルタ・kana の書き戻し
4. P4 呼び出し元（`src-tauri`）、計測、文書

## 不変条件と異常系

- 並列の列の長さは全列で一致する（検証で落とす。`debug_assert!` も残す）
- `&str` として読むのは検証を通った blob だけ。`bool` をファイルから直接読まない
- `parent < i` または `NO_PARENT`、`aux < table.len()`、フラグは 2 ビットだけ
- `index.bin` を書く経路はすべて `with_index_write_lock` を通る
- 起動後（`Skip`）に `index.bin` を書くのは走査だけ
- 保存の失敗はロードと構築を失敗させない（所有で続ける・`saved = false`）
- マップの解除は `complete_index_drain` のロックの中で起きる。所要を P4 で測る
- 旧版の Snotra へ戻すと版不一致で全走査（約 38 秒）。受け入れる（SPEC の「索引の形式を上げた版への更新」の範囲）

## テスト方針と検証コマンド

- 往復: 所有で建てた `SearchEngine` → v11 → マップして建てた `SearchEngine` で、列のバイト一致と、代表クエリ群の検索結果の一致
- 壊れた v11: オフセット・UTF-8・文字境界・`parent`・`aux`・深さ（`CHAIN_CAP`）・`table` が空・列の長さ・Bits の語数・`sorted_prefix_len > n`・kana の長さ・目次の範囲とアラインメント・版の各 1 件をバイト列で作り、`load_cache_in` が `None` を返し panic しないこと
- v10 の凍結バイト列（いまの `index_cache_on_disk_format_is_stable` が固定している定数を、変更前に `GOLDEN_V10` として凍結する）から `load_cache_in(.., Write)` で読み、v11 が書かれ、`version` が 10 と報告されること。**突き合わせる相手は golden の fixture の原文（`AppEntry` の名前とフルパス）であり、「v10 を読んで組み直した結果」ではない**（不動点を避ける・`/persistence-check`「Step 3」）
- v11 の golden bytes を、kana の節を持つ版と持たない版の 2 つで固定する（任意の節の符号化が動いたら落ちる）
- 旧版の Snotra（v10）が v11 を読んだときは版不一致で cache-miss になる（既存の `VersionMismatch` の分岐・`actual > INDEX_CACHE_VERSION`）。v11 側のテストは要らないが、`PERFORMANCE.md` と issue の注意に書いた
- マップ中の保存: マップを保持したまま `save_cache_sorted_in` を呼び、`saved == true`、古いマップの中身が不変、新しいファイルが v11（`#[cfg(windows)]`）
- 共有モード: マップ中の `index.bin` を他のハンドルが書き込みで開けないこと（`#[cfg(windows)]`）
- `index_built_at_in` が v11 の `built_at` を読めること（設定画面の最終構築日時）
- kana の有無 × migemo の ON/OFF の 4 通りで、結果が所有で建てた索引と一致すること
- 空の索引（件数 0・長さ 0 の列）を書いて読めること
- 並列検証の塊の大きさの定数を跨ぐ fixture で、壊れた要素が塊の境界の両側で検出されること
- `SearchEngine: Send + Sync` をコンパイル時に確かめる
- kana の書き戻し: migemo 有効・kana の節なしの v11 を `Write` で読むと書かれ、`Skip` では書かれない
- PATH の末尾: マップした本体＋末尾の索引と、全件を所有で建てた索引の検索結果が一致（`path_merge_after_cache_miss_agrees_with_deriving_over_the_extended_tree` を v11 で通す）
- 実行するコマンドは `docs/build-commands.md`「変更後の検証チェックリスト」の該当カテゴリと、`cargo test --release -p snotra-core --test match_cost -- --ignored --nocapture --test-threads=1`・`cargo test --release -p snotra-core --test path_query_cost at_operating_point -- --ignored --nocapture --test-threads=1`・`npm run bench:startup`
- 変異注入（`/implement` の委譲先が行う）: 検証の各条件を 1 つずつ外す、kana の書き戻しを `Skip` でも書く、PATH の末尾の OR を外す、`file_name_is_lower_name` のビットを落とす

## SPEC.md・関連文書の更新

- `SPEC.md`: 上の 1 項目（kana の書き戻し）。形式の版は SPEC に書かれていない
- `snotra-core/CLAUDE.md`・`PERFORMANCE.md`・`docs/architecture.md`: 上の「変更するファイル」のとおり

## 新しく導入する用語

- 「列ファイル」（v11 の `index.bin` の形）— 判定 (A)（標準の語で言える: 列指向のファイル）。初出で「（列ごとに固定幅で並べたファイル）」と添える
- 「PATH の末尾」— 既存の「PATH エントリ」と「末尾に足す」の組み合わせで、新しい語ではない

## 作業項目

### P1 形式

- [x] `colfile.rs`: ヘッダ・目次・8 バイト境界の書き出し
- [x] `colfile.rs`: 目次の解析（範囲・アラインメント・版）
- [x] `colfile.rs`: `built_at` をヘッダ直後の varint に置き、`index_built_at_in` が v11 を読めることを確かめる
- [x] `colfile.rs`: 並列の全件検証（`from_parts` の条件すべて＋オフセット・UTF-8・Bits・kana）と、`any_name_has_path_sep` の測り直し
- [x] `columns.rs`: `unsafe impl Send/Sync` とコンパイル時の確認、リトルエンディアンの `compile_error!`
- [x] `columns.rs`: `Backing`・`Col`・`SegVec`・`SegStr` と `SAFETY`
- [x] マップの可否の判定を `font_file.rs` から共有関数へ上げる
- [x] 往復と壊れた入力の単体テスト

### P2 索引

- [x] `CompactEntry` を `#[repr(C)]`・`u8` フラグへ、`PathStore` を列の上へ
- [x] `SearchEngine` の列の型を替え、`scoring.rs`・`entry_view` の読み口を直す
- [x] `SearchEngine::new` を書き出し→`Owned` の経路へ（`new_with_migemo` と `from_material` の出口で `into_column_file_form`）
- [x] `footprint.rs` の内訳
- [x] 既存の `snotra-core` テスト全件を緑に保つ
- [x] `match_cost`・`path_query_cost` の A/B（P2 の前後・同日・交互）（結果: digest は全 128 行で一致。match_cost は揺れの幅に収まる。**パスクエリの全件走査は 1〜3% 遅く、揺れの幅を超える**——受け入れ条件 3 を厳密には満たさない。PERFORMANCE.md と PR 本文に残す）

### P3 ロード・保存・昇格

- [x] `TreeNodes::len` と `file_key_into` の移設、`path_env.rs` を `TreeNodes` で受ける
- [x] `IndexMaterial` の形と `extend_with_path_entries`
- [x] `from_material` の PATH の末尾（`PathStore::generation` を進める、`PathCursor` の末尾の分岐）
- [x] 検証の区間を `LoadOrScanStats` に足し、`cache_read` の doc を直す（**実装で変えた点**: 項目は足さなかった。検証は `cache_load` の内側で起き、`cache_load − cache_read` が解析と全件検証になる。`cache_read` の doc に、v11 ではマップを張る時間でありページは後で読まれることと、前後の値を比べないことを書いた。`cache_read` の読み手は計測コード（`tests/memory_footprint.rs`）だけである——grep で確かめた）
- [x] `save_cache_sorted_in` を v11 へ、保存後のマップを返す
- [x] `load_cache_in` の現行版の分岐（マップ・読み写し）
- [x] v10 → v11 の昇格の分岐
- [x] kana の書き戻し（`Write` だけ）
- [x] ロード・保存の入口に `migemo_enabled` を通す
- [x] 変更の前に、いまの golden の定数を `GOLDEN_V10` として凍結する（既に `GOLDEN_V10` として在った。版の参照を `INDEX_V10` へ移した）
- [x] `INDEX_WIRE_SINCE`（「現行の線上表現で書かれた旧版も同じ構造体で読む」）を見直す。v11 は線上表現が変わるので、v10 は `IndexCacheV10` で読む旧版になる。定数と doc、`breakdown.rs` のチェーンを直す
- [x] `breakdown.rs` のチェーン
- [x] テスト: golden・v10 凍結・壊れた v11・マップ中の保存・kana の書き戻し・PATH の末尾

### P4 呼び出し元・計測・文書

- [x] `src-tauri/src/main.rs`・`src-tauri/src/indexing.rs`
- [x] `tests/memory_footprint.rs`・`tests/match_cost.rs`・`tests/path_query_cost.rs` の PATH マージの写しとロードの引数
- [x] 実プロファイルの複製で、段階計測（PrivComm）・`bench:startup`・マップ解除の所要を測る
- [x] `PERFORMANCE.md`・`snotra-core/CLAUDE.md`（「IndexCache バージョン変更チェックリスト」を列ファイルの形へ書き直す・「index.bin 書き込みの排他」・「indexer.rs の索引更新の契機」）・`SPEC.md`・`docs/architecture.md`・`docs/build-commands.md`
- [x] `indexing.rs` のソース文字列のテストと、`cache.rs`・`search.rs`・`search/build.rs`・`index_tree.rs` の偽になる doc を直す
- [x] （計画外・速度改善）PATH の照合（`reject_existing`）を塊ごとに並列にする。塊をまたぐテストと、併合の変異が検出されることを確かめた（path_merge 33〜36 → 17 ms）
- [x] （計画外・速度改善）起動で PATH の列挙を索引のロードと並行させる（`enumerate_path_env` と `IndexMaterial::reject_path_candidates` に分ける。path_merge 17 → 13〜14 ms・post_main 59〜64 → 37〜40 ms）
- [x] （計画外・/dry-check の [置換]）kana の 1 件の導出を `entry_kana` に一本化する
- [x] （計画外・試して取り下げ）名前の読みの高速路。パスクエリの退行が縮まなかった（PERFORMANCE.md に記録）
- 検証とレビューのラウンド 1: アンカー `29855017`・verify:tree green（A・C・E・F）・委譲の所見 High 3 / Medium 7 / Low 5・変異 35 件中 生存 13（穴 8・等価かその可能性 5）。挙動を変える所見は M7b（Low・PATH の末尾のフラグ。製品の PATH エントリは表示名が file_stem で該当しない）を除いて直した（H1・H2・M-a〜M-d のテストを足し、M19・M5・M30 が assert で落ちることを主が確かめた。H3 は用語集へ。M-e・M-g・L-a・L-b・L-d を直した。M-f は計画の逸脱として記録）。L-c（書き出しの列の並びの写し）は挙動を変えないので直さない。⚠️ の NTFS 以外での置き換えと、再構築の一時のピークは測っていない（PERFORMANCE.md と PR 本文へ）
- 検証とレビューのラウンド 2: アンカー `fb7c0d8d`・verify:tree green（A・C・E・F）・ラウンド 1 の所見は M7b を除き assert で落ちる形になった（M1・M2・M3・M4b・M5・M19・M30 を委譲が当て直した）・新しい所見は Low 4 件（PATH の末尾の区切りの 2 項の片方ずつ〈M40・M41・製品の入力ではほぼ等価〉、失敗メッセージの文言、12 B の assert が代理であること、この記録の文）。いずれも挙動を変えないので直さない（記録の文だけ直した）。変異 12 件中 生存 3（M7b・M40・M41）
- 軸の違うレビュー（`/code-review high feat/index-bin-mmap`・立った条件: 安全機構・回復機構を足した）: 所見 6 件・直した 4 件・残した 2 件。直した: (1) 開いたままのファイルを置き換えられないボリューム（FAT・exFAT）でマップすると保存が毎回通らない——NTFS の上で非 POSIX の削除・置換をマップ中のファイルへ直に当てて、どちらも ERROR_ACCESS_DENIED を確かめ、`Backing::open` がそのボリュームではマップしないようにした（`replaces_while_open`。足した 2 テストは変異で赤になることを確かめた） (2) 外した索引の解除が engine のロックの中で走る——`RetiredIndex` を返してロックの外で drop (5) ファイルから読む `sorted_prefix_len` を整列まで検証しない——整列の検証は全件のパスを組む費用が起動に乗るので採らず、doc を事実に合わせた (4) テストの 12 のリテラルを型の大きさへ。残した: (3) v10 を Skip で読んだときの一時的な所有の二重（起動の Write で v11 へ昇格するので、到達するのは昇格に失敗した構成だけ）、(6) migemo 無効でも kana の節を検証する（計画の逸脱 M-f として記録済み）
- 検証とレビューのラウンド 3: アンカー `3ace3d99`・verify:tree green（A・C・E・F）・委譲の所見 Low 3 / ⚠️ 3・変異 8 件中 生存 3（M7b・M40・M41。r2 と同じ）。足したテスト 3 本は変異の assert で赤。挙動を変える所見は Low 1（本番の呼び手を失った `apply_prebuilt_index` が pub のままで、ロックの中で解く差し替えを再び呼べる）だけで、`#[cfg(test)]` へ下げた。Low 2・3 と ⚠️（`let _ =` は must_use で止まらない・ロックの外の drop の順序に検知器が無い・POSIX 判定のテストは NTFS 以外で空振り）は挙動を変えないか、検知器を足しても守れない形なので残した
- [ ] `docs/build-commands.md`「変更後の検証チェックリスト」の該当カテゴリをすべて実行

## 未確定（実装前に潰す）

- [x] （裁定）kana の列も `index.bin` に入れるか — 会話で問い「kana の列も index.bin に入れますか？」、回答「kana も入れる」
- [x] （裁定）kana の節の書き戻しの契機 — 会話で問い「kana の節を書き戻す契機は、旧版の昇格と同じ扱いでよいですか？」、回答「昇格と同じ扱いでよい」
- [x] マップ中の `index.bin` を `save_bytes` の手順で置き換えられるか — P0 スパイク（Rust の `fs::remove_file` → `fs::rename`、rename だけも）で成功。.NET の上書き `File.Move` は失敗したが、製品は Rust の API を通る。製品の経路を通すテストを受け入れ条件 7 に置いた
- [x] PATH の末尾を分けた読み口の代償 — P0 で本体だけと差が雑音の幅（2 巡・交互 30 回）。製品の A/B は P2 の作業項目
- [x] 全件検証の所要 — P0 で並列 p50 5.0 ms（784k 件・温かい）
- [x] v11 に要る値を v10 から導けるか — 敵対的調査の命題 5 で壊せず（導出は「昇格」の節）
- [x] `index.bin` の置き場所（Roaming）— この issue では変えない。issue 本文の「別に扱うもの」

## /persistence-check の結果

- 版の判定: 形式が変わる（postcard → 列ファイル）ので `INDEX_CACHE_VERSION` を 11 へ上げる。v10 は `IndexCacheV10` として残し、`load_cache_in` のフォールバックチェーンに分岐を足す（`indexer/cache.rs` の `load_cache_in`・旧版の分岐の並び）
- 後方互換: いまの v10 の golden（`indexer/cache/tests.rs` の `index_cache_on_disk_format_is_stable`）を変更前に凍結し、そこから昇格するテストを置く。期待値は fixture の原文と突き合わせ、組み直しの結果と比べない（反映済み）。v6 の凍結（`index_tree_raw_matches_frozen_v6_specimen`）は残す
- データの保全: `index.bin` は走査から作り直せる派生データで、学習データを持たない。壊れた v11 は `None`（cache-miss）で、兄弟の分岐（v10 の `from_parts` が落ちたとき）と同じ扱い。保存の失敗はロードを失敗させない（今の昇格と同じ）
- 意味の変更: 列の意味（潰しの `None` は表示名と同一、など）は v10 と同じ。v11 で新しく持つ値（`sorted_prefix_len` の件数・`any_name_has_path_sep`・フラグ）は、v10 では構築時に測っていた値で、昇格の節の導出で一致する
- 結論: 反映した 3 点（`GOLDEN_V10` の凍結・原文との突き合わせ・`INDEX_WIRE_SINCE` の見直し）を入れたうえで、版の判定・後方互換・データ保全は満たす

## plan-review 結果

- リスク: 高（永続形式・複数モジュール間のインターフェース）
- レビュー方式: 独立導出 1 体（issue の WHAT だけを渡した。委譲先は `workspace/` を見ていないと報告。成果物は `workspace/plan-review-indep-derive.md`）
- エージェント数: 1

### 要対処（反映済み・根拠は主が再照合）

- `built_at` の位置 — 計画の修正 — `cache.rs` の `index_built_at_in` が `peek_first_field::<u64>` でヘッダ直後の varint を読み、`snotra-settings/src/tabs/index.rs` が使う（grep で確認）
- 検証に深さ < `CHAIN_CAP` と `table` 非空 — 計画の修正 — `index_tree.rs` の `CHAIN_CAP` と `walk_to_root` の配列、`from_parts` の doc の帰結
- `any_name_has_path_sep` をファイルから信じない — 計画の修正（検証で測り直す）
- `Send` / `Sync` — 計画の修正 — 生ポインタで自動導出が外れる
- `PathStore::generation` と `PathCursor` の直読み — 計画の修正 — `search/path_store.rs` の `generation` の doc（#1442）
- 区間の意味の変化・`docs/build-commands.md` — 計画の修正
- 偽になる doc（`load_cached_material`・`LegacyUpgrade`・`INDEX_WRITE_LOCK`・kana を保存しない記述・`indexing.rs` のソース文字列のテスト）と `SPEC.md` §13.2 — 変更するファイルへ追加
- v10 の昇格は既存の旧版の分岐に載らない — 既に計画にあった（新設の分岐）

### 軽微

- kana の書き戻しが `Skip`（走査しない再構築）で要るのでは、という指摘 — 計画では書き戻しを起動の `Write` に限る（旧版の昇格と同じ扱いの裁定どおり）。起動後に migemo を入れたら次の起動で書き戻す、と計画に明記した
- migemo 無効で kana の節を持つファイル — 読まず検証もしない、と明記した
- `snotra-settings` が `index.bin` を書くか — `snotra-settings/src` の grep で読み（`index_built_at_in`）だけ

### 未検証

- なし

### 判断

- 実装着手: 人間の承認待ち（永続形式の変更・裁定 2 件・`SPEC.md` の変更）

## セルフレビュー

- リスク: 高
- plan-review: 独立レビュー1体（独立導出）
- エージェント数: 2（敵対的調査 1・独立導出 1）
- 要対処: 8 件をすべて計画へ反映（上の「plan-review 結果」）
- 未検証: なし
- check スキル: /persistence-check
- 散文の全件列挙: 語 8 / 総件数 347 行 / ★未掲載 15（計画へ足した 5。残り 10 は postcard を使う別の形式・凍結した設計メモ・汎用のスキル・版の数字を読むだけのテストで、変更で偽にならない） / ☆行未掲載 0（計画へ足した 0）

## 承認

- [x] 承認済み — 2026-11-30 / 問い: "workspace/plan.md の計画（issue #1563）を承認しますか？" / 回答: "承認して実装へ"
