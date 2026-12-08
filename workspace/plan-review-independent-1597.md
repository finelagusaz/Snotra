# 独立導出: issue #1597（index.bin v10 の読み込みコードの撤去）

- 対象 issue: **#1597**
- 作業ブランチ（スナップショット）: `chore/remove-index-v10-reader`（HEAD 956b5c0a 時点の作業ツリーを読んだ）
- `C:\workspace\Snotra\workspace\` 配下は読んでいない。計画らしき文書は目にしていない。
- grep の範囲は `snotra-core/`・`docs/`・`PERFORMANCE.md` に限った（`src-tauri/`・`.claude/`・`scripts/` は見ていない → ⚠️5）。

---

## 0. 着手時の確認事項への答え（結論を先に書く）

### 0.1 製品の v2〜v6 の読み込みは、消す候補に依存しているか → **一部依存している。範囲を縮める必要がある**

- `IndexCacheV6`（`snotra-core/src/indexer/cache.rs:232-246`）の `lower_names: LowerNameColumn` / `lower_file_names: LowerFileColumn` は、**`str_arena` の `Deserialize` 実装でそのまま読む**（cache.rs:241-245 の doc「v7 と線上表現が同一なので、同じ列の型で読む」）。製品の v6 フォールバック（`load_cache_in_with` 内、cache.rs:1230-1255）がこれを通る。
- `IndexCacheV6` は `#[cfg_attr(test, derive(Serialize))]`（cache.rs:233）なので、テストのビルドでは `LowerNameColumn` / `LowerFileColumn` の **`Serialize` 実装も要る**（`load_cache_in_reports_the_version_it_actually_read` の v6 分岐が `IndexCacheV6 { .. }` を serialize する。tests.rs:1744 付近）。
- 計測コードの v6 分岐（breakdown.rs:327-343）は `LowerRepr::Collapsed` を通り、`serialized_len(&names)` / `serialized_len(&files)`（breakdown.rs:419-432）で **製品ビルドでも `Serialize` を呼ぶ**。
- → **`str_arena` の serde 実装（`LowerNameColumn` / `LowerFileColumn` の `Serialize`・`Deserialize`、`LowerFileTag`、`OptionStrSink`、`LowerFileSink`、`StrSink`、`capped_capacity`）は消せない**。その線上表現の一致を守る検知器 `lower_name_column_wire_format_is_identical_to_vec_of_option_string`（str_arena.rs:847）・`lower_file_column_wire_format_is_identical_to_vec_of_lower_file_name`（str_arena.rs:914）も、**製品の v6 読み込みを守る検知器として残す**（v10 撤去で重要度はむしろ上がる）。
- 一方 **`NameArena` の serde 実装**（index_tree.rs:307-347）は、`IndexCacheV10.names`（cache.rs:196）と計測コードの `EntryRepr::Tree`（breakdown.rs:78, 113）でしか使われていない。v2〜v6 の `entries` は `Vec<AppEntry>`（`AppEntry` は indexer.rs:45 の derive）で、`NameArena` を通らない。列ファイル（colfile.rs）は serde を使わず連結バイト列とオフセットで直接書く。→ **`NameArena` の serde と `arena_wire_format_is_identical_to_vec_of_string` は消せる**。

### 0.2 計測コードで v10 を測る用途は残っているか → **実質的に残っていない（判断材料は ⚠️3）**

- 製品は v7〜v11 を cache-miss にし（cache.rs:1219-1226）、次の背景の構築で現行版（v12）を書く。v10 の `index.bin` が実運用点に残るのは、#1593 以降に一度も起動していない機体だけ。
- `tests/memory_footprint.rs:550-560` の `report_cache_bytes` は `None` を「この計測コードが読める版では読めなかったためスキップ」と出す。版の一覧を書いていないので、**v7〜v10 を外しても文言の変更は不要**（issue の「読めない版と報告する」は既存の `None` の扱いで満たされる）。
- breakdown.rs:291-293 のコメントが挙げる用途は「版の比較のため（#1563 で v11 へ昇格させるまでは実運用点の版）」。比較の記録は `PERFORMANCE.md` に着地済みと推定（未検証）。

### 0.3 v7〜v12 の cache-miss は、消す型に依存しているか → **依存していない**

- 判定は `load_cache_in_with` の版の照合だけで決まる：現行版の分岐は `peek_version == INDEX_CACHE_VERSION`（cache.rs:1187-1189）、v7〜v10 は「どの分岐にも当たらない」（cache.rs:1223-1224）。`IndexCacheV10`・`INDEX_V10`・`INDEX_WIRE_SINCE` のどれも参照していない。
- テストが使う入力は **生のバイト列**（`GOLDEN_V7`/`V8`/`V9`/`V10`・`v11::GOLDEN_V11`/`GOLDEN_V11_KANA`）で、型を要しない。→ 入力のバイト列を残せば cache-miss のテストは型の撤去と独立に緑のまま残る（§4）。

---

## 1. 変更ファイルと、消す/直すシンボル・doc

### 1.1 `snotra-core/src/indexer/cache.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 20 | `use std::borrow::Cow;` | 削除（`IndexCacheV10` 以外に使用なし。cache.rs の 224 行以降に `Cow` の出現なし） |
| 32 | `use crate::index_tree::{IndexTree, NameArena};` | `NameArena` を外す（`IndexCacheV10.names` 以外に使用なし） |
| 34 | `use crate::str_arena::{LowerFileColumn, LowerNameColumn};` | **残す**（`IndexCacheV6` が使う） |
| 55-56 | `INDEX_CACHE_VERSION` の doc「v10 までの postcard の線上表現は [`IndexCacheV10`] で読む旧版になった」 | intra-doc link が切れる。「postcard の版（v2〜v10）のうち製品が読むのは v2〜v6」などへ書き直す |
| 60-62 | `INDEX_V11` の doc「内訳の計測コードは読む」 | 残す（v11 の内訳は残る） |
| 64-65 | `const INDEX_V10` と doc（`[IndexCacheV10]` へのリンク） | **削除**。製品の使用は breakdown.rs:17,294 のみ。テストの使用（tests.rs:52,54,175,194,505,1623,1652・v11.rs:364）も §4 で消える。残すなら `#[cfg(test)]` が要る（`dead_code`） |
| 67-73 | `const INDEX_WIRE_SINCE` と doc | **削除**（使用は breakdown.rs:17,291,294 のみ） |
| 176-224 | `struct IndexCacheV10<'a>` と doc（`Cow` 統合の説明・`arena_wire_format_...`・`lower_*_wire_format_...`・`IndexTree::from_parts` への言及を含む） | **削除** |
| 226-246 | `IndexCacheV6` の doc「v7 との差は〜」「v7 と線上表現が同一なので、同じ列の型で読む」 | 語彙の確認のみ。「v7 と同一」は事実として残してよいが、正本（検知器）は `str_arena` の 2 本であることを指すよう調整を検討 |
| 357-361 | `index_built_at_in` の doc「この依存は `index_cache_on_disk_format_is_stable` の assertion 1 本が固定している」 | **指し先が消える**。現行版は `colfile/tests.rs:156` の `built_at_sits_right_after_the_header_as_a_varint`、旧版は `index_built_at_reads_a_legacy_version_too`（tests.rs:1575）を指すよう直す |
| 1219-1226 | `load_cache_in_with` の旧版の分岐のコメント | 事実は変わらない（v7〜v10 はどの分岐にも当たらない）。変更不要。`INDEX_V10`/`INDEX_V11` の doc がここを参照しているので、参照元側の書き換えと整合を確認 |
| 98-101, 932 | `LoadOrScanStats` / ほか「v10 以前の〜」 | 歴史の記述で、型の存在を前提にしていない。変更不要 |

### 1.2 `snotra-core/src/indexer/cache/breakdown.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 1-5 | `//!`「読める版ごとに」「postcard の線上長を数え直す」 | 列ファイルは目次から、postcard は v4〜v6 だけになったことに合わせる（軽微） |
| 11 | `use crate::index_tree::NameArena;` | 削除 |
| 12 | `use crate::str_arena::{LowerFileColumn, LowerNameColumn};` | **残す**（`LowerRepr::Collapsed` が v6 で使う） |
| 16-19 | `use super::{.. INDEX_V10, .. INDEX_WIRE_SINCE, .. IndexCacheV10, ..}` | 3 つを外す |
| 52 | `CacheByteBreakdown::rows` の doc「`IndexCacheV10` のフィールド別バイト数」 | 「読めた版のフィールド別（列ファイルなら列別）のバイト数」へ |
| 62-86 | `enum EntryRepr` の doc（「v7 が来た瞬間に `None` を返す作りにしてはならない」）と `Tree { .. }` variant（`sorted_by_path` の doc を含む） | `Tree` variant を**削除**（構築元が消えると `dead_code`）。enum の doc の「v7 が来た瞬間に〜」は**今回まさに v7〜v10 で `None` を返す変更をする**ので、文言を「旧版を落とすときは製品が読まなくなった版に限る」等へ書き直す |
| 87-212 | `EntryRepr::count` / `top_row` / `sub_rows` の `Tree` arm | 削除。`Flat` 1 variant だけが残る → enum を `&[AppEntry]` に畳むかは ⚠️4 |
| 238-257 | `cache_byte_breakdown_in` の doc（「製品のフォールバックチェーンより狭い——最古の版まではたどらない」「現行版だけを読む形にしてはならない」） | 読める版が {v12, v11, v6, v5, v4} になる。**製品が読む v2/v3 と、製品が読まない v7〜v10 の両方で `None`** になるので、「狭い」の向きの説明を直す（「`None` は『この計測コードの適用範囲の外』」は維持） |
| 291-322 | postcard の v7〜v10 を `IndexCacheV10` で読む分岐（`(INDEX_WIRE_SINCE..=INDEX_V10).rev().find_map(..)`） | **削除**。v7〜v10 は後続の v6/v5/v4 分岐（いずれも版を照合する）に当たらず `None` に落ちる |
| 324-326 | v6 分岐のコメント「v7 が現行になったとき〜」 | 歴史として残してよい |

### 1.3 `snotra-core/src/index_tree.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 31-33 | `use serde::de::{SeqAccess, Visitor}; use serde::ser::SerializeSeq; use serde::{Deserialize, Deserializer, Serialize, Serializer};` | `NameArena` の serde を消すなら全削除（他に使用なし。`fmt` は `Debug` が使うので残す） |
| 37 | `use crate::str_arena::{StrSink, capped_capacity};` | 削除。`StrSink`/`capped_capacity` は str_arena 内で引き続き使う（str_arena.rs:512,526,782,799）。`pub(crate)` を private に狭められる（任意） |
| 51-56 | `tree_shape_valid` の doc「（テストでは `IndexTree::from_parts` も）」 | 括弧を削除 |
| 89-124 | `NameArena` の doc：97-102（「`Serialize` / `Deserialize` を通らない消費者が 1 つある——kana」）、107-117「# 線上表現は `Vec<String>` と 1 バイトも違わない」節（`arena_wire_format_...`・`index_cache_on_disk_format_is_stable` を名指し）、119-124「# 不変条件は〜」の末尾「`IndexTree::from_parts`（凍結した v10 を検算するテストが使う）が〜」 | 97-102 と 107-117 は**撤去**（serde を持たない以上、全消費者が postcard を通らない）。119-124 は「postcard が str の UTF-8 を検証する」の根拠が消えるので、構成からの不変条件は `push`/`from_chunks` と列ファイルの検証（colfile の `parse`）に寄せて書き直す |
| 140-143 | `impl Default for NameArena` の doc「構築は `new` / `with_capacity` / [`Deserialize`] を通る」 | `[`Deserialize`]` のリンクが切れる。`from_base` / `from_chunks` へ差し替え |
| 307-347 | `impl Serialize for NameArena`・`struct NameArenaVisitor`・`impl Visitor`・`impl Deserialize for NameArena` | **削除**（§0.1） |
| 349-362 | `#[cfg(test)] struct TreeColumns` と doc（「保存側が使う」） | `IndexTree::columns` を消すなら削除。ただし ⚠️1（第 3 の呼び手） |
| 364-366 | `OwnedTreeColumns` の doc「名前を付ける理由は `TreeColumns`（テスト専用の借りる形）と同じである」 | `TreeColumns` を消すなら、理由（`parent`/`aux` が同じ `Vec<u32>` で取り違えてもコンパイルが通る）をここへ移す |
| 502-511 | `IndexTree` の doc（列を見る口は `Self::columns`（v10 の golden を書くテスト）と `into_columns`、組む口は `Self::from_parts`（テストだけ）/ `build` / `empty`。「`from_parts` の検証を迂回したツリーが表現できた」「帰結は `from_parts` の doc が 4 つ挙げている」） | 口の一覧から `columns`・`from_parts` を外す。「帰結は `from_parts` の doc が〜」は指し先が消える → `tree_shape_valid` か colfile の `parse` の doc を指す（⚠️2） |
| 563-614 | `#[cfg(test)] pub(crate) fn from_parts` と doc（壊れた列の帰結 4 つ・`sorted_by_path` を検証しない理由・「製品は呼ばない」） | **削除**。doc の「帰結 4 つ」は正本の行き先を決める（⚠️2） |
| 616-619 | `empty` の doc「`Self::from_parts` もそれを不変条件として検査する」 | 「`tree_shape_valid` も〜」へ |
| 640-661 | `#[cfg(test)] pub(crate) fn columns` | 削除候補だが **呼び手が 3 つ**（cache/tests.rs:28, 160 と `search/tests/path.rs:483`）→ ⚠️1 |
| 663-666 | `into_columns` の doc「`Self::from_parts`（テストだけ）は検証を通すので〜」 | 「ツリーへ戻る道は無い」の根拠を `build`/`empty`/列ファイルの検証へ書き直す |
| 835-837 | `extend_with_roots` 内コメント「`empty` / `build` / `from_parts` は構造体リテラルゆえ〜」 | `from_parts` を外す |
| 1003-1024 | テスト補助 `type Parts`・`fn healthy_parts` | `from_parts` のテストと一緒に削除（`fn arena` は `from_chunks_concatenates_...` 等が使うので残す） |
| 1026-1065 | `#[test] arena_wire_format_is_identical_to_vec_of_string` | **削除**（serde が消える） |
| 1110-1125 | `#[test] corrupt_length_prefix_fails_instead_of_preallocating`（`NameArena` の postcard） | **削除**（同等の保護は str_arena.rs:978-982 の hostile 入力テストが `LowerNameColumn`/`LowerFileColumn` で持つ） |
| 1127-1144 | `#[test] empty_arena_roundtrips_and_reports_zero_len` | postcard の往復部分（1139-1142）だけ削除し、`Default` が番兵を持つ形の検査（1134-1138, 1143）は残す。テスト名から「roundtrips」を外す |
| 1172-1270 | `#[test] from_parts_accepts_healthy_columns_and_rebuilds_paths`・`from_parts_rejects_each_broken_invariant` | **削除**。製品の検証 `tree_shape_valid` は `colfile/tests.rs` の `rejects_a_parent_that_is_not_earlier`(276)・`rejects_aux_out_of_the_table`(284)・`rejects_a_chain_as_deep_as_the_cap`(301)・`rejects_an_empty_table`(312)・`rejects_short_columns`(330) が同じ 5 条件を覆う |

### 1.4 `snotra-core/src/str_arena.rs`（**消さない。doc だけ直す**）

| 行 | 対象 | 処置 |
|---|---|---|
| 13-29 | `//!`「# 線上表現は変わっていない（v10 の postcard）」「serde の実装は、内訳の計測コードが旧版の v10 を読むために残す（製品は v10 を読まない）」「`indexer` の `index_cache_on_disk_format_is_stable` は〜」 | **事実が逆になる**。serde 実装を残す理由は「**製品が v6 を読む**（`IndexCacheV6`）・計測コードが v6 を測る」。`index_cache_on_disk_format_is_stable` は消えるので、変異注入の記録（2026-08-12）は歴史として残すか `PERFORMANCE.md` へ寄せる。タグ順を守る golden の役は `GOLDEN_V6` の load テスト（`frozen_v6_bytes_load_as_collapsed_through_load_cache_in`、3 状態すべてを assert）が引き継ぐ、と書き直す |
| 356-358 | `StrSink` の doc「表示名（`NameArena`）とここが同じものを使う」 | 表示名の消費者が消えるので書き直し。`pub(crate)` → private 化は任意 |
| 381-395 | `MAX_PREALLOC_BYTES`・`capped_capacity` の doc「理由も額も `NameArena` と同じ」「表示名も派生文字列も」 | 書き直し（正本がこちらへ一本化される） |
| 559 | `lower_file_column_wire_format_...` を指す doc | 残す |
| 811-1000 | `mod tests`（`*_wire_format_is_identical_to_*` 2 本、往復・hostile 入力） | **残す**。840 行の doc「`IndexCache.lower_names` の型を替えられた根拠」は、v6 を読む根拠として文言を確認 |

### 1.5 `snotra-core/src/indexer/cache/tests.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 12-80 | `#[test] index_cache_binary_roundtrip`（`IndexCacheV10` の往復） | **削除** |
| 82-146 | `type GoldenFixture`・`fn golden_fixture` | **残す**（`tests/v11.rs:283` の `golden_v11_bytes` が `entries` を使う）。doc の「3 つの網羅」のうち `sorted_by_path`・`LowerFileName` の 3 状態は v10 の golden 用の説明なので、v11 の golden の入力として読める形に直す。戻り値の 4 要素（マスク・派生文字列）は v11 から使われない → タプルを `Vec<AppEntry>` に痩せさせるかは任意 |
| 148-232 | `#[test] index_cache_on_disk_format_is_stable`（`GOLDEN_V10` との一致・`built_at` 先頭・`IndexTree::from_parts` での検算） | **削除**。`built_at` 先頭の検査は colfile 側の `built_at_sits_right_after_the_header_as_a_varint` と `index_built_at_reads_a_legacy_version_too` が持つ |
| 234-259 | `index_tree_raw_matches_frozen_v6_specimen` | 残す |
| 261-283 | `const GOLDEN_V10` と doc（forward-stability・`LowerFileName` のタグ割り当ての正本） | issue は削除を指定。ただし **cache-miss の入力として使われている**（tests.rs:1703・v11.rs:65）→ §4 と ⚠️6。タグ割り当ての正本の doc はどこかへ移す（`GOLDEN_V6` の doc か `columns.rs:41` の `LowerFileName` の doc） |
| 285-346 | `GOLDEN_V9`/`V8`/`V7` の doc（「`GOLDEN_V10` との差は版のバイトだけ」「読むのは内訳の計測コードだけである——検知器は `breakdown_still_reads_the_frozen_vN`」） | バイト列は cache-miss の入力として**残す**。doc は「何も読まない。製品が cache-miss にすることの入力」へ書き直し、`GOLDEN_V10` 参照を外す |
| 348-352 | `GOLDEN_V6` の doc「割り当ては `GOLDEN_V10` の doc が正本」 | 正本の移転先を指す |
| 501-507 | `frozen_v4_bytes_still_load_with_lower_names` 冒頭の `try_deserialize_with_header::<IndexCacheV10>(GOLDEN_V4, INDEX_MAGIC, INDEX_V10).is_err()` | **削除**。`try_deserialize_with_header` はヘッダーの版の不一致で必ず `Err` を返す（binfmt.rs:197-203）ので、この assert は**以前から空虚**（コメントの「末尾に余分な normalized_keys が残るため」は測っていない） |
| 1409-1420, 1447-1457, 1485-1495 | `breakdown_still_reads_the_frozen_v7`/`v8`/`v9` | **削除**、または「v7〜v10 で `None` を返す」1 本へ反転（§4） |
| 1383-1407, 1422-1445, 1459-1483 | `frozen_v7/8/9_is_a_cache_miss_and_is_not_rewritten` | **残す**（型に依存しない）。doc の「扱いは v7 と同じ」等は変更不要 |
| 1622-1624, 1651-1653 | `load_cache_v2_migrates_to_no_masks`・`load_cache_v3_fallback_...` 内の `try_deserialize_with_header::<IndexCacheV10>(.., INDEX_V10)` | **削除**（v4 の項と同じ理由で空虚。コメントも「v4 として」と書いており型と食い違っている） |
| 1701-1711 | `load_cache_in_reports_the_version_it_actually_read` の v11・v10 ループ（`GOLDEN_V10` を入力に使う） | 入力を残す（§4） |
| 2143-2146 | `cached_entries_miss_tells_older_from_newer_version`（`GOLDEN_V7`） | 残す |

### 1.6 `snotra-core/src/indexer/cache/tests/v11.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 1 | `//!`「旧版（v10・v11）の cache-miss」 | v10 の入力を残すなら変更不要 |
| 52-84 | `frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten`（`("v10", GOLDEN_V10)`） | **残す**。v10 の入力の出所だけ差し替え（§4） |
| 357-366 | `#[test] breakdown_still_reads_the_frozen_v10`（`assert_eq!(b.version, INDEX_V10)`） | **削除**（または §4 の「`None` を返す」テストへ統合） |
| 333-341 | `breakdown_still_reads_the_frozen_v11` | 残す |

### 1.7 `snotra-core/src/search/tests/path.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 483 | `let parent = tree.columns().parent.to_vec();`（`index_tree_file_key_matches_normalize_file_name_key_over_real_index`） | `IndexTree::columns` を消すなら書き換えが要る。`IndexTree` は `TreeNodes` を実装している（index_tree.rs:539-560）ので、`use crate::index_tree::TreeNodes;` して `tree.parent_of(i)` を使える（⚠️1） |

### 1.8 `snotra-core/src/search/path_store.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 622-624 | `PathStore::adopt` の doc「長さの一致は、ツリーを組む口が保つ（`IndexTree::build` は 1 件ずつ建て、テストの `IndexTree::from_parts` は検証する）」 | 「テストの `from_parts`」を外す（`build`・`empty`・`extend_with_roots` が保つ） |
| 657, 673 | `PathStore::from_parts` / `PathStore::columns` | **別物**。触らない（同名だが `IndexTree` のものではない。`search/build.rs:657,689`・`footprint.rs:252` が製品で使う） |

### 1.9 `snotra-core/src/search/build.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 520-521 | 「kana 列は postcard を通らない `NameArena` の消費者である」 | `NameArena` の serde を消すと「通らない消費者」という区別が空虚になる。文を削るか、「列ファイルは kana を連結バイト列のまま持つ」だけを残す |

### 1.10 `snotra-core/src/indexer/colfile.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 21 | `//!`「`crate::index_tree::IndexTree::from_parts` と同じ条件に、オフセット・UTF-8・〜を足したもの」 | `crate::index_tree::tree_shape_valid` の条件へ指し直す |
| 228 | 「内訳（計測コード `crate::indexer::cache_byte_breakdown_in` 用）」 | 残す |
| 440 | `LowerFileColumn::from_parts` | **別物**（str_arena の製品 API）。触らない |

### 1.11 `snotra-core/src/indexer.rs`

| 行 | 対象 | 処置 |
|---|---|---|
| 112 | `IndexMaterial::from_untrusted` の doc「`load_cache_in` が `IndexTree::from_parts` で〜見ていなかったため」「（`from_parts` の doc と同じ理屈）」 | 前半は歴史の記述として残せる。後半の「`from_parts` の doc と同じ理屈」は**指し先が消える** → `tree_shape_valid` か colfile の `parse` の doc を指す |
| 56 | `PrebuiltIndex::from_parts` | 別物（却下した案の名前）。触らない |

### 1.12 `snotra-core/CLAUDE.md`

| 行 | 対象 | 処置 |
|---|---|---|
| 90 | 「**postcard の旧版（v2〜v10）を読む型は残す。** `names`（`NameArena`）と派生文字列 2 列（`str_arena`）の serde の実装は、v10 の線上表現と〜`*_wire_format_is_identical_to_*` の検知器が守る（適用範囲は `index_tree.rs` / `str_arena.rs` の doc）。製品は v7〜v11 を読まない〜が、内訳の計測コード（`cache_byte_breakdown_in`）が v10 を読む。」 | 書き直し案：「postcard の旧版のうち製品が読む v2〜v6 の型は残す。派生文字列 2 列（`str_arena`）の serde の実装は v6 の線上表現と 1 バイトも違わないことを `*_wire_format_is_identical_to_*` が守る（適用範囲は `str_arena.rs` の doc）。v7〜v11 は製品も内訳の計測コードも読まない」。**規範文書の変更 → `.claude/rules/safety-nets.md` の対象。PR 本文冒頭に「マージは合意してから」**（ルート CLAUDE.md 最重要ルール 2） |
| 85 | チェックリスト 7(a)「`cache_byte_breakdown_in` のチェーン」 | 事実として残る。変更不要 |
| 「モジュール構成」 | ファイルの追加・削除は無い | 変更不要（`governance:check` はファイル一覧を照合するが、ファイルは消えない） |

### 1.13 `PERFORMANCE.md`（⚠️7）

| 行 | 内容 |
|---|---|
| 1542, 1608, 2073 | `index_cache_on_disk_format_is_stable` の golden が緑だった、という記録 |
| 1647 | `IndexTree::from_parts` で検証していた（歴史） |
| 1892-1894 | 「この一致を守るのは `index_tree.rs` の `arena_wire_format_is_identical_to_vec_of_string` であって golden bytes ではない」（現在形の主張） |
| 1976-1978 | `from_parts` / `columns()` の口に絞った記録 |
| 2066-2067 | `str_arena` の検知器 2 本（残る） |

いずれも日付付きの採否ログの中にある。同文書の規約（24-38 行）は既存の記録の遡及修正を求めていない。1892 行は「守るのは X」という現在形なので、X が消えたことを追記するかどうかは判断が要る。

### 1.14 `docs/`

`IndexCacheV10|GOLDEN_V10|wire_format_is_identical|INDEX_WIRE_SINCE|from_parts|TreeColumns|breakdown_still_reads|v2〜v10|v7〜v10|v10 を読|index_cache_on_disk_format_is_stable|index_cache_binary_roundtrip` の grep で **0 件**。`v10` / `postcard` / `IndexCacheV` / `from_parts` で `docs/` を `grep -l` しても 0 件。→ 変更なし。

---

## 2. 範囲を縮めるもの（消してはいけないもの）と根拠

1. **`str_arena` の serde 実装一式**（`LowerNameColumn`/`LowerFileColumn` の `Serialize`・`Deserialize`、`LowerFileTag`、`OptionStrSink`、`LowerFileSink`、`LowerNameColumnVisitor`、`LowerFileColumnVisitor`、`StrSink`、`capped_capacity`）
   - 根拠: 製品の v6 フォールバックで `IndexCacheV6`（cache.rs:244-245）が `Deserialize` を使う。計測コードの v6 分岐（breakdown.rs:327-343 → 419-432）が製品ビルドで `Serialize` を使う。テストでは `IndexCacheV6` の `cfg_attr(test, derive(Serialize))` が `Serialize` を要する。
2. **`str_arena` の検知器 2 本**（`lower_name_column_wire_format_is_identical_to_vec_of_option_string`・`lower_file_column_wire_format_is_identical_to_vec_of_lower_file_name`）
   - 根拠: v6 の線上表現（`Vec<Option<String>>` / `Vec<LowerFileName>`）を列の型で読む根拠そのもの。消すと製品の v6 読み込みの互換を守るものが凍結バイト列 1 本（`GOLDEN_V6`）だけになり、文字列の形のずれ（str_arena.rs:21-25 の変異注入の記録）を検出できなくなる。
3. **`GOLDEN_V7`/`V8`/`V9`（と v10 のバイト列）** — cache-miss のテストの入力（§4）。
4. **`golden_fixture`** — `tests/v11.rs:283` の `golden_v11_bytes` が使う。
5. **`IndexTree::columns`（の代替）** — `search/tests/path.rs:483` が使う（⚠️1）。
6. **`tree_shape_valid`** — 製品（colfile）の検証。`from_parts` と一緒に消さない。
7. **同名の別物**: `PathStore::from_parts`・`PathStore::columns`・`LowerFileColumn::from_parts`・`OwnedTreeColumns`・`IndexTree::into_columns` は製品の API。grep で `from_parts`/`columns` を数えるときに混ざるので注意。
8. **`INDEX_V11`** — 計測コードと v11 のテストが使う。

---

## 3. 撤去で壊れる/空虚になるテストと扱いの提案

| テスト | 場所 | 状態 | 提案 |
|---|---|---|---|
| `index_cache_binary_roundtrip` | cache/tests.rs:13 | 型が消えてコンパイル不可 | 削除 |
| `index_cache_on_disk_format_is_stable` | cache/tests.rs:149 | 同上 | 削除。`built_at` 先頭の検査は colfile 側と v4 のテストが持つ（`index_built_at_in` の doc の指し先を直す） |
| `frozen_v4_bytes_still_load_with_lower_names` の冒頭 assert | cache/tests.rs:504-507 | 型が消える。**以前から空虚**（版の不一致で必ず Err） | assert だけ削除 |
| `load_cache_v2_migrates_to_no_masks` / `load_cache_v3_fallback_...` の末尾 assert | 1622-1624 / 1651-1653 | 同上 | assert だけ削除 |
| `breakdown_still_reads_the_frozen_v7/v8/v9` | 1412 / 1449 / 1487 | 期待（`Some`）が偽になる | 削除。または「計測コードは v7〜v10 で `None` を返す（読めない版）」1 本へ反転（issue のやること (1) の要件を固定する検知器になる。ただし価値は低い → ⚠️8） |
| `breakdown_still_reads_the_frozen_v10` | v11.rs:358 | 同上・`INDEX_V10` が消える | 同上 |
| `arena_wire_format_is_identical_to_vec_of_string` | index_tree.rs:1038 | serde が消えて不可 | 削除 |
| `corrupt_length_prefix_fails_instead_of_preallocating` | index_tree.rs:1119 | 同上 | 削除（str_arena 側の hostile テストが残る） |
| `empty_arena_roundtrips_and_reports_zero_len` | index_tree.rs:1132 | postcard 部分だけ不可 | postcard 部分を削り、`Default` の番兵の検査は残す |
| `from_parts_accepts_healthy_columns_and_rebuilds_paths` / `from_parts_rejects_each_broken_invariant` | index_tree.rs:1176 / 1208 | `from_parts` が消えて不可 | 削除（colfile/tests.rs の `rejects_*` 5 本が同じ条件を製品の経路で覆う） |
| `index_tree_file_key_matches_normalize_file_name_key_over_real_index` | search/tests/path.rs:467 | `columns()` を消すとコンパイル不可 | `TreeNodes::parent_of` へ書き換え（⚠️1） |

### v7〜v12 の cache-miss テストが使う入力（緑のまま残すもの）

| テスト | 入力 |
|---|---|
| `frozen_v7/8/9_is_a_cache_miss_and_is_not_rewritten`（tests.rs:1389/1427/1465） | `GOLDEN_V7`/`V8`/`V9` |
| `frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten`（v11.rs:59） | `GOLDEN_V10`・`GOLDEN_V11`・`GOLDEN_V11_KANA` |
| `load_cache_in_reports_the_version_it_actually_read`（tests.rs:1668） | `v11::GOLDEN_V11`・`GOLDEN_V10`・`GOLDEN_V9`・`GOLDEN_V8`・`GOLDEN_V7`、現行版は `save_cache_sorted_in` |
| `cached_entries_miss_tells_older_from_newer_version`（tests.rs:2144） | `GOLDEN_V7` |

**v10 の入力の扱い（提案）**: `GOLDEN_V7`〜`V10` は版のバイト（オフセット 4）以外が同一である（tests.rs:274-346 を目視で照合した。各 doc もそう書いている）。案は 3 つ:

- (a) `GOLDEN_V10` を「cache-miss の入力」として**残す**。doc から「forward-stability」「`index_cache_on_disk_format_is_stable`」「タグ割り当ての正本」を外す。issue の文言（凍結バイト列を消す）とは食い違う。
- (b) `GOLDEN_V10` を消し、`GOLDEN_V9` の版のバイトを 10 に書き換える小さな補助（`with_current_version` と同じ形。v11.rs:294）で v10 の入力を作る。issue の文言と受け入れ条件の両方を満たす。
- (c) v7〜v10 をまとめて 1 つの標本＋版の差し替えにする。差分が大きく issue の範囲を超える。

→ 推奨は (b)。ただし「実際に書かれていた v10 のバイト列」という性質（`GOLDEN_V9` などの doc は「実際に書かれていた」と主張している）は失われる。cache-miss の判定は版だけで決まるので、テストの意味は落ちない。

---

## 4. 判断に迷った点（⚠️）

- ⚠️1 **`IndexTree::columns` に 3 つ目の呼び手がある**（`search/tests/path.rs:483`、実インデックスを使う corpus テスト。開発機でしか走らない）。issue はテスト専用の口として削除を挙げているが、消すとこのテストのコンパイルが壊れる。`TreeNodes::parent_of` へ書き換えれば `columns`/`TreeColumns` は消せる。`TreeNodes` が `pub(crate)` で `search` から import できるかは未確認（`path_store.rs:55` が `TreeNodes` を import しているので crate 内からは見えると推定）。
- ⚠️2 **`from_parts` の doc が、壊れた列の帰結 4 つ（索引が黙って短くなる・添字 panic・停止しない・`chain` の範囲外）と、`sorted_by_path` を検証しない理由の正本になっている**。`IndexTree` の doc（509-510）と `indexer.rs:112` がこれを指す。`tree_shape_valid` の doc（51-56）は短い要約しか持たない。正本を `tree_shape_valid` か colfile の `parse` へ移すか、指し先を書き換えるだけにするかの判断が要る。なお列ファイルは `sorted_prefix_len` を検証している（colfile/tests.rs:321 `rejects_sorted_prefix_longer_than_the_index`）ので、「`sorted_by_path` を検証しない」は現行の製品経路では既に偽である。
- ⚠️3 **v10 を測る用途**: 今も v10 の `index.bin` を持つ機体があるかは、コードからは分からない。実運用点の版は `report_cache_bytes` の出力で確かめられる（`#[ignore]` の計測コード）。測らずに撤去してよいかはユーザーの判断事項。
- ⚠️4 **`EntryRepr` が 1 variant になる**: `Tree` を消すと `Flat(&[AppEntry])` だけが残る。enum のまま残すか `&[AppEntry]` に畳むかは簡略化の判断（畳むと `count`/`top_row`/`sub_rows` が素の関数になる）。issue の範囲では必須ではない。
- ⚠️5 **grep の範囲外**: 指示により `src-tauri/`・`snotra-settings/`・`snotra-egui-*`・`.claude/`・`scripts/` を grep していない。`cache_byte_breakdown_in` は `#[doc(hidden)] pub` なので、他 crate や skill の散文が v10 の内訳に触れている可能性は残る。撤去の前に `git grep -n "IndexCacheV10\|GOLDEN_V10\|from_parts\|wire_format_is_identical\|INDEX_WIRE_SINCE\|v2〜v10\|v7〜v10"` をリポジトリ全体で回すこと（AGENTS.md「機構・層・ファイル群を撤去する」）。
- ⚠️6 **issue の文言と受け入れ条件の衝突**: 「凍結した v10 のバイト列（`GOLDEN_V10`）を消す」と「v7〜v12 の cache-miss のテストが緑のまま残る」は、v10 の入力の出所を変えない限り両立しない。§3 の (b) を推す。
- ⚠️7 **`PERFORMANCE.md` の現在形の主張**（1892-1894「守るのは `arena_wire_format_...` であって golden bytes ではない」）: 採否ログの中の記録なので遡及修正しない方針（同文書 30・36 行）とも読めるが、「機構を撤去するとき、在る前提の散文を直す」（AGENTS.md）とも当たる。追記で済ませるかどうかを決める必要がある。
- ⚠️8 **計測コードの「読めない版」を固定する検知器を置くか**: v7〜v10 で `None` を返すことをテストで固定すると、将来 v7 の読み込みを戻す変更を止めることになる（「v7 が来た瞬間に `None` を返す作りにしてはならない」という旧来の方針と逆向き）。置かない（テストを削除するだけ）でも issue の受け入れ条件は満たす。
- ⚠️9 **`str_arena.rs` の `//!` の変異注入の記録**（2026-08-12、「golden を含む他の 569 本は緑」）は `index_cache_on_disk_format_is_stable` を名指ししている。歴史の記録として残すか、`PERFORMANCE.md` 2066-2073 に同じ記録があるのでそちらを指すだけにするか。
- ⚠️10 **`NameArena` の serde を消す範囲**: 消さなくても製品ビルドは警告なしで通る（trait 実装は `dead_code` にならない）。issue は消すと言っているが、残す場合は「どこからも使わない serde 実装」が残ることになる。消すと `index_tree.rs` の serde の import 3 行と `StrSink`/`capped_capacity` の import が不要になる。
- ⚠️11 **`snotra-core/CLAUDE.md` は規範文書**（ルート CLAUDE.md 最重要ルール 2）。PR は作れるが、マージには `--agreed` が要る。

---

## 5. 検証（受け入れ条件に対応）

- `cargo build -p snotra-core --all-targets`（`#[cfg(test)]` の `columns`/`from_parts`/`TreeColumns` の呼び手はテストターゲットでしか見えない。`--all-targets` が必要）
- `cargo test -p snotra-core`：残るべきもの — `frozen_v6_bytes_load_as_collapsed_through_load_cache_in`・`frozen_v5_bytes_load_as_raw_through_load_cache_in`・`frozen_v4_bytes_still_load_with_lower_names`・`v4_index_bin_loads_through_load_cache_in_with_wave1_skipped`・`load_cache_upgrades_a_legacy_v2_format_in_place`・`frozen_v7/8/9_is_a_cache_miss_and_is_not_rewritten`・`frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten`・`load_cache_in_reports_the_version_it_actually_read`・`breakdown_still_reads_the_frozen_v11`・`breakdown_reads_v11_with_zero_residual`・str_arena の検知器 2 本
- `cargo clippy --all-targets -- -D warnings`（`INDEX_V10` を残すと `dead_code`。`EntryRepr::Tree` を残しても `dead_code`）
- `cargo doc`（intra-doc link: cache.rs:56,64,67 の `[IndexCacheV10]`、index_tree.rs:142 の `[Deserialize]`、109-110 の `[Serialize]`/`[Deserialize]`/`[StrSink]` が切れる候補）
- `npm run governance:check`
- `#[ignore]` の `tests/memory_footprint.rs`（任意）：実運用点の版で `report_cache_bytes` が動くこと
