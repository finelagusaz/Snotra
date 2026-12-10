# #1634 をコードから独立に導いた結果（plan-review 用・計画書は読んでいない）

- 対象 issue: #1634（パスクエリで、名前に区切りが無い索引では kana の照合と `score_one_entry` 冒頭の `entry_view(i)` も飛ばす）
- 計画の文書: **目にしていない**。`workspace/` の下は、このファイルを書く以外に読んでおらず、Glob もしていない。
- 根拠の起点 sha: ブランチ `perf/path-query-skip-kana-entry-view`（HEAD = `ddea7d56`）の作業ツリー

## 0. 事実の確認（コードで確かめたこと・確かめていないこと）

1. **kana の照合は `kana_query` を memmem で `kana_lower_names[i]` に当てる**。`search/scoring.rs` の `kana_substring_score` と、`score_one_entry` の `let kana_score = if primary_score.is_none() && kana_available { plan.kana_finder ... }` を読んだ。条件は `primary_score.is_none()` だけで、パスクエリかどうかは見ていない。`skip_name` のとき `primary_score` は必ず `None` なので、パスクエリでは kana の照合が全件に走る。
2. **`kana_query` は `prepare_query_plan` が作る**（`search/query_plan.rs`）。作るのは `norm_query.is_ascii()` が真で、`to_kana(norm_query)` が元と違い、英字が残らないときだけである。
   - `¥` を含むクエリは ASCII でないので、`kana_query` は常に `None` になる。
   - `/` は wana_kana 5.0.0 の `to_kana_node_tree.rs`（97 行付近）で `・` へ写る。
   - `\` は変換表に無く、`to_kana_with_opt` の「見つからなければそのまま通す」で残る。
   - したがって `kana_query` が区切りを含むのは、実質的に `\` だけである。ただし、`to_kana("\\bin\\")` と `to_kana("a/i")` の実際の値は**実行して測っていない**（ソースを読んだだけ）。Red のテストで固定する。
3. **wana_kana の変換表は、区切りを新しく作らない**。ソースで確かめた。
   - `*.rs` と `utils/*.rs` にある `Some("…")` の出力 562 件のうち、ASCII 可視字・`\`・`/`・`¥` を含むものは 0 件だった。陽性対照は `¥`・`\\` を拾い、`づ` を拾わないことを確かめた。
   - katakana → hiragana は字の番号をずらすだけで、それ以外の字はそのまま通る。
   - 確かめたのは**この版の表だけ**である。版を上げると変わりうる。
4. **`any_name_has_path_sep` は kana 列を測っていない**。測るのは `names_have_path_sep(names, lower, lower_file)`（`search.rs`）で、表示名・`lower_names`・`lower_file_names` の連結バイト列だけを見る。呼び出しは 3 か所ある。
   - `search/build.rs` の `assemble`
   - `indexer/colfile.rs` の `parse`（`names_have_path_sep([names_blob, ""], &lower, &lf)`）
   - `extend_with_path_entries` の手書きの OR（`contains_path_sep(&entry.name) || lower… || Text(s)…`）
5. **列ファイルの kana 列は、中身を導出し直して検証していない**。`colfile.rs` の `kana_of` → `arena_of` が確かめるのは、オフセット・UTF-8・文字境界だけである。`to_kana(lower_name)` と一致するかは見ない。
   - 一方、`arena_of` は kana の blob を UTF-8 として全件読む。そのため、区切りを 1 パス余計に探しても、新しいページには触らない（`PERFORMANCE.md`「冷えたキャッシュと hide 後の最初の検索（#1565）」の「中身を読むのは名前・lower・lf・kana のアリーナ」）。
6. **`entry_view(i)` の結果は、照合のあとにも読まれる**（`score_one_entry`）。
   - `finish` クロージャ: `ScoredEntry { lower_name: v.lower_name, … }`。これは tie-break の第 3 キーで、`ScoredEntry::Ord` の `self.lower_name.cmp(other.lower_name)` に入る。
   - `with_normalized_key` の中: `v.entry.is_folder()`（`folder_boost`）。
   - `has_dot` の分岐: `v.entry.file_name_is_lower_name()` と `v.lower_file_name`。どちらも `!skip_name &&` の短絡の後ろにある。
   - **ゆえに `entry_view` は消せない。一致が決まるまで遅らせるだけである。** 削れるのは一致しなかった候補の分であり、`c:\` のように全件が一致するクエリでは効かない。
7. **`path_query_cost.rs` の doc は、すでに事実と食い違っている**。doc には「パスクエリは必ず英字を含むので `kana_query` は常に `None`」とある（`snotra-core/tests/path_query_cost.rs` 392〜395 行・403〜404 行）。一方 `PERFORMANCE.md` 4682 行は、`\bin\` で kana クエリ「\びん\」が生じると記録している。
8. **期待できる効果は小さく、揺れと区別しにくい**。`PERFORMANCE.md`「パスクエリの時間を 168 万件で区間に分ける（#1613）」の表では、`\bin\` の M_kana（kana を殺した版）が 9.8〜9.9 ms、A（無変異）が 9.9〜12.3 ms だった。kana を飛ばした効果は、A の揺れの内側にある。同じ節は、揺れ（1.5〜2.5 ms）より小さい差を候補へ帰属させない、としている。
   - 4682 行の「+1.0〜1.3 ms」は、migemo の有無を比べた別の計測である。
   - `entry_view` の削減は測られていない。近い試み「試みたが効かなかった: 名前の読みの高速路」（4462 行）は効かずに取り下げられている。ただし、あれは読みを速くする試みで、今回は読みを消す試みである。

## 1. 変更が要るファイルとシンボル

### 製品コード

| ファイル | シンボル | 変えること |
|---|---|---|
| `snotra-core/src/search/query_plan.rs` | `QueryPlan`（新フィールド。例: `kana_query_has_path_sep: bool`）、`prepare_query_plan` | `kana_query` に `crate::query::contains_path_sep` を当てた結果を、検索 1 回に 1 度だけ持つ。**`needle_has_path_sep` と `has_path_sep` は流用しない**（§3-1）。フィールドの doc は、`needle_has_path_sep` の doc と同じく、取り違えてはならない理由を持つ。`kana_query` 自体を `None` に潰す実装にはしない（§3-4） |
| `snotra-core/src/search/scoring.rs` | 新しい述語 `skips_kana_match(plan, any_name_has_path_sep)`（`skips_name_match` の隣） | `plan.kana_query_has_path_sep && !any_name_has_path_sep`。doc は Lean の定理を指し、「変えると G-formal-links の指紋が赤になる」を添える（`skips_name_match` と同じ形） |
| 同上 | `score_one_entry` | (1) kana の分岐の条件に `!skip_kana` を足す。(2) 冒頭の `let v = self.entry_view(i);` を、名前を照合するときと一致が決まった後へ遅らせる。`finish` と `folder_boost` は一致した後で `entry_view(i)` を引く。`has_dot` の分岐は `!skip_name` の内側だけで読む |
| 同上 | `score_one_entry` の doc「内部順序の不変条件（性能）」、関数冒頭のコメント「**必ず関数先頭**（entry_view / UTF-32 変換より前）」 | `entry_view` の位置が変わるので書き直す（事前フィルタを先頭に置く不変条件は残る） |
| 同上 | `entry_view` の doc（「通った先で読むのは**どのみち照合に要る文字列**であって余分な読みではない」） | パスクエリで名前の照合を飛ばすときは、読まなくなった。その前提を書き添える |
| 同上 | `skips_name_match` の doc | `entry_view` の遅延もこの述語に依ることを 1 行足すか、遅延の側のコメントからここを指す。述語の本体を変えなければ指紋は変わらない（doc とコメントは指紋に入らない・`formal/CLAUDE.md`） |
| `snotra-core/src/search.rs` | `names_have_path_sep`（推す案 (b) のとき）、`SearchEngine::any_name_has_path_sep` のフィールド doc | kana の blob も舐める（引数を足す）。フィールド doc の「照合に使う文字列（`entry_view` が返す `lower_name` / `lower_file_name`）」に kana を足し、「false のとき kana の照合も飛ばす」を足す。**指紋が赤になる**（`SkipName.lean` の `-- 対応: … names_have_path_sep`） |
| `snotra-core/src/search/build.rs` | `assemble` の末尾（`engine.any_name_has_path_sep = super::names_have_path_sep(...)`）、`set_kana`、`extend_with_path_entries` | (b) のとき、kana の blob を測りに入れる。`set_kana(true)` で kana を建てたら `|=` で測り足す。`extend_with_path_entries` の `if migemo_enabled { let kana = entry_kana(..) }` で `contains_path_sep(&kana)` を OR する。`set_kana(false)` で kana を捨てたときは、フラグを下げない（保守側） |
| `snotra-core/src/indexer/colfile.rs` | `parse` の `names_have_path_sep` の呼び出し、`//!`「`any_name_has_path_sep` はファイルに持たず、検証のついでに測り直す」 | (b) のとき、`kana` の blob も渡す。`//!` に kana を含めることを書く |
| `snotra-core/src/search.rs` | `search_with_options` の `kana_available` | **変えない**ことを推す（§4-2） |

### 定理（`formal/`）

| ファイル | 変えること |
|---|---|
| `formal/Snotra/Search/SkipName.lean`（または新しいファイル） | kana の定理を足す。`-- 対応:` に `scoring.rs skips_kana_match`、`scoring.rs kana_substring_score`、`query_plan.rs prepare_query_plan`（または kana の区切りを判定する小さな関数を切り出してそれ）を足す。`names_have_path_sep` の指紋は書き換える（読み直してから） |
| `formal/CheckAxioms.lean` | 新しいファイルにしたときは、主定理を `canaryTheorems` へ足す |
| `formal/Snotra.lean` | 新しいファイルにしたときは import を足す |
| `formal/CheckModels.lean` / `formal/model-cases.txt` | 写した関数が実行できる形なら照合へ足す。kana の判定は `contains_path_sep` と同じなので、新しい表は要らない見込みである（判断は §4-4） |

### 文書

| ファイル | 所在 | 変えること |
|---|---|---|
| `docs/architecture.md` | 「スコアリングの内側」の段の表（name / file_name スコアの行、kana スコアの行の「走る条件」） | 「パスクエリで、名前（kana を含む）に区切りの無い索引では走らない」を足す |
| `snotra-core/tests/path_query_cost.rs` | `migemo_enabled` の軸の doc（392〜395 行）、「掃かない」の doc（403〜404 行） | 「パスクエリでは kana は常に `None`」は偽なので直す。効果を測るなら `\bin\` の行を足す（#1613 は一時に足していた） |
| `PERFORMANCE.md` | 新しい「採用:」または「却下:」の節。4682 行「削れる区間の候補である（試していない）」 | 計測の結果を書き、4682 行から新しい節を指す。採る基準は測る前に決める（#1526 の節の形） |
| `snotra-core/CLAUDE.md` | 「クロスモジュール不変条件」 | 案 (b) なら、`names_have_path_sep` が kana も測ることは同関数の doc が正本なので、ここは触らないで済む見込みである。案 (c) なら、並列の列ではないので「実装前チェック」の対象外である |
| `SPEC.md` | — | **触らない**。結果・順位・スコアを変えない最適化で、§4 の記述は変わらない |

## 2. 新しく要るテスト・検知器・定理と主張

### テスト

1. **`/` のクエリでも kana の一致が残る（全モード）**。置き場所は `search/tests/migemo.rs` か `path.rs`。
   - 例: 表示名 `あ・い`（区切りなし）。`target_path` は当たらない別ドライブにする。migemo を有効にして建てる。クエリは `a/i`。
   - 主張: 3 モードで 1 件返る。kana が唯一の一致の経路である。
   - 落とすべき変異: kana を飛ばす条件に `needle_has_path_sep` か `has_path_sep` を使う版（`/` は needle に残るが、`kana_query` では `・` になる）。
   - `to_kana("a/i") == "あ・い"` は実測していない。テストの前提として assert で固定する。
2. **kana の区切りの判定は、`kana_query` で行う**（上と対になる陽性側）。
   - クエリ `\bin\`、名前は `びん`。`any_name_has_path_sep` が偽の索引では、kana の照合が呼ばれない。結果は変わらないので、挙動テストでは区別できない。
   - これは単体テストで固定する。`plan.kana_query_has_path_sep` が真になること、`skips_kana_match` が真を返すこと。性能の主張は計測で持つ。
3. **kana 列が区切りを含む列ファイルでは、フラグが立つ**（案 (b)）。置き場所は `indexer/colfile/tests.rs`。
   - 既存の `path_separator_in_a_name_is_measured_not_read_from_the_file` の隣に置く。kana の blob の 1 件を `\` を含む字列に差し替えたファイルを `parse` し、`any_name_has_path_sep` が真であることを見る。
   - 主張: kana 列の区切りを、ファイルを信じずに測っている。kana を測る経路を外す変異で赤になる。
4. **PATH 併合と migemo 有効で、フラグが静かに立たない**（立つ向き。立つと削減が全損するだけで、結果は変わらない）。
   - 既存の `path_env_merge_does_not_raise_any_name_has_path_sep` は `new_from_tree(tree, false)` で、kana を通らない。migemo 有効の版を足す。
   - `set_kana(true)` → `extend_with_path_entries(.., true)` の経路（`from_material`）も通す。
5. **遅らせた `entry_view` で、順序とブーストが変わらない**。
   - パスクエリで、同じ点の候補が複数あり（tie-break が `lower_name` まで落ちる）、フォルダ展開と起動の履歴を持つ fixture を使う。
   - `any_name_has_path_sep` を強制で `true` にした同じエンジン（全部の最適化が無効になる）と、`(name, path)` の列を順序ごと比べる。
   - 既存の `path.rs` 544〜580 行付近（`record_folder_expansion("c:\\Y\\proj")`）に履歴つきのパスクエリがあるので、その fixture を流用できるか先に見る。空の履歴だけでは `folder_boost` の読みを検出しない。
6. **実 index の A/B**。既存の `skipping_name_scoring_changes_nothing_over_real_index`（`#[ignore]`）は `new_with_migemo(.., false)` で建てるので、kana の経路を 1 度も通らない。
   - migemo 有効の版（または軸）を足し、クエリに `\bin\` 系を足す。
   - baseline は `any_name_has_path_sep = true` にする。これで 3 つの最適化（name・kana・`entry_view`）が同時に無効になる。
   - 前提（kana 列を含めて区切りが 0 件）の assert は、kana も含む意味に読み替える。
7. （案 (a) を採るときだけ）**`premise_to_kana_introduces_no_path_separator`**。
   - 全コードポイントの 1 字と、ASCII の短い列について、`contains_path_sep(to_kana(s))` が真なら `contains_path_sep(s)` も真であることを測る。
   - wana_kana は列で変換する（`TO_KANA_NODE_TREE.get(&chars[curr_pos..])`）ので、1 字だけでは母集団が足りない。変換表のキーの列を全部当てる形が要る。

### 定理（`formal/CLAUDE.md`「使う場所の基準」を当てた結果）

- 基準 1「入力に上限が無い」と基準 2「破れても黙って結果が変わるだけ」は満たす。
- 基準 3「外部ライブラリの変換をまたぐ、またはテストでは検知器を置けない」も満たす。kana の照合は memchr（仮定 (S)）をまたぎ、`kana_query` は wana_kana をまたぐ。
- したがって、論証の正本を Lean に置くのが規範どおりである。散文で doc に書くのは規範に反する。
- 主定理（案）`skip_kana_sound`: `find` が仮定 (S) `find_infix` を満たし、照合器へ渡す `kq` が区切りを含み、kana の名前 `kn` が区切りを含まなければ、`find kq kn = none`。
  - `SkipName.lean` の `hits … .sub` と同じ形なので、`skip_name_sound` の `.sub` の場合へ落とす系として書ける。
  - **`kq` は `to_kana nq` として写す**。`to_kana` は中身の見えない変数に置く（「外部の変換を恒等だろうと展開しない」）。
- 反例の定理（案）`kana_sep_necessary`: 区切りを `nq` で見て（`hasSep nq`）`kq = to_kana nq` で見ないと、偽になる。
  - `to_kana` が区切りを別の字へ写す（`/` → `・`）だけで、仮定 (S) を満たす `find` のもとで `kn = ['・']` に当たる。
  - `needle_sep_necessary` と同じ形である。これが §2-1 のテストの理論側の対になる。
- kana 名の側の前提（`¬ hasSep kn`）:
  - 案 (b)/(c) では、構築時の実測なので Premises に置かない。`skip_name_sound` の `hn` と同じ扱いにする。
  - 案 (a) では、`to_kana` が区切りを作らないことを Premises の field に置く。検知器は §2-7 の `premise_` テストにするか、`契約:` を付ける。

## 3. 変えてはならない不変条件と、壊しうる落とし穴

1. **kana を飛ばす条件の区切りは、`kana_query` そのもので見る**。`skips_name_match` を流用して `skip_name` で kana も飛ばすと、`/` を含むクエリで kana の一致だけが黙って消える。例は `a/i` → `あ・い` で、名前 `あ・い` に当たるはずのものである。
2. **kana 名が区切りを含まないことは、実測で閉じる（または契約として明示する）**。
   - `any_name_has_path_sep` は今は kana 列を測っていない。それを「kana も区切りを含まない」と読み替えるのは、wana_kana の実装に黙って依存することになる。
   - 列ファイルの kana 列は導出し直して検証していないので、壊れたファイルを信じることにもなる（`colfile.rs` の `//!` が退けている形）。
3. **`entry_view` は遅らせるだけで、消さない**。
   - `ScoredEntry.lower_name` は tie-break の第 3 キーである。`entry_view(i).lower_name` と同じ解決（`lower_names.get(i)` が `None` なら `entries.name_at(i)`）を通す。
   - 「表示名で代える」「`lower_names.get(i)` だけを読む」などの近道をすると、パスクエリで同じ点が大量に出たとき（`c:\` は全件が位置 0）、**順序だけ**が静かにずれる。
4. **`plan.kana_query` を `None` に潰さない**。`IncrementalCache::update` が `prev_kana_query` を書き、`can_reuse` の `kana_monotonic` が読む。
   - パスクエリでは `caches_candidates` が偽なので、今は再利用されない。それでも、plan の意味を変えると、述語の read と write の対の前提を変える。
   - `prepare_query_plan` は `self` に依らない自由関数で、索引のフラグを plan に入れると、その設計も崩れる。
5. **事前フィルタは関数の先頭に置き、`has_path_sep` のときは飛ばす**。この位置と条件は変えない。
6. **`needs_fn_score` の `!skip_name &&` の短絡は残す**。外すと、`v` が無いのに `v.entry` を読むか、`skip_name` のときに file_name の照合が全件に戻る。
7. **`kana_available` の役割を保つ**。これは migemo 無効で建てた索引への `kana_lower_names.get(i)` の範囲外 panic を防ぐガードで、意味を混ぜない（§4-2）。
8. **`#[inline]` のホットループの codegen を保つ**。`entry_view` の呼び出しを `finish` の中へ動かすとクロージャの捕捉が変わり、fold 内の codegen に効きうる。計測で確かめる。
9. **安全側に倒す初期値を保つ**。`any_name_has_path_sep` は `true` で組んでから測る（`assemble` のコメント）。kana を測る経路を足しても、測る前の値は `true` のままにする。`set_kana(false)` でフラグを下げる経路を作らない。
10. **区切りの判定は 1 関数を通す**。kana の側でも `crate::query::contains_path_sep` を使い、`contains(['\\','/','¥'])` などを書き下ろさない（`query.rs` の doc：両辺を別の判定で見ると論証が切れる）。

## 4. 判断が分かれうる点

1. **kana 名に区切りが無いことの根拠**
   - (a) 契約: `to_kana` が区切りを作らないことを、Lean の Premises と検知器（§2-7）で持つ。構築の費用は 0 である。ただし、列ファイルの kana 列（検証していない）を信じることになる。また、wana_kana の変換は列に依存するので、検知器の母集団を作りにくい。
   - (b) 実測: `names_have_path_sep` に kana の blob を足し、既存のフラグへ OR する。フィールドは増えない。`set_kana`・`extend_with_path_entries`・`colfile::parse` で測る必要があり、`names_have_path_sep` の指紋が赤になる。kana に区切りが出たら（実際には出ない）、名前を飛ばす最適化も止まる。止まる向きは安全側である。
   - (c) 実測し、別のフィールドに持つ（`any_kana_has_path_sep`）。名前の最適化と切り離せる。代わりに、`..` を書かない分解（`assemble`・`columns_ref`・`from_columns`・`extend_with_path_entries`）、`EngineColumns`、`footprint.rs` へ波及する。`snotra-core/CLAUDE.md`「フィールドを足す前に導出を検討」にも当たる。
   - **推すのは (b)**。理由は 3 つある。
     - フィールド doc の「契約ではなく構築時の実測」と、`colfile.rs` の「ファイルの値を信じない」に、そのまま揃う。
     - parse では kana の blob は UTF-8 検証で全件読まれているので、追加費用は memchr の 1 パスである。この点は未計測なので、構築時間を 1 度測る。
     - 結び付きの代償は「安全側に止まる」だけである。
   - (c) を採る理由が出るのは、kana の測定で名前の最適化が実際に止まる索引が見つかったときである。
2. **kana を飛ばす判定の置き場所**
   - (i) `score_one_entry` の中で、`skip_name` と並べて `skip_kana` を評価する。
   - (ii) `search_with_options` で `kana_available` に `&& !skips_kana_match(..)` を畳み込む。検索 1 回に 1 度で済む。
   - **推すのは (i)**。`kana_available` の doc は panic を防ぐガードとしての意味を持つ。(ii) は 2 つの意味を 1 つの名前に混ぜる。どちらも値は検索ごとに一定なので、分岐予測の差はほぼ無いとみる（未計測）。
3. **`entry_view` の遅らせ方**
   - (i) `let v = (!skip_name).then(|| self.entry_view(i))` とし、一致の後で `v.unwrap_or_else(|| self.entry_view(i))` とする。
   - (ii) 名前を照合する分岐の中でだけ `lower_name` などを読み、`finish` と `folder_boost` では常に `entry_view(i)` を引き直す。
   - **推すのは (i)**。名前の照合が当たった候補で `entry_view` を 2 度引かない。どちらにしても、一致した候補の読みの数は今と同じか少ない。
4. **定理を新しく書くか、`skip_name_sound` を名指すだけにするか**
   - kana の照合は `.sub` と同じ形なので、`skip_name_sound`（`m := .sub`、`nq := kana_query`）で足りる、という見方がある。
   - ただし、そう名指すには `hq : hasSep (chars (toU32 nq))` を `kana_query` に読み替える必要がある。区切りを `nq`（`norm_query`）で見て `to_kana` の像で見ない誤りは、`to_kana` を変数に置いた定理でなければ現れない（`formal/CLAUDE.md`「#1588 の破れは変数に置いたから見つかった」）。
   - **推すのは、`to_kana` を変数に置いた小さな定理と反例の定理を足すこと**。`hits` を共有するので、`SkipName.lean` に置くのが自然である。
5. **効果の測り方と、採らない場合**
   - #1613 の表の上では、kana を飛ばした効果は揺れの内側にある。#1526 と同じく、採る基準を測る前に決める（例: `\bin\` と `\zzz-no-such-path\` の p50 で、B が min(A, A') より |A − A'| を超えて速い）。
   - 基準を満たさなければ「却下:」として記録する、という分岐も計画に置くべきである。
   - `entry_view` の遅延は、`\zzz-no-such-path\`（0 件・全候補が不一致）で最も効くはずである。

## 5. 範囲の外で気づいたこと

- `path_query_cost.rs` の「パスクエリは必ず英字を含む → kana は常に None」は、今回の変更と無関係に、すでに偽である（§0-7）。今回直す範囲に入れるのが自然である。
- `extend_with_path_entries` は、`names_have_path_sep` を通らずに区切りの OR を手で書いている（`contains_path_sep(&entry.name) || …`）。「舐める列を片方だけ変えると片方の経路でだけ照合を飛ばす」（`names_have_path_sep` の doc）の第 3 の経路である。案 (b) で kana を足すとき、ここだけ足し忘れる危険がある。テスト §2-4 の migemo 有効版がそれを見張る。
