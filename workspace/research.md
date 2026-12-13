# 調査: issue #1664（同点の比較を名前の先頭 8 バイトの鍵で前段から決め、履歴に当たりうるかをビット列で持つ）

## issue の要約

一致する件数の多いクエリ（`c:\`・`c:\users\`・Substring の `c`・Fuzzy の `c`）では、上位 `result_limit` 件を選ぶ `TopK::push` の比較が第 3 キー（`lower_name` の文字列比較）まで落ち、一致した候補ごとに `HistoryLookup::may_hit` が末尾の段を組み立てて引く。この 2 つを削る。

製品化の形は利用者の裁定で決まった（2026-12-13・決定カード「同点の比較を速くする形を、どれで製品化しますか」→「先頭 8 バイトの鍵を読み込み時に組む」）。名前順の u32 順位（並べ替えが要る）を列ファイルに載せる案・背景で組む案は採らない。

## 試作と計測（2026-12-13・GPDWINMini）

ブランチ `claude/project-thread-fiifc1` の試作 3 つ（a9c1c38・512ece5・1f3b182。どれも最初の検索の中で組む計測用の形で、その後 revert した）を、基準 2722978 と交互に測った。版ごとに worktree と `CARGO_TARGET_DIR` を分けた。Ryzen 7 8840U・120 Hz・実 config の写し（Substring・migemo 無効・`include_path_env = true`・`result_limit = 200`・履歴 global 17 件）・395,667 件（PATH マージ込み）。

- N2 = 名前順の u32 順位 + 履歴のビット列、N3 = 先頭 8 バイトの鍵 + 履歴のビット列
- `match_cost` の結果のダイジェストと件数は、全版・全 12 構成・150 行で基準と一致した。lib テストは N2・N3 とも 871 passed
- p50（ms・A N2 N3 N3 N2 A の 2 回の範囲）: `c:\`（実運用点）A 6.9〜7.3 / N2 3.2〜3.4 / N3 4.5 。Substring `c` A 5.2〜5.4 / N2 2.9〜3.2 / N3 3.6。Fuzzy `c` A 6.3〜6.5 / N2 3.9 / N3 4.7〜4.8。Fuzzy `code` A 12.0〜12.1 / N2 10.4〜10.7 / N3 11.1〜11.2。0 件・少数件のクエリと `\bin\`・`\program files\` は揺れの内
- 組み立て: 鍵 0.8〜2.2 ms、順位 35.7〜59.9 ms、ビット列 2.3〜9.0 ms（395k 件）
- 出力の全文は GPD の `C:\workspace\perfstudy-out\ab\` と `ab2\`（コミットしない）

## 関連するファイル・シンボル

- `snotra-core/src/search/scoring.rs`
  - `ScoredEntry`（`score`・`last_launched`・`lower_name`・`paths`・`index`）と `Ord`（score 降順 → `last_launched` 降順 → `lower_name` 昇順 → `PathStore::cmp_paths`）、`PartialEq`
  - `TopK::push`（満杯なら worst と `cmp`）
  - `HistoryLookup`（`store`・`tails: FxHashSet<&str>`）、`may_hit`（`PathStore::key_tail_into` + 集合の照合）、`TAIL_BUF`
  - `SearchEngine::score_one_entry` の `finish` クロージャ（`ScoredEntry` を作る唯一の場所）と `history.may_hit` の早期 return
- `snotra-core/src/search.rs`: `SearchEngine` の列（`char_masks: SegVec<u64>` など）、`search_with_options`（`HistoryLookup::new` を検索ごとに作る）
- `snotra-core/src/search/build.rs`: `assemble`（走査・ツリーからの組み立ての合流点。`Self { .. }` の網羅パターン 2 つ）、`from_columns`（列ファイルからの組み立て。製品の索引はすべてここを通る——`assemble` の結果は `into_column_file_form` か `save_columns_in` で列ファイルを経る）、`extend_with_path_entries`（PATH エントリを末尾へ足す）、`columns_ref`（列ファイルへ書く列。網羅パターン）
- `snotra-core/src/search/footprint.rs`: `footprint_rows`・常駐の内訳（網羅パターン 2 つ）。`tests/memory_footprint.rs` は未帰属を出す
- `snotra-core/src/engine.rs`: `Engine::from_material`（起動）・`complete_index_drain`（差し替え）・`record_launch`・`record_folder_expansion`・`search`
- `snotra-core/src/history.rs`: `path_keys`（global・query・folder_expansion のキー）、`prune`（キーを消す）
- 呼び出し側: `src-tauri/src/commands/launch.rs` の `record_and_save`（起動の後・engine lock の中）、`egui_shell/launcher_controller/folder_nav.rs`（フォルダ展開・別スレッド・engine lock の中）、`src-tauri/src/indexing.rs` の `drain_index`、`src-tauri/src/main.rs` の `Engine::from_material`
- テスト: `search/tests/ranking.rs`（`rank_cmp_breaks_full_tie_with_target_path`・TopK 単体・`search_result_order_is_stable_across_target_path_representations`）、`search/tests/basic.rs` の `score_at`、`search/tests/path.rs` の `key_tail_into_*`

## 再利用できる既存のパターン

- 並列の列: `char_masks` と同じ形の `SegVec<u64>`（列ファイルの節を持たない所有の列としては `Vec<u64>` で足りる。`extend_with_path_entries` が push する）
- 網羅パターン（`..` を書かない `let Self { .. }`）: 列を足すと `assemble`・`columns_ref`・`extend_with_path_entries`・`footprint_rows` などがコンパイルで止まる
- `HistoryLookup` の「偽なら確実に無い」の論証（#1450）。ビット列は同じ述語の答えを前もって求めたものになる
- `names_have_path_sep` と同じ「構築時に測った結果を持つ」形

## 技術的な制約

- `SPEC.md` §4.3 の同点時タイブレークは `last_launched` 降順 → `name` 昇順。並びは 1 件も変えない（鍵は `lower_name` の辞書順の前段にすぎない）
- 鍵の大小が辞書順と食い違わないこと: 先頭 8 バイトを大きい桁から詰め、足りない分を 0 で埋めた `u64` は、バイト列の辞書順と同じ向きに並ぶ（0 埋めは「短いほうが前」に一致する）。等しい鍵は `lower_name` の比較へ落ちる
- 常駐: 8 B × 件数（GPD 約 3.2 MB、HAL9000 約 13.6 MB）。列ファイルには載せない（版を上げない）
- ビット列は「履歴に当たりうる」の上位集合であってよい（真は「ありうる」だけを言う）。履歴から消えたキー（`prune`）のビットは立ったままでも結果は変わらない。足りないビット（新しい末尾）は結果を変える
- engine lock: `record_launch` と `record_folder_expansion` は lock の中で呼ばれる。ここで O(n) の走査を足すと、その間の検索が待つ

## 未解決の疑問

- ビット列をいつ組むか（起動の最初の打鍵に費用を乗せない形）→ 計画で決める
- HAL9000（約 170 万件・migemo 有効）での鍵の組み立て費用と効き → 計画の検証で測るか

## 敵対的調査（3b）の所見と採否

出力: `workspace/adversarial-1664.txt`（sonnet 1 体）。5 つの争点はすべて「壊せなかった」。

- 採る: **F2a（鍵を列に持たず、`ScoredEntry` を作るときに `v.lower_name` からその場で作る）**。試作 N4（e902c62）を GPD で A・N3 と交互に測った（同じ器・A N3 N4 N4 N3 A・2026-12-13）。N3 と N4 は全行で揺れの内（`c:\` 実運用点 N3 4.6〜4.7 / N4 4.8〜4.9 ms、Substring `c` N3 3.9〜4.0 / N4 3.5〜4.0、マージなし Substring `c:\` N3 3.9〜4.5 / N4 4.1 ms）。結果のダイジェストは 3 版で一致、lib テスト 871 passed。N4 は常駐 8 B × 件数と読み込み時の 1〜2 ms を持たない。決定カードの答え（「読み込み時に組む」）からの変更なので、計画の承認で確かめる
- 採る: F1a — 鍵を列に持たないので、組み立ての経路が分かれる問題は消える
- 採る: F3a・F3b — ビット列の再利用は世代番号や件数ではなく、「覆っている末尾の集合 ⊇ 今の末尾の集合」で判定する
- 採る: F4a・F4b — 差し替え（`complete_index_drain`）と PATH エントリの追加（`extend_with_path_entries`）でビット列を捨て、次の同期で全件を組み直す。`PrebuiltIndex` はロック外で建つので履歴を持たない（ビット列は空で建つ）
- 採る: F4c — ビット列と `may_hit` の素の答え（`may_hit_slow`）の一致を全件で比べるテストを置く（立ちすぎは正しさのテストでは見えないので、一致で測る）
- 採る: F5a・F5b — 組み直しは新しい末尾が増えたときだけ。`record_launch`・`record_folder_expansion` の直後に同期し、最初の打鍵に乗せない
- 採る: M1 — 実 history の query・folder_expansion 表は計測が測っていない。ビット列の一致テストを 3 つの表のキーで組む
- 採る: M2 — 計測は定常状態だけを見ている。同期の費用（起動・差し替え・新しい末尾）は別に測る（起動は `bench:startup`）
- 採る: M3 — HAL9000 の運用点は計画の検証に入れる（GPD で測れない規模）
- 採る: M4 — マージなし（既定に近い構成）でも A との差が同じ形で出ることを N4 の計測で確かめた（上）
