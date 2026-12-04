# 調査: #1591 ビットマスクのプレフィルタが Fuzzy の一致を落とさないこと

## issue の要約

- 検索のビットマスクのプレフィルタが Fuzzy の一致を落とさない論証が無く、正しさを支える `name_char_mask` の `u64::MAX` の分岐を見張るテストも無い。今の製品に不具合は無い。
- あるべき姿: (1) その分岐を外すと赤になるテストがある (2) 論証が `formal/` の定理としてある
- issue が着手時に決めるとしたこと: 判定を小さな関数へ切り出しても遅くならないか。テストだけで足りるか。

## 関連するファイル・関数

- `snotra-core/src/search/scoring.rs`: `score_one_entry`（冒頭に判定が直に書いてある）・`match_score_single_cached`・`fuzzy_match_score`・`utf32_haystack`・`matcher_config`（`normalize = false`・`ignore_case` は既定の true）・`skips_name_match`（切り出しの先例）
- `snotra-core/src/query.rs`: `char_bitmask`・`name_char_mask`・`file_char_mask`・`normalize_for_match`
- `snotra-core/src/search/query_plan.rs`: `prepare_query_plan`（`query_mask = char_bitmask(&norm_query)`）・`matcher_inputs`（needle を `norm_query` から作る）
- マスクを作る経路は 2 つで、どちらも `name_char_mask` / `file_char_mask` を通る: `search/build.rs` の `compute_wave2`、`indexer/columns.rs` の `derive_entry_lowers`
- `formal/Snotra/Search/SkipName.lean`: 照合のモデル `hits`・`Mode`・照合器の仮定 `Premises`
- `scripts/governance/checks/G-formal-links.mjs`: 指紋・仮定のラベル・検知器の在否・`premise_` の逆向き・`_satisfiable` を照合する
- `formal/CheckAxioms.lean`: 主定理を `canaryTheorems` に足す（セーフティネットの対象）

## 測ったこと（`ab348638`・使い捨ての worktree。消してある）

1. **切り出しの費用は 0。** 判定を `#[inline]` の関数へ切り出す前後で、リリース（`codegen-units = 1`・`lto = false`）の `snotra-core` のアセンブリが 1 バイトも違わなかった。対照として、判定の中身を変えると差が出た（`diff` の出力 20 行）。
2. **`u64::MAX` の分岐を外す変異は、既存のテストでは赤にならない。** 試作した `bitmask_filter_keeps_fuzzy_matches_when_needle_drops_alnum` だけが、その assert で赤になった（もう 1 本の赤は、下の 4 の、変異と関係のない試作の誤り）。
3. **定理は証明が通る。** 試作は `workspace/prefilter.lean.txt`（`lake env lean` で誤り・警告なし）。仮定は照合器のもの（`SkipName.Premises`）に (A)(D)(N) を足したもの。
4. **仮定の検知器の試作は、現行コードで通る。** 試作は `workspace/prefilter_tests.rs.txt`。(A) は最初「ASCII の字に等しいのはその字自身だけ」と書いて赤になった: nucleo は needle の大文字 `A` を haystack の `a` に当てる。製品の needle は正規化済みで大文字を持たないので、定理の `q` を正規化の出力に限り、(A) から大文字を除いた。直した (A) の検知器はまだ走らせていない。

## 再利用できる既存のパターン

- `skips_name_match` と `SkipName.lean`（小さな関数へ切り出して指紋の対象にする・仮定ごとに `premise_` の検知器を置く・反例の定理を置く）
- `all_codepoint_inputs`（`query.rs` の tests）: 正規化の全コードポイントの入力

## 技術的な制約

- `score_one_entry` は全候補を通る。判定は関数の先頭に置いたままにする（doc の「内部順序の不変条件」）
- マスクは `index.bin` に載る。`name_char_mask` の値を変えない（永続形式の変更にしない）
- `formal/CLAUDE.md`: Rust の doc は定理の名前と仮定のラベルだけを指し、論証を散文で写さない

## 使う場所の基準（`formal/CLAUDE.md`）への当てはめ

- 入力に上限が無い: 当たる（任意のクエリと名前）
- 破れても黙って結果が変わるだけ: 当たる（候補が欠ける）
- 外部ライブラリの変換をまたぐ: 当たる（nucleo の needle の変換）

すべて満たすので、定理を作る。テストだけでは、上の 4 のような仮定の穴は見えない。

## 敵対的調査（サブエージェント 1 体・`workspace/adversarial-1591.txt`）

争点 5 つ（仮定 (D) の任意長の列・仮定 (A) の複数字の needle・モデルと製品の一致・新しいテストの捕捉・`lto = true` の性能）は、どれも壊せなかった。所見と採否:

| 所見 | 採否 |
|---|---|
| S1: 今の nucleo では (D) が無くても結論は成り立つ（ASCII の haystack と、非 ASCII を含む文字列から作った needle の組を、無条件に `None` にする。`nucleo-matcher-0.3.1/src/lib.rs` で確かめた） | (D) を残す。`None` にするのは nucleo の表現の都合で、(D) は書記素の性質だからである |
| S2: `a` + ZWJ のクエリは ASCII の名前に当たらない | 対象外（プレフィルタの健全性と関係ない。#1588 と同じ系統の既存の挙動） |
| ⚠️ 代表字の列挙は、全コードポイントの 3 字以上の列挙の代わりである | 残余として受け入れる（UAX #29 では、英数字を先頭でない位置へ畳むのは Prepend の字の直後だけ）。(D) のラベルの検知器の doc に範囲を書く |
| ⚠️ 約 27 字の外の非 ASCII の名前は見張っていない | 受け入れる（27 字の外では needle から英数字が消えないので、マスクを `char_bitmask` にしても結果は変わらない） |
| ⚠️ snotra 本体（fat LTO・opt-level "s"）の機械語は比べていない | 受け入れる（crate のアセンブリの一致と `lto = true` の計測で足りる） |
| ⚠️ v10 の `index.bin` のマスクの規則 | 対象外（マスクの規則を変えない） |
| ⚠️ `query_mask` の作り方は指紋にも検知器にも載らない | 定理のヘッダーに「モデルの外」として書く。`prepare_query_plan` を丸ごと指紋にすると、無関係な変更で赤になる（`SkipName.lean` と同じ判断） |

**計画段階の独立レビューで、上の「測ったこと」の 4 の (A) が実物では偽だと分かった**（nucleo は長さが同じとき両側を畳むので、U+212A と `k` が当たる）。(A) と (N) を、正規化した文字列の字だけについての仮定 1 つにまとめた。同じレビューで、照合の結果が字の列だけでは決まらないことも分かり、`SkipName.lean` のモデルも直す（`workspace/plan-review-1591.md`・`workspace/plan-review-1591-diff.md`）。

測定環境: 実 config の `normal_mode` は Substring で、Fuzzy の経路は合成の索引でだけ測っている。定理とテストは Fuzzy を直に見るので、影響しない。

## 未解決の疑問

- なし
