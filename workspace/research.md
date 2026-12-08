# 調査: issue #1597 — 製品が読まなくなった index.bin v10 の読み込み型を撤去する

## issue の要約

#1593（PR #1595）で `index.bin` を v12 に上げ、製品は v7〜v11 を読まなくなった。v10（postcard の線上表現）を読む型は、内訳の計測コード（`cache_byte_breakdown_in`）だけが使う。これを撤去する: 計測コードの v7〜v10 の分岐、`IndexCacheV10`、`NameArena` と `str_arena` の serde 実装、線上表現の検知器、`GOLDEN_V10`、テスト専用の口（`IndexTree::from_parts`・`IndexTree::columns`）。着手時に、(1) 製品が読む v2〜v6（`upgrade_legacy_cache_in`）が消す物に依存していないか、(2) 計測コードで v10 を測る用途が残っているか、を確かめる。受け入れ条件: build・全テスト・clippy・`governance:check` が通り、v2〜v6 を読むテストと v7〜v12 の cache-miss のテストが緑のまま残る。

## 着手時の確認の結果

### (1) v2〜v6 の読み込みは `str_arena` の serde に依存している → 範囲を縮める

- `IndexCacheV6`（`snotra-core/src/indexer/cache.rs:234`）の `lower_names: LowerNameColumn` / `lower_file_names: LowerFileColumn` は `Deserialize` で読む（doc: 「v7 と線上表現が同一なので、同じ列の型で読む」）。製品は `load_cache_in_with` の v6 分岐（`cache.rs:1230`）でこれを読み、`Write` なら `upgrade_legacy_cache_in` で現行版へ書き戻す。
- 内訳の計測コードの v6 分岐（`breakdown.rs:327`）は `LowerRepr::Collapsed` で `serialized_len(&names)` / `serialized_len(&files)` を数える＝ `Serialize` も使う。
- ゆえに **`str_arena.rs` の `LowerNameColumn` / `LowerFileColumn` の serde 実装は残す**。それらが `Vec<Option<String>>` / `Vec<LowerFileName>` と 1 バイトも違わないことを守る検知器 2 本（`lower_name_column_wire_format_is_identical_to_vec_of_option_string`・`lower_file_column_wire_format_is_identical_to_vec_of_lower_file_name`）も、v6 の読み込みを守るものとして残す。doc の根拠を「v10 を読むため」から「製品が v6 を読むため」へ書き換える。
- **`NameArena` の serde 実装は v2〜v6 から使われない**。v2〜v6 は `entries: Vec<AppEntry>` で名前を持つ。`NameArena` の serde を使うのは `IndexCacheV10.names` と `index_tree.rs` のテストだけ（`git grep "postcard::" snotra-core/src` で確認）。→ 撤去する。
- `StrSink` と `capped_capacity` は `str_arena.rs` 側の訪問子も使う（`str_arena.rs:512, 526, 782, 799`）ので残す。`index_tree.rs` の import だけ外す。

### (2) v10 を測る用途は残っていない

- `PERFORMANCE.md` の v10 の言及（3926・3969・4397〜4484 行）は、#1563 の v10 → v11 の比較の記録であり、済んでいる。今後 v10 を測る予定の記述は無い。
- 撤去後、v7〜v10 の `index.bin` に対して `cache_byte_breakdown_in` は `None` を返す。`tests/memory_footprint.rs:551` の `report_cache_bytes` は `None` を「この計測コードが読める版では読めなかったためスキップ」と出す——issue の「読めない版と報告する」はこの既存の出力で満たされる（新しい出力は足さない）。

## 関連するファイル・シンボル（grep で実在を確認済み）

| ファイル | シンボル | 扱い |
|---|---|---|
| `snotra-core/src/indexer/cache.rs` | `IndexCacheV10`（185）、`INDEX_V10`（65）、`INDEX_WIRE_SINCE`（73）、`INDEX_CACHE_VERSION` の doc（55〜56）、`index_built_at_in` の doc（359〜361）、`use std::borrow::Cow`・`NameArena` の import、旧版の分岐のコメント（1219〜1226） | 型・定数を消し、doc を直す |
| `snotra-core/src/indexer/cache/breakdown.rs` | v7〜v10 の分岐（291〜318）、`EntryRepr::Tree`、`CacheByteBreakdown::rows` の doc、import | 分岐と variant を消す |
| `snotra-core/src/indexer/cache/tests.rs` | `index_cache_binary_roundtrip`（13）、`index_cache_on_disk_format_is_stable`（149）、`golden_fixture`/`GoldenFixture`（82〜139）、`GOLDEN_V10` とその doc（261〜283）、`GOLDEN_V7/8/9` の doc、`breakdown_still_reads_the_frozen_v7/8/9`、v4/v2/v3 のテストの `IndexCacheV10` を使う assertion（505・1623・1652）、`load_cache_in_reports_the_version_it_actually_read`（1703） | 後述 |
| `snotra-core/src/indexer/cache/tests/v11.rs` | `frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten`（65）、`golden_v11_bytes`（283、`golden_fixture` を使う）、`breakdown_still_reads_the_frozen_v10`（358〜366） | v10 の内訳テストを「読めない」へ |
| `snotra-core/src/index_tree.rs` | `NameArena` の serde（307〜347）と doc（96〜125）、`TreeColumns`（354〜363）、`OwnedTreeColumns` の doc、`IndexTree` の doc（501〜510）、`from_parts`（563〜611）、`columns`（640〜660）、`empty`・`into_columns` の doc、`tree_shape_valid` の doc（51〜56）、テスト `arena_wire_format_is_identical_to_vec_of_string`・`corrupt_length_prefix_fails_instead_of_preallocating`・`empty_arena_roundtrips_and_reports_zero_len` の postcard 部分・`from_parts_accepts_*`・`from_parts_rejects_*`・`Parts`/`healthy_parts` | 消す・doc を移す |
| `snotra-core/src/str_arena.rs` | `//!`（13〜29）、検知器 2 本の doc | 根拠を v6 へ書き換える（実装は残す） |
| `snotra-core/src/search/tests/path.rs:483` | `tree.columns().parent` | `TreeNodes::parent_of` へ置き換える |
| `snotra-core/src/search/path_store.rs:622〜624` | `adopt` の doc の「テストの `IndexTree::from_parts` は検証する」 | 直す |
| `snotra-core/src/indexer/colfile.rs:21` | `//!` の「`IndexTree::from_parts` と同じ条件」 | `tree_shape_valid` を指す |
| `snotra-core/src/search.rs:151` | `kana_lower_names` の doc の「v10 の postcard には載らなかった」 | 消す |
| `snotra-core/CLAUDE.md:90` | 「postcard の旧版（v2〜v10）を読む型は残す」 | v2〜v6 と `str_arena` の serde に直す |
| `PERFORMANCE.md:1892` | 「この一致を守るのは … `arena_wire_format_is_identical_to_vec_of_string`」（現在形の主張） | 撤去の注記を添える |

## 再利用できる既存のパターン

- 撤去した計測コードの記録への注記: `PERFORMANCE.md:551`「この節の計測コードは撤去済みである（…節）」。
- ツリーの不変条件を壊した入力で確かめるテストは、`indexer/colfile/tests.rs` に条件ごとに揃っている（`rejects_a_parent_that_is_not_earlier`・`rejects_aux_out_of_the_table`・`rejects_a_chain_as_deep_as_the_cap`・`rejects_an_empty_table`・`rejects_short_columns`）。`from_parts_rejects_each_broken_invariant` を消しても、`tree_shape_valid` の 4 条件と列の長さは、製品の読み込み経路（`colfile::parse`）で 1 本ずつ検査され続ける。
- `built_at` が先頭にあることの検知: 現行版（列ファイル）では `colfile/tests.rs` の `built_at_sits_right_after_the_header_as_a_varint` が持つ。

## 技術的な制約

- **`GOLDEN_V10` のバイト列は残す。** v10 の cache-miss テスト 2 本（`v11.rs:65` と `tests.rs:1703`）が入力に使い、受け入れ条件は「v7〜v12 の cache-miss のテストが緑のまま」を求める。消すのは、それを**書く**テスト（`index_cache_on_disk_format_is_stable`・`IndexCacheV10` と `from_parts`/`columns` を使う）と、それを**内訳で読む**テストである。v10 は #1563 まで製品が実際に書いていた版なので、定数の doc を「新出力の凍結（forward-stability）」から「v11 化の前に実際に書かれていた v10 のバイト列」へ書き換える。`GOLDEN_V7/8/9` の doc は「`GOLDEN_V10` との差は版のバイトだけ」と書いており、そのまま成り立つ。
- **v4/v2/v3 のテストの `IndexCacheV10` を使う assertion は、ヘッダの版の不一致だけで `Err` になっていた（空虚）。** `try_deserialize_with_header` は版を照合する（`binfmt.rs`）ので、v2/v3/v4 のバイト列を版 10 で読めば中身によらず落ちる。置き換え: v2 のバイト列を版 2 の `IndexCacheV3` として、v3 のバイト列を版 3 の `IndexCacheV4` として読ませ、フィールドが足りずに落ちることを確かめる（中身の形を見る）。v4 → v5 の assertion は、postcard の `from_bytes` が末尾の余りを許すなら形で落とせないので消す（⚠️ 未確定欄で確かめる）。
- `golden_fixture` は v11 の golden（`golden_v11_bytes`）の入力として残る。返す値のうち v11 が使うのは `entries` だけなので、`entries` だけを返す形へ縮める。
- `EntryRepr` は `Tree` を消すと `Flat` 1 つになる。1 variant の enum を残さず、`&[AppEntry]` を直接受ける形へ畳む。
- 版の定数 `INDEX_V10` / `INDEX_WIRE_SINCE` は撤去後に参照が 0 になる（`dead_code` で clippy が落ちる）ので消す。テストが版 10 を書くところ（無い見込み）はリテラルか `GOLDEN_V10` のヘッダを使う。
- `from_parts` の doc が持つ「壊れた列の 4 つの帰結」は、`cache.rs`（`IndexCacheV10` と共に消える）・`path_store.rs`・`colfile.rs`・`IndexTree` の doc から参照されている。正本を `tree_shape_valid` の doc へ移し、参照を付け替える。
- `sorted_by_path` を検証しない非対称の記述（`from_parts` の doc）は、v10 の読み込みにだけ当たる話。列ファイルでは `sorted_prefix_len` を検証する（`colfile/tests.rs` の `rejects_sorted_prefix_longer_than_the_index`）ので、移さずに消す。

## 未解決の疑問

- postcard 1.x の `from_bytes` は末尾の余りを許すか（v4 → v5 の assertion を置き換えられるか）。→ 許す（3b）。
- `NameArena::with_capacity` などが serde を消した後も他から使われるか（`search/build.rs:148` が使う → 残る）。`NameArena::new` / `Default` の doc の「構築は … [`Deserialize`] を通る」は直す。
- `PERFORMANCE.md` の 1542・1608・2073 行の `index_cache_on_disk_format_is_stable` の言及は過去の時点の記録（その時点で緑だった）であり、直さない。1892 行は「守るのは … である」と現在形で検知器の所在を述べているので注記する。

## 敵対的調査（3b）の所見と採否

出所: `workspace/adversarial-1597.txt`（sonnet 1 体。実リポジトリは無変更で、変異は scratchpad の複製に当てた）。

### 壊せた項目

- **A1 「`GOLDEN_V10` は残す」は必要ではない** → 採る。主も、版の 1 バイトを 10 に替えた `GOLDEN_V9` が `GOLDEN_V10` とバイト一致することを実測した。issue のとおり定数を消し、cache-miss のテストは `GOLDEN_V9` の版を差し替えて作る（`with_current_version` と同じ作法）。「技術的な制約」の「`GOLDEN_V10` のバイト列は残す」はこれで取り下げる。
- **A2 `from_parts` の列長不一致の代わりは `rejects_short_columns` ではない** → 採る。`entries.len() != n` を消す変異で落ちたのは `rejects_an_entries_column_short_by_one_entry` だけだった。列ファイルは 1 本の `CompactEntry` 配列なので、is_folder/parent/aux の間の不一致は表現できない。製品経路で各条件が検査されるという結論は変わらない。
- **A3 漏れた散文** → 採る。`indexer.rs` の `IndexMaterial::from_untrusted` の doc（`from_parts` を 2 回名指す）、`index_tree.rs` の `extend_with_roots` 内のコメント（`empty` / `build` / `from_parts`）。`snotra-core/CLAUDE.md` の手順 7(a)「`cache_byte_breakdown_in` のチェーン」は、直前の版を受け取る側として今も意味を持つ（v12 で v11 の分岐を足した前例どおり）ので変えない。
- **A4** `GOLDEN_V7/8/9` の doc が `breakdown_still_reads_the_frozen_v*` を名指す → 採る（書き換えたテスト名へ直す）。

### 壊せなかった項目

- `NameArena` の serde は v2〜v6 から使われない。
- `LowerNameColumn` / `LowerFileColumn` の serde は製品の v6 と内訳の v6 分岐が使う（撤去できない）。
- postcard 1.2.0 の `from_bytes` は末尾の余りを許す（版 4 の `IndexCacheV5` として v4 を読むと成功した）。ゆえに `tests.rs` の v4 → v5 のコメント「末尾の `normalized_keys` が残るため失敗する」は偽で、assertion は消す。
- v2/v3/v4 の `IndexCacheV10` の assertion は版の不一致で落ちる空虚な検査である。
- 撤去後に `INDEX_V10`・`INDEX_WIRE_SINCE`・`TreeColumns`・`columns`・`from_parts` の参照は 0 になる。`Cow` の import は V10 だけが使う。
- 開発機の実 `index.bin`（`%APPDATA%\Snotra\index.bin`・`SNOTRA_CONFIG_DIR` 未設定）は v12 だった。最新リリース v0.21.0 も v12 を書く（主も `git show v0.21.0:snotra-core/src/indexer/cache.rs` で確認。v0.20.0 は v10）。v10 を測る用途は残っていない。

### ⚠️ の扱い

- D1（過去リリースを基準にする将来の A/B で v7〜v10 が測れない）→ 受け入れる。v10 を書くのは v0.20.0 以前で、v0.21.0 以降を起動すれば cache-miss で v12 へ書き直される。計測コードの doc に「v7〜v10 は読めない」と書く。
- D2 → A1 で決着（issue どおり消す）。
- D3 → A3 のとおり変えない。
- D4・D5 → 実装時の検証（clippy・テスト・変異）で確かめる。
- v2/v3 の assertion は置き換えず消す（置き換えは誰も求めていないテスト設計であり、v2/v3 の読み込みは `load_cache_in` 経由のテストが別に持つ）。
