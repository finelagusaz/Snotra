# 計画: issue #1664（同点の比較を名前の先頭 8 バイトの鍵で前段から決め、履歴に当たりうるかをビット列で持つ）

調査は `workspace/research.md`、敵対的調査は `workspace/adversarial-1664.txt`。

## 目的と受け入れ条件

一致する件数の多いクエリで、上位を選ぶ比較と履歴の照合の費用を削る。並びと点数は 1 件も変えない（`SPEC.md` §4.3 は変えない。バグでも仕様変更でもない性能の変更）。

受け入れ条件:

1. `match_cost` の結果のダイジェストと件数が、基準（`origin/main`）と全構成・全行で一致する
2. GPD（`match_cost`・`path_query_cost` の at_operating_point、基準と交互に 6 本）で、`c:\`（実運用点）と Substring の `c` の p50 が、試作 N4（e902c62）と同じ程度に縮む（基準の最小より、変更後の最大が小さい）。0 件のクエリ（`qqqq`・`\zzz-no-such-path\`）は揺れの内に留まる
3. 起動の `post_main`（`npm run bench:startup`、GPD、基準と交互）の伸びが、ビット列を全件で組む費用の範囲に収まる（GPD の試作で 2.3〜8.0 ms）。この額を `PERFORMANCE.md` に記録する
4. HAL9000（実運用点・約 170 万件・migemo 有効）で、受け入れ条件 1・2 の計測を 1 組取り、あわせてビット列を全件で組む額（`record_launch` の中と、差し替え後の最初の検索に乗る額）を測って、`PERFORMANCE.md` に記録する
5. lib テスト・clippy・既存の検証チェックリストが緑

## 設計

### 先頭 8 バイトの鍵（列に持たない）

- `fn name_prefix_key(lower_name: &str) -> u64`: 先頭 8 バイトを大きい桁から詰め、足りない分を 0 で埋める。鍵の大小は `str::cmp` と同じ向きで、等しい鍵だけが文字列の比較へ落ちる
- `ScoredEntry` に `key: u64` を足し、`Ord` を score 降順 → `last_launched` 降順 → `key` 昇順 → `lower_name` 昇順 → `cmp_paths` にする。`PartialEq` も同じ連言にする。`key` は `lower_name` から導くので、第 3 キーの前に置いても順序は変わらない
- `ScoredEntry` はコンストラクタ `ScoredEntry::new(score, last_launched, lower_name, paths, index)` 1 つで作り、その中で `key = name_prefix_key(lower_name)` を求める（`key` と `lower_name` が食い違う値を作れなくする。テストのリテラルもこれへ寄せる）。製品で作るのは `score_one_entry` の `finish` だけで、候補はこの時点で名前のバイトを読んでいるので、追加のメモリ読みは無い
- `PartialEq` の `key` の連言は論理上は冗長（`lower_name` が等しければ `key` も等しい）だが、`Ord` と同じ連言にそろえる意図を doc に書く

### 履歴のビット列

- `SearchEngine` に `history_bits: HistoryBits` を持つ。`HistoryBits` は `covered: FxHashSet<Box<str>>`（覆っている末尾の集合）と `bits: Vec<u64>`（`i` 番が立つ ⟺ `i` の末尾が `covered` にある）
- `SearchEngine::sync_history_bits(&mut self, tails: &FxHashSet<&str>)`: 末尾の集合は `HistoryLookup::new` が検索ごとに作るものを渡す（集合を 2 度作らない）。`bits.len() != 件数` なら、`covered` を捨てて全件を組み直す（PATH エントリの追加の後もこちらへ来る）。そうでなければ、`covered` に無い末尾を集め、無ければ何もしない（µs）。あれば全件を 1 パス走査して（rayon で 64 件ずつ）、新しい末尾に当たる件のビットを立て、`covered` に足す
- `covered` は単調に増えるだけである。立ちすぎうるのは、そのプロセスで一度でも履歴に載り、その後 `prune` で消えた末尾の件に限る
- **消えた末尾（`prune`）はビットを下ろさない。** ビット列は「当たりうる」の上位集合で、立ちすぎは結果を変えない（`HistoryLookup` の doc の論証と同じ）
- `HistoryLookup` は `SearchEngine` のビット列を `Option` で借りる。`may_hit` は、履歴が空なら即 `false`（今と同じ）、ビット列を借りていればビットを引き、借りていなければ素の答え `may_hit_slow`（今の `may_hit` の中身）へ倒す。未同期の索引で `score_one_entry` を直接呼ぶテスト（`tests/basic.rs` の `score_at`）は後者を通り、範囲外を引かない
- 同期を呼ぶ場所:
  - `search_with_options` の入口。`max_results == 0` と空クエリの早期 return の後、`HistoryLookup::new` の直後に置く。履歴を変える経路（`record_launch`・`record_folder_expansion`・`prune`）と索引を替える経路（`complete_index_drain`・`extend_with_path_entries`）はすべてこの同期で覆われる（`workspace/plan-review-1664.txt` の母集団）
  - `Engine::from_material`（起動。最初の打鍵に全件の組み立てを乗せない）
  - `Engine::record_launch`（起動の後でウィンドウは隠れている。新しい末尾が増えたときだけ走査が走る）
  - **`complete_index_drain` と `record_folder_expansion` では同期しない。** どちらも engine lock の中で、前者は `RetiredIndex` をロックの外へ出した設計と逆向きになり、後者はフォルダの読み込みの前に乗る。差し替えの後・初めて展開したフォルダの後の最初の検索が、その費用を払う（差し替えは稀で、展開はそのフォルダの末尾が新しいときだけ）
- `Engine::new` は同期しない（製品は空の索引でしか呼ばない）。検索の入口が覆うことを doc に書く
- `extend_with_path_entries` はビット列を捨てる（件数が変わる）。次の同期で全件を組み直す（起動の経路では `from_material` の中で extend が先に走り、その後に `Engine::from_material` が同期する）
- 列ファイルには載せない（`columns_ref` の網羅パターンで「持たない」と書く）

## 変更するファイル

- `snotra-core/src/search/scoring.rs` — `name_prefix_key`（新設）、`ScoredEntry`（`key` を足す）と `Ord`・`PartialEq`・その doc、`HistoryLookup`（ビット列を借りる・`may_hit` / `may_hit_slow`・doc）、`score_one_entry` の `finish`
- `snotra-core/src/search.rs` — `SearchEngine` に `history_bits` を足す、`HistoryBits` 型（新設）、`sync_history_bits`（新設）、`search_with_options` の入口での同期
- `snotra-core/src/search/build.rs` — `assemble`・`from_columns` の初期化、`extend_with_path_entries` で捨てる、`columns_ref` などの網羅パターン
- `snotra-core/src/search/footprint.rs` — 網羅パターン 2 つ、ビット列の常駐の行
- `snotra-core/src/engine.rs` — `from_material`・`record_launch` で同期（`complete_index_drain`・`record_folder_expansion`・`new` は同期しない理由を doc に書く）
- `snotra-core/src/search/tests/ranking.rs` — `ScoredEntry` を組むテストの追従、鍵のテスト
- `snotra-core/src/search/tests/basic.rs` — `score_at` の追従（必要なら）
- `snotra-core/src/search/tests/history.rs` またはビット列のテストを置く既存のテストファイル（実装時に既存の履歴のテストの置き場所に合わせる）
- `PERFORMANCE.md` — 末尾に独立した H2 で、試作の計測（GPD）と変更後の計測（GPD・HAL9000・起動）を記録する

## 実装の順序

### Phase 1: 鍵

- [x] `name_prefix_key` と、その性質のテスト（下の T1）を先に書く（Red → Green）
- [x] `ScoredEntry` に `key` を足し、`Ord`・`PartialEq`・`finish` を直す。`ranking.rs` の既存テストを追従させ、T2 を足す
- [x] `cargo test -p snotra-core --lib` を緑にしてコミット

### Phase 2: ビット列

- [x] T3〜T6 を先に書く
- [x] `HistoryBits`・`sync_history_bits`・`HistoryLookup` の借用・`may_hit_slow`、`search_with_options` の入口の同期
- [x] `extend_with_path_entries` で捨てる、網羅パターンと footprint の行
- [x] `Engine` の 2 か所（`from_material`・`record_launch`）で同期し、`new`・`complete_index_drain`・`record_folder_expansion` には同期しない理由を doc に書く
- [x] lib テストと clippy を緑にしてコミット

### Phase 3: 計測と記録

- [x] GPD で基準と交互に `match_cost`・`path_query_cost`（6 本ずつ）・`bench:startup`（基準と交互）を測る（受け入れ条件 1〜3）
- [x] HAL9000 で同じ 2 本を基準と交互に測る（受け入れ条件 4）
- [x] `PERFORMANCE.md` に末尾の H2 として記録する（出所: 日付・機体・規模・版・標本数）

## 不変条件と異常系

- 並びは今と同じ: 鍵が違えば `lower_name` も同じ向きに違う。鍵が等しければ今と同じ比較へ落ちる
- ビット列は「当たりうる」の上位集合: `bits[i] == false` ならば `may_hit_slow(i) == false`。`prune` を経ていない履歴では、同期の後に等号で一致する
- `HistoryLookup` が借りるビット列の長さは件数と同じ（入口の同期の後に借りる）。借りていなければ素の答えへ倒すので、範囲外を引く経路は無い
- 履歴が空ならビット列は全 0 で、`may_hit` は偽（今と同じ）
- ロックの保持: 新しい末尾が増えたときだけ、`record_launch` の中で全件の走査（GPD で 2〜8 ms）が乗る。差し替えの後と、初めて展開したフォルダの後は、最初の検索が同じ額を払う

## テスト方針と検証コマンド

- T1 `name_prefix_key` の性質: 鍵が違う 2 つの文字列で、鍵の大小と `str::cmp` が一致する。入力に、短い／空／8 バイトちょうど／9 バイト以上で先頭 8 バイトが同じ／マルチバイトが 8 バイト目をまたぐ／先頭が同じで短いほうが前、を含める
- T2 同点の並び: 全件が同じ点になるクエリで、先頭 8 バイトが同じ名前（`microsoft edge` と `microsoft teams` など）と、同名で別のパスの組が、今と同じ順に並ぶ（既存の `search_result_order_is_stable_across_target_path_representations` も通る）
- T3 ビット列と素の答えの一致: global・query・folder_expansion の 3 つの表にキーを持つ新しい履歴（`prune` を経ない）と新しい索引で、全件について `bits[i] == may_hit_slow(i)`（同期の直後）
- T4 新しい起動: 履歴に無かった件を `record_launch` した後の検索で、その件が履歴の加点を受ける（ビット列が更新されている）。`record_folder_expansion` も同じ
- T5 消えた末尾: `prune` で消えたキーの件で、検索の結果が履歴の無い索引と同じ
- T6 PATH エントリ: `extend_with_path_entries` の後の検索で、PATH エントリの件が履歴の加点を受ける
- 変異注入は `/implement` の委譲先が行う（鍵の向きを逆にする、ビット列の同期を 1 か所外す、`extend` で捨てない）
- 検証コマンドは `docs/build-commands.md`「変更後の検証チェックリスト」の該当カテゴリと、上の計測コマンド（同文書「検索パフォーマンス計測」）

## `SPEC.md`・関連文書の更新

- `SPEC.md`: 変えない（並びも点数も変えない）
- `PERFORMANCE.md`: 記録を足す（上）
- `snotra-core/CLAUDE.md`: ファイルを足さないので、モジュール構成は変えない

## 新しく導入する用語

- 「先頭 8 バイトの鍵」（name prefix key）— (A) 標準の語で言える（「キー」）。doc の初出に一言の説明を添える
- 「履歴のビット列」（history bits）— (A)。`HistoryLookup` の doc に説明を置く
- どちらもほかのファイルへは写さないので、`docs/glossary.md` には足さない

## 未確定（実装前に潰す）

- [x] （裁定）製品化の形 — 決定カード「同点の比較を速くする形を、どれで製品化しますか」への回答「先頭 8 バイトの鍵を読み込み時に組む」（2026-12-13）。その後、敵対的調査の F2a を受けて「鍵を列に持たず、その場で作る」形（N4）を測り、列に持つ形（N3）と揺れの内で同じ速さだった（`research.md`）。計画は N4 の形で書き、承認の問いでこの変更を確かめる
- [x] （裁定）候補 2（履歴のビット列）を含めるか — 決定カード「どの候補から試作して GPD で A/B を取りますか」で「同点の比較を整数にする」を選び、試作は候補 1・2 の組で進めると伝えた。その後のカード「この 2 案を製品に入れる段へ進めますか」で「issue を立てて製品化へ進む」（2026-12-13）
- [x] ビット列をいつ組むか — 検索の入口で同期し（すべての経路を覆う）、起動（`Engine::from_material`）と `record_launch` でも先に同期する。`complete_index_drain` と `record_folder_expansion` ではロックの中に全件の走査を足さない（独立レビューの要対処 C を採った）。起動に 2〜8 ms（GPD）乗る額は受け入れ条件 3 で、HAL9000 の額は受け入れ条件 4 で測って記録する
- [x] 鍵の性質を Lean の定理にするか — しない。`formal/CLAUDE.md`「使う場所の基準」の 3 つ目（外部ライブラリの変換をまたぐ、またはテストで検知器を置けない）に当たらない。T1 の性質のテストで足りる

- [x] 独立レビュー（`workspace/plan-review-1664.txt`）の要対処 A・B・C と軽微 1・2・4〜7 を設計へ反映した。軽微 3（履歴が空でない索引で候補ごとにビットを 1 回読む）は試作の計測が揺れの内だったので受容する。軽微 8（PATH エントリの追加でビット列を捨てるのは不要）は、件数で判定する単純な形を優先して受容する

## 承認

- [x] 承認済み — 2026-12-13 / 問い: "この計画（鍵はその場で作る形）で実装に進めてよいですか" / 回答: "承認して実装へ進む"

## セルフレビュー

- リスク: 高（engine lock の中の処理と、スレッドをまたぐ `SearchEngine` の状態を変える）
- plan-review: 独立レビュー1体（Step 2・利用者の裁定が前提にあるため）
- エージェント数: 2（敵対的調査 1・独立レビュー 1）
- 要対処: 3 件（A 再構築の条件・B 未同期のビット列・C ロックの中の走査）。すべて設計へ反映した
- 未検証: HAL9000 での同期の額とロック保持（受け入れ条件 4 で測る）
- check スキル: なし（永続形式を変えない・UI モードを変えない。新しい関数の重複は `/implement` の `/dry-check` で、同期の競合は `/race-check` で見る）
- 散文の全件列挙: 該当なし（`prose:sweep` は Step 2b で走る。Step 2 を使った）

## 実装の記録

- 3a check: `/race-check` — `npm run race:boundaries -- --base origin/main` は ①〜⑧ すべて 0 件。`sync_history_tails` の rayon 走査は語ごとに別の `&mut u64` へ書くだけで、スレッドをまたぐ状態は `&mut SearchEngine`（製品では engine lock の中）に閉じる。[非該当]。`/dry-check` — 末尾の照合は `scoring::tail_in` 1 本を `may_hit_slow` と同期が共有する。ビットの読み（`bits[i / 64] >> (i % 64) & 1`）は製品の `may_hit` とテスト用の `history_bit` の 2 か所で、後者は `#[cfg(test)]`。重複の指摘なし
- ラウンド 1（fa0b44b・GPD）: verify:tree red（`cargo test -p snotra-core` の 1 件 `history_bits_cover_entries_added_by_path_merge`。足す前の検索と同じクエリで incremental の候補が使い回され、足した件が候補に入らない。テストの欠陥で、製品は PATH の件を最初の検索より前にしか足さない。`extend_with_path_entries` が incremental の状態を捨てないのは main からの形で、この PR では触らない）。委譲レビュー Critical 0・High 0・Medium 2（上のテスト／`sync_history_bits` が `recent_history` の doc と本体の間に挟まった）・Low 2（`PERFORMANCE.md` の記録がまだ無い／`record_launch` の doc の「ウィンドウは隠れている」が未検証）。すべて直した（テストは足す前を同期にする・doc を移す・記録を足す・文言を弱める）。主の変異 4 件はすべて赤（(c) は直したテストで赤を確認）。委譲先の変異 10 件のうち生き残り 5 件: PartialEq の key 連言・extend のリセットだけの削除は設計どおりの冗長、`from_material`・`record_launch` の同期の削除は性能だけの退行（`bench:startup` の `engine_build` で見える）、`covered.extend` の削除は性能だけの退行で、T3 に「覆った末尾を覚えている」の assert を足して捕まえる形にした
- ラウンド 2（d0c9bd1・GPD）: verify:tree green（A・E・F。snotra-core lib 877 passed・統合テストまで走った）。前回の 4 件はすべて解消。新しい指摘 2 件（`PERFORMANCE.md` の「上限に達するクエリはすべて縮んだ」が表と矛盾／順位の組み立ての額の出所）を直した。変異 (c) は直したテストで赤。委譲先の生き残り 3 件（覆った末尾を絞り込みに使わない・`from_material` と `record_launch` の同期の削除）はどれも性能だけの退行で、検知器を置かない（結果を変えないので挙動のテストでは捕まらず、走査回数を数える計装を製品に足すほどの額ではない。起動の額は `bench:startup` の `engine_build` に出る）
- HAL9000（2285e50）: verify:tree green（A・E・F・11 コマンド exit 0）。A/B は A N N A A N N A、結果は 114 行のダイジェストと 32 行の件数が一致、`c:\` 3.55 → 2.03 ms、Substring `c` 2.17 → 1.60 ms。同期の額 0.78〜1.06 ms、`record_launch` の新しい末尾 0.82〜0.95 ms・覆われた末尾 0.001〜0.006 ms、`engine_build` 0 → 1 ms。索引は 24.8 万件で、受け入れ条件 4 の「約 170 万件」は測った時点の実運用点と違った（記録に書いた）
- 最終（HAL9000 の記録を足した後・クラウド）: `npm run governance:check` 14 件 passed、`vitest run` 1405 passed。Rust の差分は 2285e50 から変わっていない
