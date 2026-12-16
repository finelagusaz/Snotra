# plan-review (Step 2・独立): #1640 永続化/フォールバック連鎖 と インターフェース/DRY

対象: workspace/plan.md（branch perf/rederive-derived-columns・origin/main 0bf45aa）。
実施: ソースの読解のみ（コンパイル・テストは走らせていない）。

## 要対処

1. **`parse_version` の `retired_ok` が `rederive_plan` と別の宣言になっており、「次の版上げは宣言を直すだけ」が偽。**
   `colfile.rs:411-415` は `match version { INDEX_CACHE_VERSION => retired == 0, INDEX_V12 => ..., _ => false }`。計画は v11 を v12 の腕へ足すだけ（計画「変更するファイル」colfile.rs）。次の版上げ（v14）で `INDEX_CACHE_VERSION` が 14 になると、v13 は `_ => false` に落ち、`rederive_plan(13)` が `Some` でも `parse_version` が `None` を返して黙って cache-miss（全走査）になる。壊れ方は安全側だが、#1640 の目的（宣言 1 か所）を満たさず、テストでも検出されない（v13 の凍結バイト列はまだ無い）。
   対処案: `retired_ok` を版の判定で書く（kana のマスクの列を廃止した版 `KANA_RULES_SINCE` 未満なら `retired == 0 || Some(retired) == n.checked_mul(8)`、以上なら `retired == 0`）。`rederive_plan` の範囲内の版が `parse_version` で必ず受理される、という対応を 1 本のテストで固定する（`for v in INDEX_V11..INDEX_CACHE_VERSION` で版の欄を差し替えた GOLDEN_V11 が `parse_version` を通る）。この対応テストは、下限・上限の定数を足したとき腕の足し忘れで赤になる。
   併せて、チェックリスト 3 の「その版の `parse` を残す」をこの形に合わせて書き直す。

2. **「見直し忘れで旧い意味の列が現行版になる経路が無い」（計画の未確定 2 つ目）は言い過ぎ。**
   `rederive_plan` の `version < *_RULES_SINCE` は、規則を変える版上げで `*_RULES_SINCE` を新しい版へ直した場合にだけ働く。規則を変えて `INDEX_CACHE_VERSION` だけ上げ、`*_RULES_SINCE` を直し忘れると、直前の版は `names:false, kana:false` となり、旧い意味の列がそのまま現行版として書き戻される（#1593 が防いだ型の失敗）。版ごとの列挙より忘れにくくなるだけで、忘れる経路は残る。
   対処案: 主張を「忘れにくい」へ弱める。可能なら定数の組を 1 か所の宣言（doc に「規則を変えたらここを現行版へ」）にし、`const _: () = assert!(NAME_RULES_SINCE <= INDEX_CACHE_VERSION && KANA_RULES_SINCE <= INDEX_CACHE_VERSION)` を置く（未来の値を書いても版が追いつくまでコンパイルが通らないようにする）。AGENTS.md 検証の作法「保証を宣言する文の隣に保証されていないものを置かない」に当たる。

3. **変異「`any_name_has_path_sep` を持ち越す」は、計画のテストでは赤にならない。**
   `SearchEngine.any_name_has_path_sep` は `search.rs:181` の private フィールドで、`search` 外から読む口が無い（`grep any_name_has_path_sep` で `indexer/` から読めるのは `EngineColumns` の同名フィールドだけ。`colfile/tests.rs:180-208` が使う）。計画のテスト `stale_derived_columns_...` は `Parsed`（書いたファイル）と engine を比べるが、このフラグは列ファイルに持たず、parse が測り直すので、書き戻した後のファイルを比べても持ち越しは見えない。
   対処案: (a) `rederive_derived_columns` を直接呼ぶ単体テストで `out.any_name_has_path_sep` を検査する。B の名前の接尾辞に `¥` を使い（`v11.rs:40-47` の `a¥b` と同じ手）、A には区切りが無い入力で、持ち越すと真・導き直すと偽になる組を作る。(b) 変異の一覧からこの項を外すか、「持ち越すと真が残る＝速さだけが落ちる（結果は変わらない）」と明記する（`cache.rs:1168` の v12 の説明と同じ向き）。

4. **bit1 を「落とす」向きがテストの入力で起きない。**
   計画は B を「名前に接尾辞を付けた同じパスのエントリ」から建てる。接尾辞を全件に付けると、B の bit1 は全件偽・A の bit1 は（名前＝ファイル名成分のもの）真となり、立てる向き（偽→真）しか試さない。計画本文は「落とすほうも含む」と書くが、落とす向き（`with_file_name_is_lower_name(false)`）を外す変異は赤にならない。
   対処案: B に、接尾辞を付けないエントリ（B で `SameAsLowerName`＝真だが、A では偽になるもの）を混ぜる。A の表示名だけを差し替える作りなので、B の側のエントリ名を A のファイル名成分と一致させ、A の側は別名にする。`with_file_name_is_lower_name` の引数の真偽の両方を使うことを、変異（常に真・常に偽）の両方で確かめる。

5. **`TreeNodes` の 3 つ目の実装を足すが、その文言を直す対象に `index_tree.rs` が入っていない。**
   `index_tree.rs:17`「記憶域の並べ方は 2 通りあるが」、同 319 付近の doc「実装は 2 つある（`IndexTree` と `PathStore`）」が偽になる（`grep -n TreeNodes` で実装は `index_tree.rs:474` と `search/path_store.rs:498` の 2 つ）。計画の「変更するファイル」に `snotra-core/src/index_tree.rs` を足す。

6. **旧い規則の記述が残る箇所（計画の列挙に無いもの）。** `git grep` で確認した。
   - `snotra-core/src/indexer/cache.rs:62-66`（`INDEX_V12` の doc「kana だけを建て直して読む」＝宣言を引く形へ）、同 `:368`（`CachedEntriesMiss::Older` の doc「設計上読まない版（v6 分岐の手前）」）、同 `:1202-1210`（「v7〜v11 は読まない」の長いコメントと、その中の「v11 は導き直して書き戻せるが…分岐を置いていない」）、同 `:1117-1120`（`load_cache_in_with` の doc「`migemo_enabled` が効くのは書き戻しだけ」は v11 の kana でも当たるので確認）。計画は `//!`・`write_back_engine_in`・`upgrade_legacy_cache_in`・`BuiltAt`・`LoadCacheResult`・`LegacyRead` を挙げているが、上記の 3〜4 か所は挙げていない。
   - `snotra-core/src/indexer/colfile.rs:399-402`（`parse_version` の doc「受け付けるのは現行版と v12 だけ」）。計画は `retired_ok` と `//!` だけ。
   - `snotra-core/src/indexer/cache/tests.rs:1186-1188`（「製品は v7〜v11 を読まず」）、`:1608-1610` のコメント、`:2214` のモジュール doc、`tests/v11.rs:1` の `//!`「旧版（v10・v11）の cache-miss」（計画は `v11.rs` の `//!` は挙げているが tests.rs:1186・2214 は無い）。
   - `snotra-core/CLAUDE.md:92`「製品は v7〜v11 を読まない」（計画は挙げている）。
   - `snotra-core/tests/memory_footprint.rs:308`「製品が読まない版」。v11 はヒットするようになる（`cache_hit` の分岐に入り、旧版の表示）ので、文言の訂正は不要だが、計画に「確認した」と書く。
   `governance:check` で拾えるかは未確認。

7. **チェックリスト 7(c)「直前の版の凍結バイト列を `load_cache_in` 経由で読むテスト」。** 計画の `frozen_v11_is_rederived_and_written_back` は `load_cache_in_with`（migemo を振る形）で読む書き方になっている（既存の v12 テスト `v11.rs:540` 付近と同じ）。`load_cache_in`（migemo 無効固定）も 1 件通す。version 報告のテスト（tests.rs:1597）は `load_cache_in` を使うので、そちらが満たしている。要対処というより確認項目。

## 軽微

- **永続化の読み方は、読んだ範囲では正しい。** 現行版の分岐の直後に 1 本置き換える形で、`peek_version` を `rederive_plan` で引く（`cache.rs:1135`・`:1173` の形）。壊れた版・`config_hash` 違いは `parse_version(..)?`／`config_hash != ..` の `None` で、どちらも書き戻しより前（`cache.rs:1175-1180`）。`Write` のみ `write_back_engine_in`（`INDEX_WRITE_LOCK` をその中で取る・`cache.rs:1023-1040`）。`built_at` は `parsed.built_at` を持ち越す。`version` は読んだ版、`upgrade_save` は `Skip` で `None`、`Write` で `Some`。v12 の挙動は `names:false, kana:true` で、既存の「`set_kana(false)` → `set_kana(migemo)`」と一致する（`cache.rs:1180-1182`）。
- **導き直す対象の母集団は足りている。** `EngineColumns` の 10 フィールド（`colfile.rs:80-93`）のうち、導かれるのは `lower_names`・`lower_file_names`（LF_SAME ビット込み。`LowerFileColumn::push(slot)` が持つ）・`char_masks`・`file_name_char_masks`・`kana`・`any_name_has_path_sep`、加えて `entries.flags` の bit1（`CompactEntry` の `flags`・`pad` は `pub(crate)`〈`path_store.rs:97-99`〉なので `with_file_name_is_lower_name` は Copy の値を返す小さなメソッドで済む）。`names`・`table`・`sorted_prefix_len`・`entries.parent/aux/bit0` は非派生。`sort_entries_canonical` は生の値で並べるので並びは変わらない（research.md の確認と一致）。`plain_segment_bits`（`path_store.rs:1066`）は `from_parts` が `entries/names/table` から測るので、導き直しの対象ではない。
- **`names` と `kana` の順序依存。** `rederive` は kana を `None` にするので、`plan.names && !plan.kana`（定数を逆に置いた場合）でも `set_kana(migemo)` が建て直す。宣言の不整合で壊れない。`NAME_RULES_SINCE <= KANA_RULES_SINCE` の関係は要対処 2 の assert に足せる。
- **DRY。** `DerivedColumnsBuilder` は `derive_columns`（`columns.rs:105-142`）と `rederive` の 2 か所が使い、`extend_with_path_entries`（`build.rs:668-710`）は積み先が `SegVec<u64>`・`paths` の bit1 で形が違うため別のまま、という計画の整理は妥当。ただし「4 列の積み方の 1 本化」は、PATH の追記の写しが残るので正確には「2 本→2 本」（`derive_columns` と `rederive` が 1 本に束なり、`extend_with_path_entries` が残る）。計画本文の表現を「PATH の追記を除き」へ。`build.rs` の `wave1_from_tree` の戒め（ツリー専用の導出を書き起こさない）は、導き直しが `derive_entry_collapsed` を通すので守られる。
- **可視性。** `rederive_derived_columns` は `indexer/columns.rs`（`mod columns;` は `indexer.rs:17` で非公開）にあり、呼ぶ `cache.rs` は `indexer` の子なので `super::columns::` で届く（`indexer.rs:30` の `pub(crate) use columns::{derive_columns, ..}` に足すか、パス指定で足りる）。`EngineColumns` は `pub(crate)`（`colfile.rs:80`）で `indexer::columns` から参照できる。`columns.rs` が `colfile` に依存する向きは、`colfile` が `columns` を import していない（`colfile.rs:39-43`）ので循環しない。`impl TreeNodes for EngineColumns` を `colfile.rs` に置くのは、型の所在と揃っていて妥当。`TreeNodes::table_str`/`node_count`（`index_tree.rs:331-333`）も要る（`table` は `Vec<Box<str>>`、`node_count` は `entries.len()`）。
- **全件の `AppEntry` を持たない。** 1 件ずつ `raw_path_into(&cols, &mut path, i)` → 一時の `AppEntry` → `push`（`snotra-core/CLAUDE.md:112` の規則に当たらない形）。`rederive` が `cols` を読みながら新しい 4 列を積み、最後に `cols` を分解して `entries` だけ所有へ写す。借用の順序（読み終えてから分解）を実装で守ること。
- **frozen v11 のテストの不動点について。** `GOLDEN_V11` は現行規則でも同じバイト列（`v11.rs:316,327` が版の欄だけ差し替えて現行の出力と比べる）なので、`frozen_v11_is_rederived_and_written_back` は導き直しを外しても緑になる。計画のセルフレビューがすでに認めており、旧い意味の検出は `stale_...` が持つ分担は正しい。`stale_...` の期待値 A は `derive_columns`→`assemble` の経路で、導き直しは `raw_path_into`→`DerivedColumnsBuilder` の経路。ただし両者が同じ builder と `derive_entry_collapsed` を通るので、builder 自体の誤りは両方に出て一致する（不動点）。builder の規則（畳み・bit1）は既存の `derived_masks_come_from_the_uncollapsed_strings` などが持つが、`stale_...` に、手で書いた期待値（例: 全角英字・`µ`・大文字の拡張子の `lower_name` のリテラル）を数件混ぜると、builder の取り違えも拾える。
- **`stale_...` の Skip 側。** `Skip` は engine を返すだけで `Parsed` が無いので、`assert_same_columns_except_kana(&Parsed, &Parsed)` へ渡すには、engine を `colfile::write`（`columns_ref`）で書いて parse し直すか、`ColumnsRef` を比べる形にする。書き方は未記載。
- **前提確認テスト。** 「A と B で照合用の名前と bit1 が食い違う件がある」前提は要対処 4 の入力で bit1 の両向きを数える形にする（件数を 1 件以上、と書く）。
- **`PERFORMANCE.md`・`SPEC.md` 88 行目。** 計画どおり SPEC は変えなくてよい。裁定コメントの「persistence-check の文言」は、現行 SKILL.md の 40-50 行に該当文が無い（`旧バージョン用フォールバック構造体`・`新 → 旧のフォールバックチェーン`）ことを確認した。導き直しとは矛盾しない。

## 未検証

- `cargo check -p snotra-core --tests --target x86_64-pc-windows-gnu` は走らせていない（読解のみ）。特に `columns.rs` から `colfile::EngineColumns` を使う依存の向き、`raw_path_into(&cols, ..)` の借用・`SegVec` の所有への写し（`SegVec::from_vec(Vec<CompactEntry>)`）の型は、コンパイラで確かめていない。
- 凍結 v11 の「kana の節あり」の形（`GOLDEN_V11_KANA`）が、`parse_version` の `retired == n × 8`（件数 4・32 バイト）で通ること、`kana_of` が `Some(Some(..))` を返すこと。research.md の目次の確認に頼っている。
- 実データ規模（HAL9000 約 170 万件）の費用。計画が範囲外としている（PR 本文に「測っていない」と書く）。`entries` を所有へ写す分（件数 × 12 B）が S に乗る見積もりは、計画の数字の転記で、再計算していない。
- `cargo test` は Linux で走らない（`scan.rs` の `std::os::windows`）。変異注入（4 件）の赤・緑は実行していない。要対処 3・4 の変異は、現行の計画の入力では赤にならない見込み（読解による）。
- `governance:check` が `index_tree.rs` の `//!` や `memory_footprint.rs` の文言を拾うかは未確認。
