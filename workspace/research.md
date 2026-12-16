# 調査: #1640 派生の列の意味だけを変える版上げで、旧版の列ファイルから導き直して昇格させる

## issue の要約

- 照合の規則を直すたびに `index.bin` の版を上げ、旧版を cache-miss（全走査）にしてきた。#1638 で、列ファイルから派生の列を 1 件ずつ導き直す形（S）が全走査の 1/19〜1/40 の時間・約 14 MiB（migemo 有効で約 62 MiB）のピークで済むと測った（`PERFORMANCE.md`「列ファイルから派生の列を導き直す費用（#1638・2026-12-10 計測・GPDWINMini）」）。
- やること: (1) 規則の射程を直す（#1641 で済み）、(2) 旧版の分岐に導き直しの経路を置き、導き直してよい旧版の条件と、その宣言の場所を決める、(3) #1638 の計測の足場を撤去する。
- 12/10 の裁定コメント: 経路は「次に派生の列の意味を変える版上げの PR」で作る（延期）。その PR で偽になる写しを列挙している（SPEC の索引の中身の行・`cache.rs` の `//!`・`upgrade_legacy_cache_in` と `BuiltAt` の doc・`v11.rs` の `frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten`・persistence-check・計測の足場）。追記: `write_back_engine_in` の doc に列ファイルの旧版の書き戻しを書き足す。
- 12/13 のスレッドで Fine は「次の版上げまで待つ」を選んだ。2026-12-16 に Fine が「#1640 行ってみよう」と着手を指示した。形は別途カードで問うている（おすすめ: 一般化して v11 も通す）。

## 現状（2026-12-16 の `origin/main` 0bf45aa）

- 現行版は v13（`INDEX_CACHE_VERSION`・`snotra-core/src/indexer/cache.rs`）。v0.22.0 が v13、v0.21.0 が v12、v0.20.0 が v10 を出荷した（タグの `cache.rs` で確認）。v11 はどのリリースにも載っていない。
- `load_cache_in_with` の分岐:
  - 現行版: `colfile::parse` → `SearchEngine::from_columns`。`Write` かつ migemo 有効かつ kana 無しなら `set_kana(true)` して `write_back_engine_in`。
  - v12: `colfile::parse_version(.., INDEX_V12)` → `from_columns` → `set_kana(false)` → `set_kana(migemo)`。`Write` なら `write_back_engine_in`、`Skip` なら書き戻さず返す（#1658）。kana 以外の派生の列はファイルのまま使う。
  - それより前（v11 と v7〜v10）は読まない。postcard の v2〜v6 は `finish_legacy_read` → `upgrade_legacy_cache_in`（全件の `Vec<AppEntry>` を持つ版）。
- `colfile::parse_version` は `INDEX_CACHE_VERSION` と `INDEX_V12` だけを受け付ける（廃止した kana のマスクの列の長さの判定 `retired_ok`）。v11 は `_ => false` で落ちる。
- 内訳の計測（`cache/breakdown.rs`）は v11・v12・v13 を列ファイルとして読む。
- v11 と現行版の違い: 線上表現は、kana の節を持たない形なら同じ（`INDEX_V11` の doc）。kana の節を持つ v11 は v12 と同じく kana のマスクの列（n×8 バイト）を持つ（`GOLDEN_V11_KANA` の目次で、件数 4・14 番の列 32 バイトを確認。`GOLDEN_V11` は 0 バイト）。派生の列（照合用の名前 2 本・マスク 2 本）はケースフォールディング（#1593 / PR #1595）を通さずに書かれている。kana は ASCII の名前にも持つ旧い規則（#1658）。
- ツリーと名前の形式は v11〜v13 で同じ: PR #1595・#1659 は `CompactEntry`・`NameArena`・`table`・`sorted_prefix_len` の線上表現を変えていない（#1595 の `index_tree.rs`・`path_store.rs` の差分は doc と `#[cfg(test)]` だけ）。`sort_entries_canonical` は生の `target_path`・`name`・`is_folder` で並べるので、照合の規則の変更で並びは変わらない。
- `config_hash` は #1660（v0.22.0 に入った）で除外を足したが、除外が空なら値は変わらない。

## 派生の列が何か（導き直す対象の母集団）

`colfile::EngineColumns` のうち、名前・ツリーから導かれるもの:

1. `lower_names`（`LowerNameColumn`）
2. `lower_file_names`（`LowerFileColumn`。中に `LF_SAME` のビット列を持つ）
3. `char_masks`（`SegVec<u64>`）
4. `file_name_char_masks`（`SegVec<u64>`）
5. `kana`（`Option<NameArena>`）
6. `any_name_has_path_sep`（ファイルに持たない。`parse` が測る）
7. **`entries`（`SegVec<CompactEntry>`）の `flags` の bit1 `FLAG_FILE_NAME_IS_LOWER_NAME`**——`lower_file_names` の `SameAsLowerName` と対になる派生のビット（`search/build.rs` の `assemble` の `Collapsed` 分岐が立てる）。`entries` は本体がマップを指すので、ビットを書き換えるには所有の列へ写す必要がある（`PathStore::mark_file_name_is_lower_name` は `SegVec::tail_mut` を使う）。#1638 の計測 S はこのビットを導き直していない（`rederive_cost.rs` の `Rederived` は 4 列だけ）。

非派生: `entries` の `parent`・`aux`・bit0（フォルダ）、`names`、`table`、`sorted_prefix_len`、`built_at`、`config_hash`。

## 関連するファイル・シンボル

- `snotra-core/src/indexer/cache.rs`: `INDEX_CACHE_VERSION`・`INDEX_V12`・`INDEX_V11`・`load_cache_in_with`・`write_back_engine_in`・`upgrade_legacy_cache_in`・`BuiltAt`・`LegacyUpgrade`・`LoadCacheResult`・`save_columns_in`
- `snotra-core/src/indexer/colfile.rs`: `parse`・`parse_version`・`EngineColumns`・`col::RETIRED_KANA_MASKS`
- `snotra-core/src/indexer/columns.rs`: `derive_columns`（4 列への積み方）・`derive_entry_collapsed`
- `snotra-core/src/search/build.rs`: `SearchEngine::from_columns`・`set_kana`・`extend_with_path_entries`（1 件ずつ `derive_entry_collapsed` を通し、4 列・bit1・`any_name_has_path_sep`・kana を伸ばす。導き直しの 1 件の積み方と同じ形）・`assemble`・`columns_ref`
- `snotra-core/src/search/path_store.rs`: `PathStore`（`TreeNodes` を実装）・`mark_file_name_is_lower_name`・`CompactEntry`・`FLAG_FILE_NAME_IS_LOWER_NAME`
- `snotra-core/src/index_tree.rs`: `raw_path_into`・`TreeNodes`
- `snotra-core/src/search.rs`: `names_have_path_sep`
- `snotra-core/src/indexer/cache/tests/v11.rs`: `GOLDEN_V11`・`GOLDEN_V11_KANA`・`frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten`・`frozen_v12_is_read_with_its_kana_rebuilt`・`assert_same_columns_except_kana`
- `snotra-core/src/indexer/cache/tests/rederive_cost.rs`: 撤去対象（`//!` の撤去条件）。検算 `rederived_columns_match_the_column_file` は雛形
- 文書: `SPEC.md` 88 行目（すでに「旧形式のときから導く規則が変わった列は、今の規則で導き直して書く」と書いてある）、`snotra-core/CLAUDE.md`「IndexCache バージョン変更チェックリスト」末尾の段落（「照合用の名前とマスクを導き直す経路はまだ無く…」）・モジュール構成の `rederive_cost.rs`・112 行目、`snotra-core/Cargo.toml` の `windows` の dev-dependency、`docs/build-commands.md` の計測の行（281 行目付近）、`PERFORMANCE.md` の #1638 の節（「製品への実装は…次の版上げの PR で行う」）
- `.claude/skills/persistence-check/SKILL.md`: 裁定コメントが挙げた「意味が変われば版を上げてフォールバックチェーンを足す」の文言は、現行の SKILL.md に見当たらない（46〜47 行目の「旧バージョン用フォールバック構造体」「新 → 旧のフォールバックチェーン」が近い）

## 再利用できる既存のパターン

- 1 件の積み方: `extend_with_path_entries` のループ本体（`derive_entry_collapsed` → 4 列 push・`SameAsLowerName` で bit1・`contains_path_sep` で `any_name_has_path_sep`）。導き直しはこれを全件に当てる形で書ける。`derive_columns` も同じ 4 列の積み方を持つ（写しが 2 つある）
- フルパスの組み直し: `raw_path_into(&PathStore, &mut buf, i)`（`PathStore: TreeNodes`）
- kana: `set_kana(false)` → `set_kana(migemo)`（v12 の分岐）
- 書き戻し: `write_back_engine_in`（`built_at` を持ち越す・`upgrade_save` を `Some` にする）

## 技術的な制約

- `snotra-core/CLAUDE.md` 112 行目: 全件の `Vec<AppEntry>` を作り直して導かない（M の形を取らない）。
- `wave1_from_tree` の戒め: ツリー専用の導出を書き起こさない（`derive_entry_collapsed` を通す）。
- `Skip`（corpus テスト・走査しない再構築）でも導き直し、書き戻すのは `Write` だけ（`snotra-core/CLAUDE.md` の段落・v12 の分岐と同じ）。
- `LoadCacheResult::upgrade_save` の `Some` は昇格の書き手だけが作る。
- 書き戻しは `INDEX_WRITE_LOCK` の下（`write_back_engine_in` が取る）。`load_cache_in_with` はロックの外で呼ばれる。
- `entries` を所有へ写すと、件数 × 12 B（38 万件で約 4.4 MiB、170 万件で約 19.5 MiB）が #1638 の S のピークに乗る。書き戻した後は `save_columns_in` がマップし直すので常駐しない。
- クラウドでは `snotra-core` の `cargo test` は走る（Windows 専用は `src-tauri`）。`rederive_cost.rs` は `tests.rs` で `#[cfg(windows)] mod rederive_cost;` なので、検算 `rederived_columns_match_the_column_file` は Windows でしか走らない（CI の Windows ジョブと手元）。

## 未解決の疑問

1. ~~v11 の kana の節つきの形は kana のマスクの列を n×8 で持つか~~ → 持つ（上の「現状」）。
2. 導き直してよい版の宣言を、版ごとに「導き直す列」を持たせる形にするか、宣言した版はすべての派生の列を導き直す形にするか。前者は v12 の kana だけの安い経路を保つが、次の版上げで既存の宣言（v12 = kana だけ）を見直し忘れると、旧い意味の列が現行版になる。後者は v12 の利用者が一度だけ 4 列ぶん（S で 240〜312 ms）多く払う。
3. `rederive_cost.rs` の撤去で、`rederived_columns_match_the_column_file` 相当の検算（組み直したフルパスと原文の一致・導き直した列とファイルの列の一致）を製品の経路のテストとして残すか。
4. `PathStore` の `entries` を所有へ写す口をどこに置くか（`PathStore` は `search` の private。`from_columns` の前、`EngineColumns` の段で写すか、`SearchEngine` のメソッドにするか）。
