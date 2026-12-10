# 調査: #1638 派生の列の意味を変える版上げで、全走査せず列ファイルから導き直せるかを測る

## issue の要約

照合の規則を直すたびに `index.bin` の版を上げ、旧版を cache-miss（全走査）にしてきた（v8・v9・v10・v12）。導き直しを塞いでいるのは `snotra-core/CLAUDE.md`「indexer.rs の索引更新の契機」の「ツリーを直に読む版の分岐で、ツリーから作り直して昇格させない——ロード直後に全エントリの複製が戻る（#1326）」である。この規則は v7（postcard の木）のときに置かれた。v11 以降の列ファイルから導き直す費用（時間・ピークメモリ）を、いまの運用点で全走査と並べて測り、採否を決める。製品コードは変えない。

## 関連するファイル・シンボル

- `snotra-core/src/indexer/columns.rs`
  - `derive_columns(entries: Vec<AppEntry>) -> DerivedColumns`: 保存側の導出。1 件ずつ `derive_entry_collapsed` を通して 4 列を積み、最後に `IndexTree::build`
  - `derive_entry_collapsed(&AppEntry)`: 1 件の派生（マスク 2 本と、潰した派生文字列）。記録側と追記側が共有する唯一の導出点
  - `derive_entry_lowers`: `normalize_for_match(&entry.name)` と `lower_file_name(&entry.target_path)`。**材料はフルパスを要する**
- `snotra-core/src/search/build.rs`
  - `wave1_from_tree`（`tree.materialize()` → `compute_wave1`）と、その doc の「ツリー専用の導出を書き起こさない」
  - `kana_arena_par(n, name_at)`: kana 列の並列構築。`entry_kana(name)` が 1 件の導出（照合用に正規化してからひらがな）。**kana も正規化の規則に依存する**
  - `SearchEngine::set_kana`、`columns_ref()`（列の網羅分解）
- `snotra-core/src/index_tree.rs`
  - `raw_path_into<N: TreeNodes + ?Sized>(nodes, buf, i)`: 1 件のフルパスを組み直す汎用関数。`impl TreeNodes for IndexTree`（:474）と `impl TreeNodes for PathStore`（`search/path_store.rs:425`）がある
  - `IndexTree::materialize`: 全件の `AppEntry`（フルパスの `String`）を作り直す。doc に「対価はピーク」とある
- `snotra-core/src/indexer/cache.rs`
  - `load_cache_in_with`: 旧版の分岐。:1153 のコメントが v7〜v11 を cache-miss にする理由（`entries` を持たない、ツリーから作り直すと複製が戻る）を持つ
  - `load_cached_material` / `load_cached_material_in`（`LegacyUpgrade::Skip`、書き戻さない）
  - `scan_and_sort_timed`（:424、private）、`save_cache_sorted`（:717）、`rebuild_and_save`（:825）、`RebuildStats`
  - `compute_config_hash`
- `snotra-core/src/indexer.rs`: `IndexMaterial` / `Material::{Tree, Prepared}`。列ファイルを解析した材料は `Prepared`（ツリーを持たない・:214）
- `snotra-core/src/indexer/colfile.rs`: 列の並び（`NAMES_BLOB`・`NAMES_OFF`・`ENTRIES`・lower 系・マスク・kana・`META`）
- 既存の計測
  - `snotra-core/tests/memory_footprint.rs`: 外部クレートの `#[global_allocator]` で live / peak を数える。`report_scan_all_cost` が `scan_all` の時間とピークを出す
  - `snotra-core/src/search/tests/path.rs:841` ほか: crate 内の `#[ignore]` テストが実 `index.bin` を読む（`common.rs` の `real_index_entries` は `load_cached_entries` を通し、**全件を実体化して返す**）
- 削除済み ADR: `git show e46b6956^:docs/adr/ADR-index-v7-cache-miss.md`（案 A: 木を実体化して昇格、案 C: 木から直接導出、の却下理由）

## 再利用できる既存のパターン

- 導き直しの候補は 2 つ。どちらも 1 件の導出に `derive_entry_collapsed` を通し、規則を 2 つにしない
  - **逐次組み直し（S）**: 列ファイルを解析した `SearchEngine` の `PathStore` に対し、1 件ずつ `raw_path_into` でフルパスを組み、一時の `AppEntry` を作って `derive_entry_collapsed` に渡す。全件の `String` は同時に生きない
  - **全件実体化（M）**: ADR の案 A と同じ。全件を `AppEntry` へ戻してから `derive_columns` を通す（現行の `wave1_from_tree` と同じ考え方）
- 比較の基準（F）は、走査して建てる経路の導出までの区間（`scan_and_sort_timed` → `derive_columns` → kana）。書き出し（列ファイルの書き出しと検証）は S・M・F に共通なので比べない
- 正しさの検算: 実 `index.bin` は現行版（いまの規則で書かれている）なので、S と M が導き直した列は、ファイルの列と全件で一致しなければならない。一致は「規則が 1 つのままである」ことの実測にもなる
- 実データを読む `#[ignore]` テストを crate 内に置く形（`search/tests/path.rs`）

## 技術的な制約

- ピークメモリ: crate 内のテストには `#[global_allocator]` を置けない（lib のテストバイナリ全体に効く）。OS の `GetProcessMemoryInfo`（`PROCESS_MEMORY_COUNTERS_EX` の `PrivateUsage` と `PeakPagefileUsage`）で測る。プロセスの生涯ピークなので、**変種ごとに別プロセスで走らせる**（`--exact` で 1 本ずつ）。`windows` crate に `Win32_System_ProcessStatus` の feature が要る。snotra-core の `windows` 依存は今それを持たない。**dev-dependencies の側で feature を足せば、製品ビルドには入らない**（resolver 2・ルート `Cargo.toml:9`）
- 列ファイルのマップは commit をほとんど増やさない（#1563 の P0: +0.15〜0.29 MiB）ので、読み込みはピークを汚さない。ただし `real_index_entries` は全件を実体化するので、S と F の計測には使えない（`load_cached_material` を直接使う）
- 実 `index.bin` を書かない。`load_cached_material` は `Skip` で書き戻さない。F は保存しない（`scan_and_sort_timed` と `derive_columns` を直接呼ぶ）。`rebuild_and_save` は実 `index.bin` を書くので使わない
- 新しい `.rs` を足すなら、`//!` に責務を書き、`snotra-core/CLAUDE.md` のモジュール構成へ足す（`governance:check`）
- 計測の足場は一時的なもの。撤去までを新設の時点で決める（`docs/development-principles.md`「観測するとき」）
- 運用点の件数（160〜171 万件）と migemo の有無は、開発機の実データで決まる。kana は migemo 有効のときだけ要る

## 未解決の疑問

- 開発機の実 `index.bin` が現行版（v12）か。v12 でなければ計測は全件スキップする → 実行前に版を確かめる（`binfmt` のヘッダ）。違えば製品を起動して置き換える
- S の逐次組み直しを並列にできるか（`raw_path_into` は `&self` を読むだけなので、塊ごとに並列にできるはず）。今回は逐次と並列の両方を測るか → 計画で決める
- 規則「ツリーから作り直して昇格させない」の根拠（#1326 の複製）は、M には当たるが S には当たらないはず。S が「ツリー専用の導出を書き起こさない」に触れないか（`raw_path_into` は `materialize` と同じ関数で、導出は `derive_entry_collapsed` なので触れない見込み）

## 敵対的調査（3b）の所見と採否

出力: `workspace/adversarial-1638.txt`（sonnet 1 体）。

### 壊せた項目

- **F1 実 `index.bin` は現行版ではない（採る）。** 自分でも確かめた: `%APPDATA%\Snotra\index.bin` のヘッダは `INDX 0a 00 00 00`（v10）、18,905,068 バイト、mtime 2026-11-18。この機体は GPDWINMini で、160〜171 万件の運用点は HAL9000 の値（`PERFORMANCE.md` の #1631・#1634 の測定条件）。→ 実 `index.bin` を読む設計をやめ、**足場が一時ディレクトリへ現行版を書いてから、そこを読む**形にする（`save_cache_sorted_in` と `load_cached_material_in` が dir を受ける）。実 `index.bin` には触れない。運用点は利用者の裁定でこの機体（約 31 万件）とした
- **F2 実 config は `migemo_enabled = false`（採る）。** 自分でも確かめた（`include_path_env = true`、`show_hidden_system = false`）。→ migemo の有無を両方測る（kana 節の有無は保存時の `migemo_enabled` で決まるので、2 つの一時ディレクトリに書き分ける）
- **F3（条件付き）`scan_and_sort_timed` は `indexer::cache` の private（採る）。** → 足場を `indexer/cache/tests/` に置けば呼べる

### 壊せなかった項目

- F4 `raw_path_into` は列ファイルの `PathStore` でも走査時のフルパスを全件で返す（非可逆な分岐なし）。⚠️ 列ファイル由来の構造に対する全件一致は、今回の検算が最初の根拠になる → 検算を受け入れ条件に置いたまま
- F5 `derive_entry_collapsed` は `name` と `target_path` だけを見る。kana も `name` だけ。⚠️ 突き合わせる相手（ファイル）は同じビルドで書くので規則差は起きない（F1 の対処で満たす）。F の結果はファイルの列と比べない
- F6 dev-dependencies の feature は製品ビルドに入らない。⚠️ `cargo tree -e features -i windows` の前後で確かめる → 検証に足す。⚠️ S・M は読み込み（`parse` の全件検証）を払い F は払わない → 読み込みを別の区間で出す。⚠️ 読むのは commit（`PeakPagefileUsage` / `PrivateUsage`）と決める（`PERFORMANCE.md` の常駐の比較が PrivComm で書かれているため）

### ⚠️ 未確定として受けたもの

- F7 製品で導き直しが通るのは旧版の分岐。現存する旧版のうち列ファイルは v11 だけで、実機に多い v10（postcard）から導くなら M 相当になる。**今回の S は「次に v12 → v13 と上げる場面」の代理**である → 記録にそう書く
- PATH は組み立てで末尾に足される → 導き直しの計測は PATH をマージしない
- F の走査はファイルキャッシュの温度で変わる → 温かい状態に揃え（1 回空走させてから測る）、条件を記録する

### 可視性（所見を受けて自分で確かめた）

- `SearchEngine::columns_ref()`（pub(crate)）が `entries`（`CompactEntry`、フィールドは pub(crate)）・`names`・`table` を借りて返す。`TreeNodes`（pub(crate) trait）を足場の中で `ColumnsRef` に実装すれば、`raw_path_into` をそのまま使える。`PathStore::from_parts` は所有を取るので、写すとピークが汚れる → 使わない
- kana の導き直しは、migemo 無効で書いたファイルを読んだ索引に `SearchEngine::set_kana(true)`（pub(crate)）を当てる。製品が列ファイルの kana を補う経路そのもの。`kana_arena_par` は private なので直接は呼ばない
- F の kana は `SearchEngine::new_with_cached_masks`（pub(crate)、`save_cache_sorted_in` の先頭と同じ）で建てる
