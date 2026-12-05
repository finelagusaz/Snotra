# 計画 — issue #1593 Fuzzy で µ と打っても µTorrent が出ない

## 目的と受け入れ条件

照合の前の正規化で、大文字にすると同じ字になる字（`µ`↔`μ`、`ς`↔`σ` など）を 1 つに揃え、照合器（nucleo-matcher 0.3.1）には畳ませない（`ignore_case=false`）。照合器は等号で比べるだけになる。

- A1: 畳み込みが効く全字について、別形を名前とクエリに入れ替えても、Prefix・Substring・Fuzzy のすべてで当たる。オラクルは製品の `fold_char` を使わず、nucleo の `to_lower_case` から独立に組む。製品の経路（`SearchEngine::search`）を通す。母集団は全コードポイントから導き、手で並べない
- A2: issue の表の 4 件に加え、`μ`・`μt`・`μtorrent` で `µTorrent` が 3 方式すべてで当たる。名前 `μ…` をクエリ `µ` で探す向きも当たる。`ος` で `νομος` が Substring・Fuzzy で当たる
- A3: フォルダ展開の絞り込み（`folder.rs` の `filter_sorted`）でも、3 方式で A2 と同じく当たる
- A4: 正規化の冪等性と借用/所有の一致が、全コードポイントと 2 字の列で保たれる（既存の検知器が通る。参照実装 `reference_fold_once` は独立に畳む）
- A5: 照合器は大文字小文字を畳まない。`to_lower_case(d) != d` の全コードポイント d で、`fuzzy_match_score(d, to_lower_case(d))` が `None` になる（ASCII と Unicode の両経路）。`to_lower_case` が写す先と元は、正規化の後に同じ文字列になる（`case_fold_partners_normalize_to_the_same_string`・全コードポイント）。実装時の変更: 「出力が `to_lower_case` の不動点」はチェロキー文字の小文字（表では大文字へ写る）で偽になり、要る性質でもない（照合器は畳まない）。要るのは畳み込みの組が正規化で揃うことなので、それを測る。スコアは文字クラスだけに依り、`ignore_case` に依らない（nucleo の `char_class_non_ascii` は `is_lowercase` を先に見る）
- A6: v10・v11 の `index.bin` は読まない（cache-miss）。全走査を 1 回やり直し、その後は新しい正規化で当たる
- A7: 履歴の `µ` と `μ` のクエリキーは、読み込みで 1 つに統合される（`migrate_normalize_keys`。版上げは要らない）
- A8: 速さ。ASCII の正規化（借用路・所有路）は今と同等である（同日 A/B、揺れは約 10%）。`tests/match_cost.rs` と `search_allocations` の確保回数が変わらない。`folder.rs` の絞り込みの増分を記録する

## 方式（レビューで決めたこと）

- 畳み込みの位置: `fold_char` の**最初の小文字化の前**に、nucleo の `chars::to_lower_case`（単純ケースフォールディング）を当てる（`c → to_lower_case(c) → to_lowercase → fold_latin → to_lowercase`）。非 ASCII だけに当てる（ASCII は飛ばす）。全コードポイントで測った結果は次のとおり（実装・永続化レンズの複製）。
  - 現行から変わる字は 21 字で、冪等でない字は 0 字。2 字の列の検知器も通った
  - 末尾に置く案は採らない。`ẛ` で冪等性が割れ、チェロキー文字が大文字側へ寄り、照合器の文字クラスが変わる
  - 実装の後、全コードポイントと 2 字の列で冪等性を測り直す（3 字以上の列は、既存の検知器の母集団に従う）
- 表: nucleo 0.3.1 の `to_lower_case` を使う。Unicode 15.0 の CaseFolding（C+S）と、全コードポイントで食い違いが 0 件だった。`fold_latin` の 0.3.1 の写像と同じく、ダイジェストで固定する。照合器の版を上げたら赤になる。`ADR-latin-fold-own-mapping` は U+1D00 以降の壊れた `normalize` の表を退けた記録で、この表とは別物である
- パスマッチング（§4.1）は畳まない。`normalize_entry_key` の出力は `history.bin` の永続キーそのもので、`café\` を畳まない既存の方針と揃える。SPEC §4.1 に残余として書く
- `index.bin` は版を 11→12 に上げる。v10 と v11 は、v7〜v9 と同じく cache-miss にする。v10 の分岐は旧い派生列をそのまま書き戻すので、そこを通すと古い正規化が v12 に焼き込まれる。名前から作り直して書き戻す案は採らない。理由は 2 つある。過去 3 回の意味だけの版上げが cache-miss だったこと。ツリーから作り直して昇格させない #1326 の規則と衝突すること
- 費用: 全走査 1 回。この機械の実測は 80〜94 秒（scan-log）。その間は空の索引で、検索に何も出ない。PR 本文に書く

## 変更するファイル

- `snotra-core/src/query.rs` — `fold_char` に畳み込み、doc。`reference_fold_once` を独立に畳むよう直す。`fold_char_below_1d00_is_pinned` の「出力が ASCII」の assert と PINNED を、畳み込みと分けて固定し直す。畳み込みの表のダイジェストの検知器。A5 の後半（不動点・`is_upper_case`）の検知器
- `snotra-core/src/search/scoring.rs` — `matcher_config` で `ignore_case=false`、doc
- `snotra-core/src/search/tests/basic.rs` — A1・A2、A5 の前半（`fuzzy_match_score` で畳まない）
- `snotra-core/src/search/tests/path.rs` — `premise_skip_name_case_fold_creates_no_separator` を A5 の前半の検知器の名前と注記へ置き換える（空虚に通るので残さない）
- `snotra-core/src/search/tests/ranking.rs` — `premise_prefilter_fold_keeps_normalized_ascii` を消す（空虚に通る）。`to_lower_case` の import を整理する。`query_mask_is_taken_from_normalized_query` に ASCII へ畳まれる字（`ẛ`）を足す
- `snotra-core/src/folder.rs` — A3 のテスト（`filter_sorted`、3 方式）
- `snotra-core/src/history.rs` — A7 のテスト（`migrate_normalize_keys_merges_query_keys_recorded_by_the_old_normalizer` に倣う）
- `snotra-core/src/indexer/cache.rs` — `INDEX_CACHE_VERSION` 12、v10 の分岐を cache-miss へ、`INDEX_V10` などの doc、版の履歴
- `snotra-core/src/indexer/cache/tests.rs`・`snotra-core/src/indexer/cache/tests/v11.rs` — 次の 3 つを直す。`frozen_v10_upgrades_to_v11_through_load_cache_in`・`frozen_v10_is_not_rewritten_with_skip`・`load_cache_in_reports_the_version_it_actually_read` の v10 分岐。`GOLDEN_V11`・`GOLDEN_V11_KANA` は版のバイトを直す。v10・v11 の凍結バイト列が cache-miss になるテストを足す（`µ` を含む名前で、期待値は走査入力から取る）
- `snotra-core/src/indexer/breakdown.rs` — `cache_byte_breakdown_in` の旧版の扱い（`snotra-core/CLAUDE.md` の版上げチェックリストに従う）
- `snotra-core/CLAUDE.md` — 版上げのチェックリスト・v10 の記述
- `formal/Snotra/Search/SkipName.lean` — `eqIC` に `eq_exact : eqIC c d = true → c = d` を足す（`検知器:` は A5 の前半のテスト）。(Z2) を補題へ下げる。冒頭の doc。`matcher_config` の指紋
- `formal/Snotra/Search/Prefilter.lean` — (A) の field と `eq_ascii_necessary` を消す、または `eq_exact` から導く。反例を `eq_exact` を外すと偽になる形へ
- `SPEC.md` — §4.2 に 1 行。§4.1 に「パスマッチングは畳まない」
- `PERFORMANCE.md` — A8 の記録

## 実装の順序

1. 失敗するテスト（A1・A2・A3・A5）を書く（Red）
2. `fold_char`・`reference_fold_once`・`matcher_config`・`fold_char_below_1d00_is_pinned` を同じコミットで変える（中間で赤にしない）
3. 空虚になる `premise_*` の置き換えと import の整理
4. 版上げ・v10 の cache-miss・cache のテスト・breakdown・`snotra-core/CLAUDE.md`
5. 履歴のテスト
6. formal（定理・指紋）。`model-cases.txt` が変わらないことを `formal_model_cases_match_current_functions` で確かめる
7. SPEC §4.1・§4.2
8. A8 の測定と記録

## 不変条件と異常系

- 正規化は冪等である（履歴キーの再正規化が割れない）
- 照合器に渡す名前と needle は同じ関数で畳まれ、照合器は等号で比べる
- 古い正規化で書いた派生列を、どの版の分岐からも v12 として書き戻さない
- 畳み込みで非 ASCII が ASCII になる字は `ẛ`→`s` の 1 字。マスクはクエリと名前の両方が同じ正規化を通るので、意味は保たれる（`query_mask_is_taken_from_normalized_query` で固定）

## テスト方針と検証コマンド

- 委譲先が変異注入で確かめる。どの変異でどのテストが赤になるはずかは、次のとおり
  - `ignore_case=true` へ戻す → A5 の前半
  - 畳み込みを外す → A1・A2
  - 畳み込みを名前だけに当てる → A1（入れ替えの向き）
  - v10 の分岐を元へ戻す → A6 の v10 のテスト
  - 版を上げ忘れる → A6 の v11 のテスト
- 検証: `docs/build-commands.md` のカテゴリ A（Rust）・G（formal）、E/F（ツールが常に回す）

## SPEC・関連文書

- `SPEC.md` §4.2 に「大文字にすると同じ字になる字は同じ字として扱う（`µ`（マイクロ記号）と `μ`・語末の `ς` と `σ` など）」の旨を足す。字の一覧は写さない
- §4.1 に、パスマッチングはこの畳み込みを通さない旨を足す
- prose:sweep で、`ignore_case`・`to_lower_case`・`INDEX_CACHE_VERSION`・v10/v11 の散文を洗う

## 残余（PR 本文へ）

- クエリの先頭が結合文字だと、Substring で当たって Fuzzy で外れる。照合器が書記素の先頭 1 字だけを渡すためで、以前からある別の原因である。issue の「Substring で当たる名前は Fuzzy でも当たる」は、この形では成り立たない
- パスマッチングでは `µ\` と `μ\` を区別する
- 正規化が nucleo 0.3.1 の表に依る。版を上げるとダイジェストの検知器が赤になる

## フェーズごとの作業項目

- [x] P1: A1・A2・A3・A5 の失敗するテスト
- [x] P2: `fold_char`・`reference_fold_once`・`matcher_config`・pinned の検知器と表のダイジェスト
- [x] P3: 空虚になる `premise_*` の置き換え・削除と import
- [x] P4: 版上げ・v10 の cache-miss・cache のテスト・breakdown・`snotra-core/CLAUDE.md`
- [x] P5: 履歴のテスト
- [x] P6: formal の定理・指紋。`model-cases.txt` の不変を確認
- [x] P7: SPEC §4.1・§4.2
- [x] P8: A8 の測定と `PERFORMANCE.md`

## 未確定（実装前に潰す）

- [x] 1. 畳む表と位置 — 最初の小文字化の前に、nucleo の `to_lower_case` を非 ASCII へ当てる。冪等でない字は 0 字（実装・永続化レンズの全コードポイントの測定）。表は Unicode 15.0 の C+S と食い違いが 0 件
- [x] 2. 非 ASCII が ASCII になる字 — `ẛ`→`s` の 1 字。マスクの検知器に足す
- [x] 3. v11 の扱い — v10 と v11 を cache-miss にする（実装・永続化レンズと敵対的調査が、v10 の分岐の書き戻しを独立に見つけた）
- [x] 4. スコア — 製品の名前は小文字化済みで、camelCase の加点はもともと起きない。ASCII の約 199 万件で差は 0 件。非 ASCII は A5 の不動点の検知器で守る
- [x] 5. パスマッチング — 畳まない。SPEC §4.1 に書く
- [x] 6. formal — `eq_exact` を足し、(Z2) と (A) を導く。`検知器:` は A5 の前半
- [x] （裁定）μ でも µ でも当てるか — 問い: 「ignore_case を切るだけ（μ で当たらなくなる）か、µ→μ・ς→σ などを正規化で畳むか」。回答: 「Fuzzy でもヒットするのが正しい状態だと思う」→ 正規化で畳む（2026-12-05）

## 承認

- [x] 承認済み — 2026-12-05 / 問い: "`workspace/plan.md` に注釈を入れていただくか、承認していただければ、`/implement` へ進みます。" / 回答: "承認する、実装に進んで"

## セルフレビュー

- リスク: 高（永続形式と版上げ、正規化の網羅性）
- plan-review: 利用者・実装/永続化・QA/formal の 3 レンズのレビューと、敵対的調査 1 体（ユーザーの依頼による多視点レビュー）
- エージェント数: 4
- 要対処: 次の 9 件を反映した
  - v10 の分岐（cache-miss へ）
  - 畳み込みの位置（最初の小文字化の前）
  - ASCII を飛ばす
  - 検知器の 3 件。`pinned` と参照実装、空虚になる `premise_*` 2 本、A1/A5 を変異で赤にできる形へ
  - 版上げのテストと breakdown
  - パスの残余
  - 費用の明示
- 未検証: 実装後の全コードポイントの再測定、`to_kana` の出力、3 字以上の列
- check スキル: /persistence-check の観点を実装・永続化レンズに渡した
- 散文の全件列挙: 実装の前に prose:sweep を回す（P7 と同時）

## 実装の検証

- 3a（f9746b9f の次）: /persistence-check — index.bin は v12・v7〜v11 cache-miss・凍結 v10/v11 のテスト・内訳と版の報告の分岐あり。履歴は移行で合わさる（テストあり）。永続する消費者は index の列（kana を含む）と履歴のクエリキーだけ。指摘 1（CLAUDE.md のチェックリストに意味の変更の版上げで 3・4 を当てない例外が無い）→ 直した / /symmetric-check — 名前とクエリは同じ normalize_for_match、照合器の構築は matcher_config の 1 か所、パスはどちらの側も畳まない。指摘 0 / /dry-check — fold_case の写しは無い（to_lower_case の製品の呼び手は fold_case だけ・テストの参照実装は意図して独立）。指摘 0
- ラウンド 1（8246417c）: verify:tree red（G の formal:check だけ・ツールの環境に lake が無く 0.15 秒で exit 1。PATH に elan を足すと手元で 57 定理・2396 行が通る）/ 委譲のレビュー指摘 10（挙動を変えるものとして直した 5: 訳語「畳み込み」→「ケースフォールディング」、版上げで偽になった現在形の散文、注記の所在、PERFORMANCE の数値と表の不一致。挙動を変えないので捨てた 2: write_back_engine_in の version 引数・コメントの到達可能性の列挙。PR の残したものへ送る 3: IndexCacheV10 と serde 実装を残すかの判断、v3〜v6 の Skip が旧い意味の列を使う（以前から）、A6 の fixture を既存の golden で代えた）/ 変異 a〜f と追加 1 は全件赤（d の浅い形は colfile::parse の版照合が二重に守るため緑・両方緩めると赤。e で golden が緑なのは with_current_version が恒等になるため・cache-miss のテストが赤）/ 実地の確かめ: search_allocations 緑を再実行で確認、ns・ms と全走査の費用は計測コードと実 index.bin が要るため該当なし
- ラウンド 2（5b022c56）: verify:tree green（A・E・F・G・lake を PATH に足して回した）/ 委譲が指摘 1〜5 の解消を確認。新しく見つかった 2 件（breakdown.rs の書き換えた文の歴史の誤り・write_v11_in の「現行版（v11）」）は偽の現在形なので直した。6〜10 の扱いに異論なし
- 軸の違うレビュー（/code-review high・3767919d・立った条件: (3) チェックリストの「直前の版を読む分岐を残す」の前提を意味の変更の版上げで反転させた）: 5 件。直した 2（breakdown.rs のコメントが行番号の sed で壊れていた・チェックリスト 9 が線上表現を変えない版上げの golden の作り方を書いていない）。残した 3: パスのクエリの履歴キーは畳み、パスの照合は畳まない（アクセント折りたたみも同じ形で以前からある・PR の残したものへ）、formal/experiment/lean_premises.rs の Z2 の記述（コンパイルしない実験の記録＝凍結した歴史）、v3〜v6 の Skip が旧い意味の列を使う（以前から・委譲の指摘 10 と同じ）
