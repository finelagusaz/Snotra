# 調査: #1567 IndexMaterial を 1 つの形にし、組んだ索引を書き出して読み直す流れをやめる

## issue の要約

#1563 の /simplify と /code-review で見送った構造の整理。挙動と `index.bin` の線上表現は変えない（リファクタリング）。

1. `IndexMaterial` の 2 つの形（`Material::Tree` / `Material::Prepared`）を 1 つにし、PATH の追記を 1 本にする。
   列の積み忘れをコンパイルで捕まえる形にする
2. `assemble` で所有の列を組んだあと、書き出して解析し直す流れ（`into_column_file_form` / `save_columns_in`）をやめ、
   エンジンを組む口を `SearchEngine::from_columns` の 1 つにする
3. 書き出しの一時コピーを減らす（列ごとの `Vec<u8>` → 1 本の buf → `Backing::owned_from` で `Vec<u64>` へ）

受け入れ条件: `Material` の enum と形の判定（`is_prepared` など）が無くなる／PATH の追記で列を 1 つ積み忘れる変異が
コンパイルエラーかテストの赤になる／v11 の golden bytes が変わらない／走査して保存する経路のピークメモリが縮むか、
縮まない理由を記録する。

## 関連するファイル・シンボル

- `snotra-core/src/indexer.rs` — `IndexMaterial`（`inner: Material`）と `Material`（`Tree { tree, masks: Option<CachedMasks> }` /
  `Prepared { engine: Box<SearchEngine>, path_entries }`）。コンストラクタ `from_tree` / `derived` / `prepared` / `from_untrusted`。
  形で分岐するメソッド: `extend_with_path_entries`・`reject_path_candidates`・`len`・`materialize`・`is_prepared`・`into_inner`
- `snotra-core/src/search/build.rs`
  - `SearchEngine::from_material` — `Tree` は `new_with_cached_masks` / `new_from_tree` → `into_column_file_form`、
    `Prepared` は `set_kana` → `extend_with_path_entries`
  - `assemble`（所有の列から `SearchEngine` を組む・長さの `debug_assert`・`shrink_to_fit`・`names_have_path_sep`）
  - `new` / `new_with_migemo`（`Vec<AppEntry>` から・テストと計測が使う）→ `into_column_file_form`
  - `into_column_file_form` — `colfile::write` → `Backing::owned_from` → `colfile::parse` → `from_columns`
  - `set_kana`・`extend_with_path_entries`（PATH の末尾。列を 8 本手で push）・`reject_path_candidates`・`materialize`
- `snotra-core/src/search/path_store.rs` の `PathStore::extend_with_roots` と `snotra-core/src/index_tree.rs` の
  `IndexTree::extend_with_roots`（こちらは `self` を網羅分解する規律を持つ）
- `snotra-core/src/indexer/columns.rs` の `extend_cached_masks`（Tree 形の PATH 追記）
- `snotra-core/src/indexer/cache.rs`
  - `Material::Tree` を作る箇所: 初回の空（`IndexMaterial::from_tree(IndexTree::empty())`。`src-tauri/src/main.rs`・
    `src-tauri/src/indexing.rs` のテストにも）、保存先が引けない走査（`load_or_scan_with_stats` の `None` 分岐・
    `save_cache_sorted` の `config_dir` 無し）、旧版の `Skip`（v2〜v6 の `from_untrusted` / `from_tree`・v10 の `Skip`）
  - `Material::Prepared` を作る箇所: `save_columns_in`（走査・昇格の書き戻し）、v11 の読み込み
  - v10 の `Write` 分岐は `into_inner` で `Material::Tree` をほどき直している（`unreachable!`）
- `snotra-core/src/indexer/colfile.rs` の `write`（列ごとに `Vec<u8>` を作り `assemble` で 1 本へ）・`parse`
- `snotra-core/src/columns.rs` の `Backing::{Owned, owned_from}`
- テスト: `search/tests/build.rs`（`IndexMaterial::derived` / `from_tree` を 5 か所）・`search/tests/path.rs`・
  `indexer/tests.rs`（`from_untrusted` の長さ検証 5 本）・`indexer/cache/tests/v11.rs`・`indexer/cache/tests.rs`
- 計測: `snotra-core/tests/memory_footprint.rs`（`measure_real_index_footprint`・`measure_synthetic_scaling`。`#[ignore]`）

## 再利用できる既存のパターン

- `IndexTree::extend_with_roots` の網羅分解（列を足すとコンパイルエラーになる）
- `SearchEngine::from_columns` は `EngineColumns` を網羅分解して組む（列を足すとコンパイルエラー）

## 技術的な制約

- **検索の読み口は本体だけを読む形が速い**（本体と末尾の分岐・#1563 の「パスクエリの 1〜3%」）。`into_column_file_form` が
  所有の列を列ファイルへ通すのは、組んだ索引の列を本体に置くためである。単純に `assemble` の所有の列を末尾として
  持たせると、検索の読み口が全件で末尾の分岐を通る
- kana を `set_kana` で後から建てると末尾（所有）に置かれる。今は v11 で kana の節を持たないときだけ通る
- 線上表現（v11）は変えない。`v11_on_disk_format_is_stable` の golden bytes 2 つが守る
- `colfile::parse` の全件検証は、ディスクから来た値に対する安全の要件。自分で書いたバイト列にも今は通している
- `IndexMaterial::from_untrusted` の長さ検証（`indexer/tests.rs` の 5 本）は、旧版の `index.bin` を読む経路の守りで、残す

## 未解決の疑問

1. 1 つの形の中身: 「`SearchEngine`（列ファイル形）+ 保留中の PATH エントリ」に寄せるとき、Tree 形の作り手
   （空・保存先なし・旧版の Skip）はどこで、どの migemo の値でエンジンにするか。kana を本体に置けるか
2. 書き出して読み直す流れをやめる形: 所有の列を 1 本の 8 バイト境界の buf へ直接書き、`Backing::Owned` へ move して
   解析する（コピー 1 回）か、解析（全件検証）も省いて信頼済みの口で組むか
3. ピークメモリ: 走査して保存する経路の今のピークの内訳（所有の列・バイト列・`owned_from` の写し・書いたファイルのマップ）
4. 3 つの柱を 1 つの PR にするか分けるか

## 敵対的調査（`workspace/adversarial-1567.txt`）の採否

- **採る: 1 つの形にする利得は製品の頻度で見て小さい。** 実利用者の大半は v11 の読み込み（`Prepared`）を通る。`Tree` 形を作るのは、初回と読めなかったときの空の材料（`missed_without_scan`・メモで漏れていた作り手）、保存先が引けない走査、旧版の `Skip` で、旧版の `Skip` は製品では `load_cached_material` だけが着き、v10 は起動の昇格で v11 になる
- **採る: 1 つの形にする費用。** (a) `cache/tests.rs` の 3 本が `into_parts()` で `CachedLower` の `Collapsed` / `Raw` を観測しており、作り直しが要る (b) v11.rs の `mapped_index_with_path_tail_matches_an_owned_build` は、Tree 形の独立した実装（`IndexTree::extend_with_roots` + `extend_cached_masks`）で追記した結果と突き合わせている。1 本にすると独立した検算役が消える (c) `migemo_enabled` を受け取らない作り手が 4 つある（`load_cache_in`・`load_cached_material`・`load_cached_entries`・`missed_without_scan`）
- **採る: 網羅分解では積み忘れを確実には捕まえない。** 束縛した列の push を忘れても `unused_variables` の警告で、赤くなるのは CI の `clippy -D warnings` だけ。`mark_file_name_is_lower_name`・`any_name_has_path_sep`・`generation` の更新は分解で捕まえられない
- **採る: 「本体だけを読むほうが速い」の根拠は無い。** `SegVec::index` は本体も末尾も同じ分岐を通り、末尾形と本体形の速度差は測っていない。`into_column_file_form` の doc が挙げる理由は表現の統一である
- **採る: ピークの内訳を取り違えていた。** 走査して保存する経路の write の中では、engine（X）・列ごとの一時 `Vec<u8>` の組（X）・buf（倍々で最大 2X）が同時に生きる。`owned_from` の写しは保存か解析に失敗したときだけ。全体のピークが write にあるかは未測定（走査の `Vec<AppEntry>` や `derive_columns` の最中のほうが高い可能性）。今の計測コードは、どれも走査して保存する経路の write を切り出していない
- **採る（別件・小）:** `cache.rs` の 2 か所の doc（`upgrade_legacy_cache_in` が `IndexMaterial::derived` を通ると書く）は偽。`search/tests/build.rs` の kana の余剰容量の検知器は、出口が `into_column_file_form` の後なので常に 0 になり空虚（⚠️ 推論）
- 実 `index.bin` は v10（28.14 MiB）で、次に製品を起動すると 1 回だけ v10 の昇格を通る

## 裏付け（2026-12-01）

### 小さな誤り 2 件: どちらも成り立った

- `cache.rs` の `LoadCacheResult.material` の doc と `upgrade_legacy_cache_in` の doc は「`Write` は `IndexMaterial::derived` を通る」と書くが、昇格は `save_cache_sorted_in` → `new_with_cached_masks` → `save_columns_in` → `IndexMaterial::prepared` を通り、`derived` を呼ばない（#1563 で古くなった）
- `search/tests/build.rs` の `assemble_shrinks_parallel_vecs_to_fit` の kana の検査は空虚: `assemble` から kana の `shrink_to_fit` を外す変異で緑のまま、対照の lower の `shrink_to_fit` を外す変異では赤（「余剰容量が 12 B」）。kana は `new_with_migemo` の出口（`into_column_file_form` の後）で測るので、列ファイルへの写しで余剰が常に 0 になる。**製品の経路はどれも組んだ列を列ファイルへ写すので、`assemble` の `shrink_to_fit` 自体が製品では効き目を持たない**

### 走査して保存する経路のピーク（実 index.bin の corpus・784,020 件・release・一時の計数アロケータ・コミットしていない）

入力の `Vec<AppEntry>` は 130.95 MiB。値は入力を受け取った時点の live からの増減（MiB）。

| 区間 | 区間の peak | 終わりの live |
|---|---:|---:|
| `derive_columns`（入力を消費） | +60.5 | −86.1（ツリーとマスク約 45） |
| `new_with_cached_masks`（`assemble`） | −28.7 | −53.6（所有の索引 約 77） |
| **`colfile::write`** | **+140.9** | +63.7（索引 77 + バイト列 77.19） |
| `save_bytes` | +63.7 | +63.7 |
| 索引を捨ててマップ・解析 | +63.7 | −13.5 |
| 製品の `save_cache_sorted_in` 全体 | **+140.7** | −130.9 |
| `new_with_migemo` 全体（`into_column_file_form` を通る） | +141.5 | — |

- **全体のピークは `colfile::write` にある。** 書き出しの区間だけで、所有の索引（77）の上に 194 MiB が一時に乗る（列ごとの一時 `Vec<u8>` の組 約 77 と、倍々で伸びる buf）。入力を消費する前の `derive_columns` の頂（+60.5）より 80 MiB 高い
- 1 本の buf を目次から正確な大きさで確保し、列を直接写せば、書き出しの区間は「索引 77 + buf 77」になり、ピークは `derive_columns` の頂（+60.5）まで下がる見込み（約 −80 MiB）。`into_column_file_form` の経路（テストと計測）も同じ `colfile::write` を通るので同じだけ下がる
- 走査（`scan_all`）そのもののピークは測っていない（入力の 131 MiB に走査の一時が乗る）
