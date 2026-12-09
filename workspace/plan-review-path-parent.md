# 独立導出レビュー: issue #1631（パスクエリの照合を親フォルダの状態の引き継ぎにする）

- 対象 issue: #1631「perf: パスクエリの照合を親フォルダ単位にし、葉のフルパスを組み立てない」
- 基準: ブランチ `perf/path-query-parent-state`、`git rev-parse HEAD` = `9f99c8617f8ddffe81ac08e5861d7a77e8fb464d`（実測）。`git status --short -- snotra-core formal docs SPEC.md PERFORMANCE.md` は空（実測）
- 計画書（`workspace/plan.md`・`research.md`）は読んでいない。途中で `ls workspace/` を 1 度打って権限判定に拒否された（ファイル名も中身も見ていない）。この成果物は、issue 本文とコードだけから導いた。
- 行番号は読んだ時点のもの。引用はシンボル名を主にする。

---

## 1. 変更が要るファイルとシンボル

### 1.1 製品コード

| ファイル | シンボル | 何をするか |
|---|---|---|
| `snotra-core/src/search/scoring.rs` | `SearchEngine::score_one_entry`（パスマッチの分岐。`with_normalized_key(...)` の中の `plan.path_finder.as_ref().and_then(...)`） | いまは「名前・kana が全滅」かつ `path_query` が Some なら、**無条件に** `with_normalized_key` でキーを組み、`path_finder.find(compose_for_path_match(key))` で位置を取る。新方式では、位置を「親の状態 + 自セグメント」で先に決め、**一致しなければキーを組まずに `None`**。一致したら `history.may_hit` を経て、当たりうるときだけキーを組んで履歴 3 種を引く（`finish(base, 0, 0)` の早期 return を、名前一致と同じ形でパス一致にも使う）。 |
| 同上 | `with_normalized_key`、`PATH_MATCH_BUF`（thread_local）、`score_tier::PATH_BASE` / `PATH_POS_CAP` | `with_normalized_key` は履歴照合と `recent_history` のために残る。`PATH_MATCH_BUF` は根のキーの合成にまだ要る（根はフルパスを持つので `find` が残る）。スコア式 `(PATH_BASE - min(pos, PATH_POS_CAP)).max(1)` は変えない。 |
| 同上 | `HistoryLookup::may_hit` | 呼ぶ場所が増える（パス一致の後）。中身は変えない。 |
| `snotra-core/src/search/path_store.rs` | `PathCursor`（`buf` / `stack: Vec<(u32, u32)>` / `generation`）、`PathCursor::normalized`、`PathCursor::append`、`with_cursor`、thread_local `CURSOR` | 段ごとにパス照合の状態を持たせる（例: 段のキーでの一致位置 `Option<u32>`。非 ASCII の段があるなら、段ごとの**合成後**の長さ／合成済みバッファも要る。§3.2）。状態は needle に依存するので、**どのクエリの状態かを示す識別子**を `generation` と並べて持つ（§3.6）。葉を積まない（遅延して積む）なら、`normalized` の「外れ」分岐（いまは根から作り直す）を「`stack` に載っている最も深い祖先から書き足す」形へ変える（§3.5）。 |
| 同上 | `PathStore::push_own_segment`、`push_segment`、`PathStore::key_tail_into` | 葉の `starts_with` のために「自セグメントを小文字化して（必要なら合成して）書く」口が要る。`key_tail_into` が既に「フルパスを組まずに自セグメントを書く」形を持つ（`HistoryLookup` 用）ので、それと同じ規則を通す（別実装を足さない・`snotra-core/CLAUDE.md` L43）。 |
| `snotra-core/src/search/query_plan.rs` | `QueryPlan`（新フィールド。例: `path_query` を最後の `\` で割った `head\` と `tail`、または分割位置）、`prepare_query_plan` | 分割は検索 1 回に 1 度だけ作る（`path_finder` と同じ規律・#1281）。`path_finder` は根の照合に残る。`search/tests/basic.rs` L494 が `plan.path_finder.is_some()` を見ている。 |
| `snotra-core/src/index_tree.rs` | `push_separator`（読むだけ。変えない） | 区切りの入れ方の唯一の正本。新しい状態遷移の「`P\`」はこれと同じ規則（直前が `\` なら足さない）で作らなければならない（§3.1）。 |
| `snotra-core/src/search.rs` | `SearchEngine::search_with_options` の fold、`recent_history` | たぶん変更不要（`score_one_entry` の中で閉じる）。ただし、クエリ識別子をカーソルへ渡す方式によっては fold-init か `QueryPlan` の構築で採番が要る。`recent_history` は同じ thread-local カーソルを使うので、状態を持たない段を積む（§3.6）。 |

### 1.2 テスト（足す・直す）

- `snotra-core/src/search/tests/path.rs`
  - **差分の検知器（新設）**: 旧方式（キーを組んで `find`）を `#[cfg(test)]` の参照実装として残し、合成 fixture の全エントリで「一致の有無と `pos`（`PATH_POS_CAP` で丸める**前**）」が一致することを、順・逆順・乱順の 3 通りで確かめる（`path_store_cursor_matches_full_rebuild` と同じ形）。fixture に要る形は §3 の各項（ドライブ直下の根 `c:\`、UNC 根 `\\server\share`、空セグメント、NFD の段、非 ASCII の段、`¥` を含む名前、PATH マージの根、深さの違う兄弟が間に挟まる並び、needle が `\` で始まる・終わる・`\\` を含む、needle の `head\` が複数段にまたがる）。
  - **実データの等価（新設・`#[ignore]`）**: `skipping_name_scoring_changes_nothing_over_real_index` と同じ形で、`(name, path)` 列を順序ごと比べる。比較相手を作る口（旧経路を強制するフラグ）が要る。
  - 既存の `path_store_cursor_matches_full_rebuild` / `path_store_cursor_discards_chain_across_stores` / `path_store_cursor_matches_normalize_entry_key_over_real_index`: 遅延して積む形にするなら、`normalized` の出力が 1 バイトも変わらないことをこれらが守る。乱順の系列に「葉を飛ばした後でその子が来る」形を足す。
  - rayon の分割（`MIN_PAR_CANDIDATES` = 512 を超える件数）で、塊の先頭がチェーンを持たない経路を通る fixture。
- `snotra-core/tests/search_allocations.rs`: `path_query_full_scan_does_not_allocate_per_entry`・`path_query_composing_nfd_paths_does_not_allocate_per_entry` が、段ごとの状態・合成バッファの追加で 1 件ごとの確保を生まないことを守る（既存のまま通ればよい。落ちたら設計を直す）。
- `snotra-core/tests/path_query_cost.rs`: **issue の受け入れ条件は「結果の digest が全行で一致」と書くが、このファイルには digest を出す口が無い**（`digest` は 0 件。`hash`/`Hasher` の出現は L296 のコメントと L400 の `compute_config_hash` だけで、結果を畳む処理ではない）。出力は件数と分位点だけ（`sample_frame_cost`）。digest を出すのは `tests/match_cost.rs`（L96-153）で、その `REAL_QUERIES`（L63-83・19 本）のパスクエリは `c:\`・`c:\users\`・`\bin\` の 3 本で、**0 件のパスクエリ（`\zzz-no-such-path\`）は無い**（0 件は名前の `qqqq` だけ）。`path_query_cost.rs` に digest を足すか、`match_cost.rs` に 0 件のパスクエリを足すかを決める必要がある。
- `snotra-core/src/search/tests/performance.rs` の `bench_fuzzy_path_query_scaling`（L182）と `snotra-core/tests/search_frame_cost.rs`: パス区切りを含むクエリを持つ計測コード。変更は要らないはずだが、比較の基準として読む候補。
- `snotra-core/src/search/scoring/tests.rs`（`snotra-core/CLAUDE.md` L19 が名指す private 関数のテスト）: L120 `formal_model_cases_match_current_functions` と L141 `write_formal_model_cases`（`#[ignore]`）が `model-cases.txt` を作る。新しい定理の関数を `CheckModels.lean` で照合するなら、ここの `render_cases` に足す。private な新関数（状態遷移・分割）の単体テストの置き場所もここ。
- `formal` に対応する Rust のテスト（`premise_` で始まる検知器。§1.3）。

### 1.3 formal

`formal/CLAUDE.md`「使う場所の基準」の 3 条件はすべて満たす: 入力（パス・needle）に上限が無い／破れても位置やスコアが黙ってずれるだけ／外部ライブラリの変換（memchr の `Finder::find`、icu_normalizer の NFC）をまたぐ。ゆえに新しい定理ファイルを置く対象と読む。

- 新設（名前は例）: `formal/Snotra/Search/PathParent.lean`。`formal/Snotra.lean` の import と、`formal/CheckAxioms.lean` の `canaryTheorems` へ足す。
- 主定理: 親のキー `P`（合成後）、子セグメント `c`、needle `n`（`\` を 1 つ以上含む）について、「`find n (P ⊕ c)` = 親の状態と `c` の接頭辞判定から決めた値」（`⊕` は `push_separator` の規則）。
- `Premises` に要る仮定と検知器（案）:
  - (find は最左) memchr `Finder::find` が最左の一致位置を返す → `契約:`。
  - (NFC は `\` で割れる) `NFC(x\y) = NFC(x)\NFC(y)` → `検知器: premise_...`。**「NFC が `\` を生まない」だけでは足りない**。要るのは、`\` の直前の字と `\` が合成しないこと、`\` の直後に来る字（結合文字を含む）が `\` と合成も並べ替えもしないこと、NFC が `\` を生まず消さないこと、の 3 つ。検知器は「`\` の両側に 1 字ずつ置いた全コードポイントの組」で `NFC(a\b) == NFC(a) + "\" + NFC(b)` を測る形にする（`path_match_sides_agree_on_composing_pairs` と同じ規模の全数）。ASCII でも `<` `=` `>` は U+0338 と合成する（`≮` など）ので、「ASCII の記号は合成しない」と想起で済ませない。
  - (非根の段は `\` を含まない) → `検知器: premise_...`。根拠は `index_tree.rs` の `resolve_one`（`tail` は最後の区切りより後、`name` はその接頭辞、`ext` はその残り）。§3.4。
  - (needle は `\` を含む) `path_query` が Some なら `\` を含む → `検知器: premise_...`。
- 反例の定理: 「`\` を含まない needle」「`\` を含む非根の段」では主定理が偽になることを置く（`SkipName.lean` の `needle_sep_necessary` の形）。
- `-- 対応:` 行: 写した関数（新しい状態遷移の関数、`push_separator`、`compose_for_path_match`、分割を作る関数）。`CheckModels.lean` と `model-cases.txt` は、写した関数が実行できる形なら足す。
- **既存の `-- 対応:` の母集団**（`grep -rn "対応:" formal/Snotra` で全 15 行を実測）:
  - `Indexer/Keys.lean`: `indexer/keys.rs` の `normalize_entry_key_into`・`normalize_file_name_key_into`
  - `Search/Prefilter.lean`: `scoring.rs` の `latin_mask_passes`、`query.rs` の `char_bitmask`・`name_char_mask`・`file_char_mask`
  - `Search/SkipName.lean`: `scoring.rs` の `match_score_single_cached`・`fuzzy_match_score`・`matcher_config`・`utf32_haystack`・`skips_name_match`、`query_plan.rs` の `matcher_inputs`、`search.rs` の `names_have_path_sep`、`query.rs` の `contains_path_sep`・`is_path_sep`
  - 変更予定のシンボル（`PathCursor::normalized`/`append`、`push_segment`、`push_own_segment`、`key_tail_into`、`push_separator`、`compose_for_path_match`、`score_one_entry`、`prepare_query_plan`）は**どれも名指されていない**。ゆえに、これらだけを触る限り既存の指紋は赤にならない。赤になるのは、§3.4 で前提に `names_have_path_sep` を使う形にしてそれを変えたとき（`SkipName.lean`）、または `query_plan.rs` の `matcher_inputs` を触ったときである。
- **既存の `premise_` 検知器**（`grep -rn "fn premise_" snotra-core/src` で実測）: `indexer/path_env/tests.rs` L375 `premise_path_key_char_properties`、`search/tests/basic.rs` L861 `premise_fuzzy_matcher_compares_without_case_folding`、`search/tests/ranking.rs` L253 `premise_prefilter_needle_drops_alnum_only_behind_non_ascii`。NFC を区切りで割る性質を測るものは無い。

### 1.4 文書

- `docs/architecture.md`（L279-292 の `score_one_entry` の段の表と直後の段落）: 「正規化キーの組み立て」の走る条件（「名前でも kana でも一致しなかったパスクエリ」→ パス一致が成立し、`may_hit` が当たったときだけ）、「照合用の合成」「パスマッチ（部分文字列探索）O(フルパス長 × クエリ長)」の単価と条件（根だけが `find`、非根は段長ぶんの `starts_with` と `ends_with`）、「チェーンが外れたときだけ根まで辿り直す」の記述（遅延して積むなら変わる）。
- `snotra-core/CLAUDE.md` L43: 「照合側の `search/path_store.rs` だけは、性能のためにパスキーの規則を再実装している（一致は `path_store_cursor_matches_*` の 2 本が守る）」。合成を段ごとに当てる・段ごとの状態を持つ実装が増えるなら、再実装の範囲と、それを守る検知器の名前を直す。モジュール構成（L19）は `.rs` を足さない限り変わらない。
- `PERFORMANCE.md`: 新しい節（`\zzz-no-such-path\` の p50、`c:\`・`c:\users\`・`\bin\` が退行しないこと、結果の同一性）。**「却下: パスクエリの走査を前向き 1 パスへ替える（#1059・spike で反証・単価が削れなかった）」との違いを書く必要がある**——#1059 は KMP 状態をバイト単位で伝播する逐次 1 パスで、並列度を失って負けた。#1631 は並列の走査と `PathCursor` を保ったまま、段の境界の 1 点だけを見る。同節の「部分木スキップは測るまでもなく不可能」は #1631 でも偽にならない（#1631 は部分木を飛ばさない）が、「子孫は自分のセグメントの途中から新たに一致を開始できる」は、needle が `\` を含み非根の段が `\` を含まない前提の下では「最後の境界をまたぐ一致だけ」へ狭まる。新しい節から参照して区別する。「パスクエリの時間を 168 万件で区間に分ける（#1613・2026-12-08 計測・HAL9000）」の「組み立てが約 6.5 ms」も、新しい節の比較の基準として引く。
- `SPEC.md` §4.1 / §4.2: 挙動は変えない要求なので変更不要（検索結果を変えないことが受け入れ条件）。
- `docs/glossary.md`: パス・チェーン・カーソルの語は載っていない（grep で 0 件）。新しい語（例「親の状態」）を使い続けるなら足すかを判断する。
- `docs/build-commands.md` L276-279: 計測コマンドの行。`path_query_cost` に digest を足すなら説明を直す。
- `docs/development-principles.md`・`docs/design/`・`docs/adr/`: `PathCursor`・`パスマッチ`・`path_finder` で grep して 0 件（実測）。
- **変更で偽になりうるコード内の doc**（新方式の形によって変わる。計画の形が決まったら 1 つずつ判定する）:
  - `path_store.rs` の `//!`（L1-48）: 「全件走査に効く 2 つの最適化——`PathCursor` と `cmp_paths` の高速路——だけ」（3 つ目が増える）、「`PathCursor::normalized` — 履歴照合とパスマッチが使う」。
  - `PathCursor` の doc（L441-457）: 「外れたときは根まで辿って作り直す」（§3.5 で変えるなら偽）。
  - `with_cursor` の doc（L543-550。関数は L551）: 「正規化キーを得る経路はここ 1 本」「`with_normalized_key` が唯一の呼び出し元で、`score_one_entry` と `recent_history` が共有する」。
  - `scoring.rs` の `with_normalized_key` の doc（L128-142）と `score_one_entry` のコメント（L555-600 付近）: 「キーが要るのは 2 通りだけ: パスマッチ（name/file/kana 全滅かつパスクエリあり）と、マッチ成立後の履歴照合」「1 エントリにつき 1 回だけ詰める」「以降でキーを読むのは、パスマッチと履歴照合だけ」。
  - `scoring.rs` の `PATH_MATCH_BUF` の doc（L189-193）: 「`with_normalized_key` の `f` の中で借りる」。
  - `query_plan.rs` の `QueryPlan::path_finder` の doc（L69-71）と `//!`（L8-10「パスマッチは正規化キーへの Substring」）。
  - `tests/path_query_cost.rs` の `//!`（L3-4「全エントリの `normalized_key` に対する部分文字列検索が毎打鍵で走る」）。
  - `index_tree.rs` の `push_separator` の doc（L386-396「組み立ての向きをまたいで共有される唯一の規則」「索引側の正規化（`normalized_into` と `PathCursor`）」）と `//!`（L22-26「両者をまたいで共有されるのは `push_separator` の 1 行だけ」）。照合の状態遷移が区切りの規則を写すなら、この列挙に入る。

---

## 2. 壊してはならない不変条件と、既存の検知器

| 不変条件 | 既存の検知器 |
|---|---|
| 索引の形式（`index.bin`）を変えない。版は `snotra-core/src/indexer/cache.rs` L57 `INDEX_CACHE_VERSION = 12` のまま、列ファイルの列（`CompactEntry` 12 B・`NameArena`・`table`・`sorted_prefix_len`）を増やさない | `indexer/colfile/tests.rs` の `round_trip_is_a_fixpoint_with_and_without_kana`・`round_trip_keeps_every_element`・`mixed_body_and_tail_round_trip_keeps_element_order`・`path_separator_in_a_name_is_measured_not_read_from_the_file`（「測ってファイルに持たない」形の前例）・`rejects_*` 群、`indexer/cache/tests.rs` L59 `index_tree_raw_matches_frozen_v6_specimen`。**どれも「版を上げずに列を足した」ことは検知しない**（round trip は足した列ごと往復する）。形式を変えないことは、差分に `colfile.rs`・`cache.rs` が入らないことを目で確かめる |
| 新しい実測フラグを足すなら（§3.4 で `any_name_has_path_sep` 以外の前提を選ぶ場合）、ファイルに持たずロード時に測り直す | 前例の波及先: `search.rs` L167（`SearchEngine` のフィールド）、`search/build.rs` L367-370・L388・L416・L653・L684-756（網羅分解と測る行）、`search/footprint.rs` L120・L249（網羅分解）、`indexer/colfile.rs` L23・L85・L454-471（ファイルに持たず検証のついでに測る）。`names_have_path_sep` を変えるなら `SkipName.lean` の指紋 |
| カーソルの正規化キーは記録側 `normalize_entry_key` と 1 バイトも違わない（履歴照合の前提） | `path_store_cursor_matches_full_rebuild`（順・逆順・乱順）、`path_store_cursor_matches_normalize_entry_key_over_real_index`（実データ・無ければスキップ）、`path_store_cursor_discards_chain_across_stores`、`history_boost_survives_index_swap_on_same_worker` |
| 索引の差し替え（世代）をまたいでチェーンを持ち越さない | `path_store_cursor_discards_chain_across_stores`、`history_boost_survives_index_swap_on_same_worker` |
| パス一致のスコアと位置（NFC・大文字小文字・区切りの統一） | `path_match_substring_finds_entry_by_path_segment`、`path_match_score_below_name_match`、`path_match_slash_normalized`、`path_match_yen_sign_normalized`、`path_match_consecutive_spaces_preserved`、`path_match_no_match_returns_empty`、`path_match_nfc_query_finds_nfd_path`、`path_match_nfd_query_finds_nfc_path`、`path_match_query_ending_before_a_combining_mark_does_not_match`、`path_match_composes_the_path_even_for_an_ascii_query`、`path_match_does_not_apply_compatibility_decomposition`、`path_match_sides_agree_on_canonically_equivalent_input`、`path_match_sides_agree_on_composing_pairs`、`query.rs` の `compose_for_path_match_*` |
| パス一致に履歴のブーストが乗る | `path_match_receives_history_boost`、`path_match_on_nfd_path_receives_history_boost`、`path_match_history_key_unified_across_separators`、`history_boost_survives_history_tail_skip`、`key_tail_into_matches_cursor_key_tail`（と実データ版） |
| パスクエリは incremental の候補を再利用しない | `path_query_results_are_identical_to_a_fresh_engine`（`tests/incremental.rs`）、`path_match_incremental_cache_monotonic`、`path_match_incremental_disabled_avoids_accent_false_negative`、`path_query_whose_needle_has_no_separator_does_not_reuse_candidates` |
| name の照合を飛ばす条件（#1057/#1526） | `name_match_survives_when_display_name_contains_path_separator_in_every_mode`、`fuzzy_name_match_does_not_depend_on_unrelated_names`、`path_env_merge_does_not_raise_any_name_has_path_sep`、`skipping_name_scoring_changes_nothing_over_real_index`（`#[ignore]`） |
| tie-break の順序（同点が多いパスクエリで順序だけが動く） | `search/tests/ranking.rs` の `search_result_order_is_stable_across_target_path_representations`、`sorted_prefix_fast_path_changes_nothing_over_real_index`（`#[ignore]`） |
| パスクエリの全件走査が 1 件ごとに確保しない | `tests/search_allocations.rs` の `path_query_full_scan_does_not_allocate_per_entry`、`path_query_composing_nfd_paths_does_not_allocate_per_entry`、`split_search_allocations_do_not_grow_with_leaf_matches` |
| `with_cursor` の `f` の中から再び `with_cursor` を呼ばない（`borrow_mut` の二重取得で panic） | 検知器は無い（誤りは panic として出る）。新しい経路で「状態を引く借用」と「履歴のためにキーを組む借用」を入れ子にしないこと |

**欠けている検知器**: 「パス一致の位置（`pos`）が旧方式と一致する」ことを全エントリで比べるものは無い。既存のテストは主に一致の有無と少数の順位を見る。新方式は位置の計算を置き換えるので、§1.2 の差分の検知器が要る。

---

## 3. 正しさの落とし穴

### 3.1 区切りの付け方（`P\` は常に `P + '\'` ではない）

- `push_separator`（`snotra-core/src/index_tree.rs` L397-401）は、直前が `\` なら足さない。親がドライブ直下の根 `c:\`（`resolve_one` L824-828 が「親はドライブ直下だけ区切りを含む」と書く）のとき、子のキーは `c:\users` であって `c:\\users` ではない。
- 具体例: needle `\users`（`head\` = `\`、`tail` = `users`）、親 `P` = `c:\`。正しくは `P\` = `c:\`（3 バイト）、位置 = 3 − 1 = 2（現行の `find("c:\users")` と同じ）。`P` に `\` を足して `c:\\` と扱うと、位置が 3 になり、**スコアが 1 ずれる**（`PATH_POS_CAP` の内側なので丸めで隠れない）。結果の集合は変わらず順序だけが動きうるので、件数を見るテストでは落ちない。
- 同じことが、空のセグメント（名前も拡張子も空の非根。`key_tail_into` の doc が「セグメントが空なら、キーは `\` で終わる」と想定している）の子でも起きる。
- 根の `table[aux]` が `\` で終わる形（UNC の共有のルート、PATH の根など）も同じ規則に乗る。⚠️ 実データに `c:\` 以外の「`\` で終わる根」があるかは測っていない。

### 3.2 NFC 合成（位置は合成後のバイト列で測っている）

- 現行は、キーが非 ASCII のとき全体を `compose_for_path_match`（`snotra-core/src/query.rs` L48-63）で合成してから `find` する（`scoring.rs` の `score_one_entry` 内、`key.is_ascii()` の分岐）。**`pos` は合成後のバイト位置**である。
- 新方式の `len(P\) - len(head\)` も、合成後の `P` の長さで数えなければならない。カーソルの `buf` は合成**前**（識別用のキー）なので、`buf` の長さをそのまま使うと NFD のパスで位置がずれる（`path_match_on_nfd_path_receives_history_boost` などの NFD fixture で露見しうるが、位置まで見ているかは ⚠️ 未確認）。
- 「`P\` が `head\` で終わる」の判定も合成後の `P` で行う。`head\` は複数段にまたがりうる（needle `a\b\c` の `head\` = `a\b\`）ので、**親の自セグメントだけを見て `ends_with` してはならない**。チェーン全体の合成後の末尾が要る。
- `NFC(P ⊕ c) = NFC(P) ⊕ NFC(c)` は、`\`（U+005C）が ccc=0 の starter で分解を持たないこと、**かつ `\` と直後の結合文字が合成対を作らないこと**に拠る（`c` の先頭が結合文字でも、`\` が遮るので `P` 側の starter とは合成しない。ただし `\` 自身とは合成しうるかを別に確かめる必要がある）。⚠️ 「`\` はどの字とも合成対を作らない」は**想起による判断で、測っていない**。ASCII でも `<` `=` `>` は U+0338 と合成するので、記号だから安全とは言えない。外部ライブラリ（icu_normalizer）の表に載る性質なので、§1.3 の全数の検知器に委ねる。⚠️ 「NFC の結果が `\` を新たに含む字は無い」も、U+FF3C・U+FE68 が互換分解（NFKC）だけだという想起で、測っていない。
- `tail` と `head\` は合成済みの `path_query` を `\` で割ったもの。`\` は starter なので、割った各片も NFC のままである。葉の判定は「合成した `c` が `tail` で始まる」。`c` を合成せずに `starts_with` すると、NFD の葉が NFC のクエリに当たらなくなる（`path_match_nfc_query_finds_nfd_path` が落ちるはず）。
- 逆向き: `path_match_query_ending_before_a_combining_mark_does_not_match`（`か` まで打って `が` に当たらない）。葉の `starts_with` を**合成前**の `c` に当てると、`c` = `か` + U+3099 が `tail` = `か` で始まってしまい、この検知器の性質が破れる。合成後に比べれば `が` は `か` で始まらない。
- ASCII の高速路: 合成を飛ばす判定は「`s` 自身が ASCII か」で、**相手が ASCII だからといって飛ばさない**（`compose_for_path_match` の doc、U+037E → `;`）。段ごとに合成するなら、段ごとに同じ判定を通す。

### 3.3 大文字小文字

- 非根の段は `push_segment`（`path_store.rs` L585）が非 ASCII を `to_lowercase` し、ASCII は `PathCursor::append`（L532）が書いた範囲だけ `make_ascii_lowercase` する。根は `push_own_segment`（L329）のあとに全体へ `make_ascii_lowercase`（`PathCursor::normalized` L485 以下の根の分岐）。葉の `starts_with` に使う自セグメントも、この順（小文字化 → 合成）で作る。`key_tail_into` が同じ形を既に持つ（`push_own_segment` → `make_ascii_lowercase`）。
- `to_lowercase` は 1 字を複数字へ写しうる（`İ` → `i̇`）。段ごとの適用と全体への適用は、段が `\` で割れている限り同じ（現行も段ごと）。

### 3.4 「非根の段は `\` を含まない」の根拠と、`any_name_has_path_sep` との違い

- issue は前提を `!any_name_has_path_sep` と書くが、**照合に要るのは「非根の段（`name` + `table[aux]`）が、`/` → `\` の変換後に `\` を含まない」こと**である。
- 走査して建てるツリーでは、これは構成から従う: `resolve_one`（`index_tree.rs` L812-850）の `tail` は最後の `\`/`/` より後で、`name` はその接頭辞（`strip_prefix`）、拡張子はその残りである。区切りを含む名前は親を得られず根になる。
- `any_name_has_path_sep`（`search.rs` の `names_have_path_sep`）は表示名・`lower_names`・`lower_file_names` を測り、`¥` も区切りとして数える。ゆえに:
  - (a) **強すぎる側**: `¥` を含む名前（例 `価格¥100.txt`）が 1 件あるだけで真になる。これを照合の前提に使うと、その索引全体で新方式が無効になり、速さだけが黙って元に戻る。パス側は `¥` を区切りとして扱わない（SPEC §4.1）ので、`¥` は照合の前提を壊さない。
  - (b) **見ていない側**: 拡張子 `table[aux]` を測らない。列ファイル（`crate::indexer::colfile`）から読んだツリーは `tree_shape_valid` を通るが、`tree_shape_valid` は「非根の `aux` が拡張子を指す（フルパスを指さない）」ことも名前の中身も確かめない。⚠️ 壊れた・手で作った `index.bin` でだけ起きうる形で、自分で書いたファイルなら起きないはず。
- どちらの前提を使うかを計画で決め、formal の仮定と検知器をそれに合わせる。

### 3.5 遅延して積む形と、ソート順の「子は親の直後に来ない」

- issue の「葉の組み立てが要らない」を実現するには、照合のたびに自エントリをチェーンへ積むのをやめ、子が来たときに積む形になる。
- 索引はフルパスのバイト順なので、`a\b` の子 `a\b\c` の前に、`a\b c`・`a\b-x`・`a\b.txt` のような兄弟が挟まる（` `・`-`・`.` は `\`（0x5C）より小さい。`PathStore::cmp_paths` の doc が同じ性質を書いている）。ゆえに子が来た時点で、チェーンの先頭は親の兄弟の位置まで巻き戻っていることが多い。
- いまの `normalized` は、親が `stack` に無ければ**根から作り直す**（`walk_to_root` → 全段を書き直す）。遅延して積むと「親が無い」が内部ノードの数（issue によれば 45%）だけ起き、組み立ての節約を食い潰しうる。`stack` に載っている最も深い祖先を探し、そこから先だけを書き足す形が要る（祖先の探索は `CHAIN_CAP` = 64 段で抑えられる）。
- この形に変えても、`normalized` の出力は 1 バイトも変えてはならない（`path_store_cursor_matches_full_rebuild` の契約）。

### 3.6 スレッドローカルのカーソルの寿命と、状態の失効

- `CURSOR`（`path_store.rs` L564-565 の thread_local。`PathCursor` の定義は L458-466、世代の比較は `normalized`（L485）の冒頭 L489）は**スレッドの寿命**で残り、索引の差し替えは `generation` で見分ける（#1442）。段ごとの照合状態は**needle にも依存する**ので、世代だけでは失効しない。同じ索引で `\foo\` → `\bar\` と打った次の検索で、前の needle の状態を引き継ぐと結果が黙って変わる。
- 識別子は単調に採番した値にする（`NEXT_GENERATION` と同じ形）。`&QueryPlan` のアドレスや `path_query` の文字列のポインタを識別子にすると、次の検索で同じアドレスが再利用されうる（ABA）。文字列の内容で比べるなら、同じ needle の 2 回目で状態を再利用してよいが、`generation` との組で比べる。
- 同じスレッドで、状態を計算しない経路がチェーンへ段を積む:
  - `recent_history`（`search.rs` L478-515、キーの組み立ては L495-497）は `with_normalized_key` で全件のキーを組む。
  - 検索の中でも、名前で一致した候補の履歴照合（`may_hit` が真のとき）が `with_normalized_key`（`scoring.rs` L143、呼び出しは L602）を通る。
  - ゆえに「`stack` に載っているが、いまの needle の状態を持たない段」が現れる。状態を段に持つなら「未計算」を表せる形にし、引くときに計算するか、積むときに常に計算する。
- `with_cursor` の借用は `f` の中に閉じ、`f` の中から再び呼ぶと panic する。「状態で一致を決める借用」と「履歴のためにキーを組む借用」を順番に取る（入れ子にしない）。

### 3.7 rayon の並列の塊

- 走査は `(0..candidate_count).into_par_iter().with_min_len(MIN_PAR_CANDIDATES)`（`search.rs` L402-406、`MIN_PAR_CANDIDATES` = 512 は L44）の `fold`。塊は連続した index だが、worker の `CURSOR` は前の塊（別の場所、または前の検索）のチェーンを持っている。塊の先頭は外れて作り直しになり、そのとき**根から各段の状態も計算し直す**（根は `find`、以降は遷移）。
- #1059 の記録（`PERFORMANCE.md` L2373〜「却下: パスクエリの走査を前向き 1 パスへ替える」）は、塊の境界でチェーンがコールドになる仮説を切り分けていないと書いている。作り直しの単価が増えると、この項が効きうる。⚠️ 推測。

### 3.8 incremental の再利用候補

- パスクエリは候補を再利用しない（`IncrementalCache::caches_candidates`（`search.rs` L224-230）が `!plan.has_path_sep`、`path_query` が Some ⟺ `has_path_sep`（`query_plan.rs` L116-128））。ゆえに走査は必ず連続した範囲で、再利用候補（飛び飛びの index）がパス照合の経路を通ることは今は無い。
- ただし正しさを「連続して来ること」に依らせてはならない。飛び飛びでも、外れ → 祖先から作り直しで結果が変わらない形にしておく（現行のカーソルと同じ契約）。検知器は `path_query_results_are_identical_to_a_fresh_engine`。

### 3.9 PATH マージの末尾

- `PathStore::extend_with_roots`（`path_store.rs` L687）は PATH のエントリを**根として末尾へ**足し、世代を進める。根はフルパス（`table[aux]`）を持ち、`\` を含むので、根の状態は `find` で決める。根の段に「`\` を含まない」前提を当ててはならない。
- `extend_with_roots` は表示名をアリーナへ足すが、`any_name_has_path_sep` を上げない（`path_env_merge_does_not_raise_any_name_has_path_sep`）。PATH の根は親を持たないので、§3.4 の前提の外にあって構わない。
- 末尾の根は `sorted_prefix_len` の外にあり、直前のエントリと祖先を共有しない。1 件ごとに作り直しになるが、件数は少ない（実運用で +100〜261 件。`PERFORMANCE.md` #1613 の節）。

### 3.10 履歴のブーストとの関係

- いまは、パスで一致する候補（`score` が `None`）は**`may_hit` を通らず**、必ずキーを組んで履歴 3 種を引く（`scoring.rs` L602-640）。#1450 の早期 return（L594-596、`if let Some(base_score) = score && !history.may_hit(...)`）は名前で一致した候補だけに掛かっている。
- 新方式で「一致したときだけキーを組む」なら、パス一致にも `may_hit` を掛けられる。論証は `HistoryLookup` の doc のとおり（末尾セグメントが集合に無ければ 3 種はすべて 0 を返し、`finish(base, 0, 0)` と同じ）。`last_launched` も 0 になる（`history.rs` の `get_global_stats_normalized` はキーが無いとき `unwrap_or((0, 0))`）。
- 履歴へ渡すキーは**識別用のキー（合成前）**であって、照合のために合成したバッファではない（`compose_for_path_match` の doc・#1394）。新しい合成バッファを作るなら取り違えない。
- `path_history_key`（`QueryPlan`）は変わらない。

### 3.11 needle の側

- `path_query` は `normalize_entry_key(query.replace('¥', "\\"))` を合成したもの（`query_plan.rs` の `prepare_query_plan`）。`has_path_sep` は `contains_path_sep(query.trim())`。`normalize_entry_key_into`（`indexer/keys.rs`）も `str::trim` なので、`path_query` は必ず `\` を含む（`/` と `¥` は `\` へ写る）。2 つの trim が別の述語へ変わるとこれが破れるので、formal の仮定「needle は `\` を含む」の検知器で固定する。
- `needle_has_path_sep`（`norm_query` から作る・#1588）とは別物。分割の前提に使うのは `path_query` の側である。
- needle が `\` で終わる（`tail` が空）とき、`P\` が needle で終わる子はすべて一致する。needle が `\\` を含むとき（UNC）、`head\` は `\\` を含み、一致は根の中か、`\` で終わる段の直後にしか起きない。どちらも §3.1 の規則で扱える。

### 3.12 位置の一意性（論証の確認）

- 親 `P` が needle を位置 `pos` で含むなら、`P ⊕ c` の最初の出現も `pos` である（`pos` より左で始まる出現が `P` の外へはみ出すには、`pos` の出現より右で終わる必要があり、長さが同じなので矛盾）。
- 含まないなら、`P ⊕ c` の出現は境界の `\` を含むしかなく（`c` は `\` を含まず、needle は含む）、境界の `\` は needle の**最後の** `\` に当たる。ゆえに出現は高々 1 つで、位置は `len(P ⊕) - len(head\)`。issue の論証と一致する。

---

## 4. 確信の持てない所見（⚠️）

- ⚠️ `path_query_cost.rs` に digest が無い（§1.2）。issue の受け入れ条件の書き方と食い違う。`match_cost.rs` を指していたのかもしれない。
- ⚠️ 「NFC の結果が新たに `\` を含む字は無い」は全数で測っていない（§3.2）。
- ⚠️ `\` で終わる根が `c:\` 以外に実データにあるかは測っていない（§3.1）。
- ⚠️ 拡張子の列（`table[aux]`）は `any_name_has_path_sep` も `tree_shape_valid` も見ない（§3.4 (b)）。
- ⚠️ 遅延して積む形で、組み立ての節約が「おおよそ半分」になるかは、§3.5 の外れの扱いと §3.7 の塊の境界に左右される。issue の見込みも推測と書いている。合成（NFC）の分は #1613 でも分けていない（同節「測っていないもの」）。
- ⚠️ `PERFORMANCE.md` の #1059 の節の「子孫は自分のセグメントの途中から新たに一致を開始できる」は、needle が `\` を含む前提の下では狭まる。文書の主張としては今も偽ではない（「部分木は飛ばせない」は正しい）ので直す必要は無いと読むが、新しい節からの参照で区別しないと、読み手が #1631 を #1059 の再提案と取り違える。
