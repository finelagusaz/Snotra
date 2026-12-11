# 調査: issue #1647

## issue の要約

パスクエリの近道（`snotra-core/src/search/path_store.rs` の `PathCursor::boundary_match`）は、葉ごとに
「自分の 1 段（名前と拡張子）が ASCII で、`\` も `/` も含まないか」をバイト走査で判定している（`plain`）。
issue の値で約 0.9 ms（0 件のパスクエリ・実 `index.bin` 1,696,676 件。`PERFORMANCE.md` の #1635 の節は内訳を分けていないので、
この値の根拠は issue 本文だけである）。この判定を、構築時に求めた 1 ビットへ置き換える。
置き方の候補は「読み込み時に求める」と「列ファイルに載せる」の 2 つ。

## 関連するファイル・シンボル

- `snotra-core/src/search/path_store.rs`
  - `PathCursor::boundary_match` — `plain` のバイト走査。根（`NO_PARENT`）は先に `None`。
    `plain` の後に `parent_match` を求め、`child_match(state, name, ext, needle.tail)` を返す
  - `PathStore`（`entries: SegVec<CompactEntry>`・`names: NameArena`・`table: Vec<Box<str>>`・`sorted_prefix_len`・`generation`）
  - 構築口: `PathStore::adopt`（走査して建てる・`search/build.rs` の `assemble` 系）、`PathStore::from_parts`
    （列ファイルから組む・`SearchEngine::from_columns`）、`PathStore::extend_with_roots`（PATH の根を末尾へ足す）、
    `#[cfg(test)]` の `PathStore::build`（`adopt` 経由）と `with_name_for_test`（`from_parts` 経由。区切り入りの名前を作る）
  - `PathStore::footprint_rows` — `Self { .. }` を `..` 無しで分解しているので、フィールドを足すとコンパイルが止まる
  - `CompactEntry.flags` — bit0 = フォルダ、bit1 = `file_name_is_lower_name`、他は 0（`indexer/colfile.rs` の `entries_valid` が `flags & !3 == 0` を確かめる）
  - `with_parent_match` の doc が近道の条件（「1 段が `\` も `/` も含まない」）を述べる
- `snotra-core/src/search/scoring.rs`
  - `child_match` — `Found(pos)` と `Miss` では `name`・`ext` を読まない。`Boundary` のときだけ 1 段の先頭を `tail` と比べる。
    doc に「子の 1 段が `\` も `/` も含まないことは呼び出し側が確かめる」
  - `score_one_entry` 相当の本体（`plan.boundary_needle()` があり `score.is_none()` のとき `with_parent_match`）
- `snotra-core/src/str_arena.rs` の `Bits` — 本体（列ファイル）と末尾（所有の `Vec<u64>`）に分かれるビット列。
  `push`・`with_capacity` は private、公開は `new`・`from_base`・`len`・`get` など
- `snotra-core/src/indexer/colfile.rs` の `parse` — 名前の連結バイト列を UTF-8 検証で全件舐め、`any_name_has_path_sep` を
  「ファイルに持たず、検証のついでに測り直す」
- 計測: `snotra-core/tests/path_query_cost.rs` の `measure_path_query_frame_cost_at_operating_point`、
  `snotra-core/tests/memory_footprint.rs` の `measure_real_index_footprint`（ロード = `load_or_scan_with_stats`、
  構築 = `SearchEngine::from_material`）。cache-HIT では `indexer/cache.rs` の `load_cache_in_with` が
  `SearchEngine::from_columns`（→ `PathStore::from_parts`）を呼ぶので、**`from_parts` の費用はロードの区間に出る**
  （3b の所見で訂正。`grep -n from_columns snotra-core/src/indexer/cache.rs` で確かめた）
- 製品の cache-miss 経路では、`adopt` で組んだ索引は `SearchEngine::into_column_file_form`（`search/build.rs`）で列ファイルの形へ
  書き出され、`from_columns` で組み直される。`adopt` の結果を製品がそのまま使うことは無い（`cfg(test)` の fixture は使う）
- テスト: `snotra-core/src/search/tests/path.rs` の `path_boundary_*`（`path_boundary_falls_back_on_segments_with_separators` は
  `with_name_for_test` で区切り入りの名前を作り、近道が退くことを確かめる）

## 再利用できる既存のパターン

- 列ファイルに持たず読み込み時に測る値: `any_name_has_path_sep`（#1057・#1634）。#1634 はロードが数 ms 伸びることを
  「揺れの幅と同じ大きさ」として受容した（`PERFORMANCE.md`「対価: 列ファイルの読み込みが伸びる（数 ms・揺れの幅と同じ大きさ）」）
- 要素ごとのフラグを 1 ビットで持つ列: `Bits`（`lower_file_names` の `same` ビットなど）

## 技術的な制約

- 列ファイルから組んだ `entries` の本体はマップされた読み取り専用の列で、書き換え口は末尾の `tail_mut` だけである。
  読み込み時に求めるビットを `CompactEntry.flags` の bit2 に置くことはできない → `PathStore` に別のビット列を持つ
- 列ファイルに載せる案は、`flags` に bit2 を足すなら `entries_valid` と版上げ（`snotra-core/CLAUDE.md`「IndexCache バージョン
  変更チェックリスト」）全体に当たる。データの意味を変える版上げで、派生の列を導き直す経路（#1640）はまだ無い。
  `/start-issue`「5c. 承認」の「戻せない変更」に当たる
- 実 `index.bin` の版の欄は 12 で、`INDEX_CACHE_VERSION = 12` と一致する（2026-12-12 に `od` で確かめた）
- `Bits::get` は `i < len` を呼び出し側の契約にしている（範囲外は release で黙って `false` になりうる）。ビット列の長さは
  `entries` と常に揃える必要がある（`extend_with_roots` でも伸ばす）
- `PathStore::generation` の doc: 構築後に親子関係・名前・`table` を書き換える口を足すなら世代を進める。ビットは構築時にだけ決まり、
  `extend_with_roots` は既に世代を進めている

## 案の比較

| | 読み込み時に求める | 列ファイルに載せる |
|---|---|---|
| 永続形式 | 変えない | 版上げ（旧版は全走査か、導き直す経路の新設・#1640） |
| 起動の費用 | 全件の名前を 1 パス（ロードの区間） | 0 |
| 常駐 | 末尾の `Vec<u64>`（171 万件で約 0.2 MiB） | 0（`flags` の bit2） |
| 承認 | 自己承認の見込み | 人間承認（戻せない変更） |

## spike（計測用の試作・承認前に撤去）

`PathStore` に `plain: Bits` を足し、`adopt`・`from_parts` で全件を求め（rayon で 64 件ずつの語に並列）、`extend_with_roots` で
`false` を足す。`boundary_match` はビットで判定し、`name`・`ext` の読みを `Boundary` のときだけへ遅らせた。
`cargo test -p snotra-core --lib path_` は 105 件通った。spike はローカルブランチ `spike/path-plain-bit-1647`（`fed5856b`・push しない・
マージしない）へ退避し、作業ブランチには載せていない。

## 計測

2026-12-12 / HAL9000 / release / 基準 `2cfeb25f`（`origin/main`）を別の worktree に置き、別の `CARGO_TARGET_DIR` で 2 度ビルド（A・B）/ spike（N）/
実 `%APPDATA%\Snotra` を直読（Substring・migemo 有効・`include_path_env = true`・`result_limit = 200`・履歴 global 21 件）/ ツリー 1,696,676 件 /
A N B N B N A N の順に 8 本。実 `config.toml`・`index.bin`・`history.bin` の md5 は前後で一致した。`cache_hit = true`。
計測は、敵対的調査の枠（読み・grep だけで cargo は走らせない）と自分の grep に並走していた。基準が #1635 の記録（同じ系統で 5.6〜5.8 ms）より
高く出たのは、その負荷と整合する。順を交互にしたので A/B の判定には使えるが、絶対値は読まない。

`measure_path_query_frame_cost_at_operating_point` の p50（µs。4 構成の範囲）:

| クエリ | 基準（2 ビルド × 2 巡） | spike（4 巡） |
|---|---:|---:|
| `\zzz-no-such-path\`（0 件） | 6,192〜7,576 | 4,713〜5,762 |
| `\bin\` | 6,284〜7,590 | 4,779〜5,363 |
| `\program files\` | 5,829〜6,912 | 4,492〜4,967 |
| `c:\` | 15,845〜19,411 | 14,285〜16,208 |

- 0 件のクエリは 4 構成すべてで「spike の最大 < 基準の最小」を満たした（5,762 < 6,192）。縮みは約 1.5 ms で、issue の見込み 0.9 ms より大きい。
  name/ext の読みを `Boundary` へ遅らせた分を含み、分けていない
- `c:\` は構成によって幅が重なる（揺れが大きい）
- `measure_real_index_footprint` のロードの壁時計: 基準 16・16・16・15 ms、spike 17・17・17・17 ms（各 1 標本・ms 単位）。伸びは 1〜2 ms で、
  #1634 の前例（数 ms・揺れの幅と同じ大きさ）の内側にある。構築は両方 0 ms

## 敵対的調査（3b）の所見と採否

出力は `workspace/adversarial-1647.txt`。

- 壊せた
  - 「`from_parts` は構築の区間に入る」は偽（ロードの区間）— **採る**。上の「計測」と案の比較表を直した。費用はロードの壁時計で読む
  - 「約 171 万件」→ 1,696,676 件 — **採る**
  - `footprint_rows` に行を足さないと、`measure_real_index_footprint` の未帰属が約 0.2 MiB 増える — **採る**（計画の変更ファイルに入れる）
- 壊せなかった: 争点 1（flags の bit2 には書けない）・2（構築口は `adopt`・`from_parts`、構築後に変える口は `extend_with_roots` ほか本件に無関係のもの）・
  3（`child_match` は `Found`・`Miss` で name/ext を読まない。spike のビットは元の述語と同値）・4（0 件のクエリは非根の全件が
  `with_parent_match` を通る。計測と変更の分岐は同じ）・5b（実 config・`index.bin` 版 12・1,696,676 件）・6（列ファイル案は戻せない変更・#1640 は OPEN）
- ⚠️
  - `path_boundary_*` の fixture に拡張子が非 ASCII のエントリが無い。ビットが拡張子を無視する変異を既存テストが捕まえない見込み — **採る**。
    ビットとバイト走査の全件一致を見るテストの fixture に、非 ASCII の拡張子・区切り入りの名前を入れる
  - `adopt` でも全件を求めると、製品の cache-miss では `from_parts` と 2 度走査する — **採るが形は変えない**。`adopt` は `cfg(test)` の
    fixture（`PathStore::build`・`SearchEngine::new` 系）も通すので、導出を 1 か所に置いて両方の口から呼ぶ。cache-miss は走査を背景で
    待つ経路で、名前 1 パスの重複はそこに比べて小さい（計画の「不変条件と異常系」に書く）
  - 効果の帰属: 縮みはビット判定と、name/ext の読みを `Boundary` へ遅らせた分の合計で、分けて測っていない — **採る**（記録に書く）
  - 今日の計測が cache-HIT か — 計測の出力（`cache_hit`）で確かめる

## 未解決の疑問

- 読み込み時に求める費用が、#1634 の前例の内側に収まるか — 解消（上の「計測」。1〜2 ms）
- 0 件のパスクエリの p50 が、基準の 2 ビルドの揺れを超えて縮むか — 解消（上の「計測」。約 1.5 ms）
- 名前の連結バイト列の現在の規模 — 測っていない。ロードの伸びを直接測ったので、判断には要らない
