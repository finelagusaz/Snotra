# 調査 — issue #1593

## 要約

Fuzzy のときだけ、`µ`（U+00B5）・`µt` で `µTorrent` が出ない。`ος` で `νομος` も出ない。原因は照合器（nucleo-matcher 0.3.1）の `ignore_case=true` で、照合器は名前の側の字だけを `chars::to_lower_case`（単純なケースフォールディング）で畳む（`prefilter_non_ascii` と `fuzzy_match` の内部）。needle は畳まない。`normalize_for_match` はこれらの字を畳まない。

**ユーザーの裁定（2026-12-05）:** 「Fuzzy でもヒットするのが正しい状態」。μ（U+03BC）でも µ（U+00B5）でも、3 つの方式すべてで当てる。`ignore_case` を切るだけ（μ では当たらなくなる）ではなく、正規化で畳む案を採る。

## 実測（使い捨ての計測: `C:/Users/Eoh/AppData/Local/Temp/claude/s/659005398927/scratchpad/fold-measure`）

全コードポイント c について、名前「c + zz」をクエリ「c」で探す（空白と制御文字は除く）。表の 7 件も測った。

| 正規化に単純フォールディングを足す | ignore_case | Substring だけ当たる字 | Fuzzy だけ当たる字 | μ→µtorrent | ος→νομος |
|---|---|---|---|---|---|
| しない（現行） | 真 | 192 | 0 | Substring×・Fuzzy○ | Substring○・Fuzzy× |
| しない | 偽 | 0 | 0 | 両方× | 両方○ |
| する | 真 | 0 | 0 | 両方○ | 両方○ |
| する | 偽 | 0 | 0 | 両方○ | 両方○ |

- 計測の「フォールディング」は、`normalize_for_match` の出力の各字に nucleo の `to_lower_case` を後から当てた形。実装の候補とは並びが違う（下の疑問 1）
- 正規化の出力をフォールディングが変える字: **192 種**（`µ`・U+0345・`ς`・`ϐ`・`ϑ`・`ϕ`・`ϖ`・`ϰ`・`ϱ`・`ϵ`・チェロキー文字 `Ꭰ`… など）
- その形で 2 回当てると変わる字: **1 種**（`ẛ` U+1E9B → `ṡ` → 正規化で `s`）

## 関連するファイル・シンボル

- `snotra-core/src/search/scoring.rs`: `matcher_config`（`normalize=false` だけを切っている）・`fuzzy_match_score`・`utf32_haystack`
- `snotra-core/src/query.rs`: `normalize_for_match`・`fold_once`・`fold_char`（小文字化 → `fold_latin` → 小文字化）・`fold_latin`・`NUCLEO_FOLD_END`・`nucleo_normalize`。検知器 `normalize_for_match_agrees_with_the_owned_reference_on_every_codepoint`・`normalize_for_match_is_idempotent_on_every_codepoint`・`normalize_for_match_is_idempotent_on_composing_pairs`・`fold_char_agrees_with_0_3_1_where_both_fold`・`fold_char_below_1d00_is_pinned`
- `snotra-core/src/folder.rs`: フォルダ展開の絞り込み（`normalize_for_match` と `fuzzy_match_score` を使う。同じ症状のはず・未確認）
- `snotra-core/src/history.rs`: `migrate_normalize_keys`（読み込みのたびにクエリキーを `normalize_history_query_key` で正規化し直し、衝突は加算）
- `snotra-core/src/indexer/cache.rs`: `INDEX_CACHE_VERSION = 11`（v11 は列ファイル）。`lower_names`・`lower_file_names`・マスクは正規化の結果を保存している。前例: #1395（`48d0f981`）は正規化の意味だけを変え、版を 9→10 に上げて旧版を cache-miss にした
- `snotra-core/src/indexer/columns.rs`: `normalize_for_match(&entry.name)` で lower_name を作る
- `snotra-core/src/search/tests/path.rs:1047` 付近・`snotra-core/src/search/tests/ranking.rs:248` 付近: nucleo の `ignore_case` の畳み方を前提にした検知器
- `formal/Snotra/Search/SkipName.lean`: `eqIC`（ignore_case の比較規則）・仮定 (Z2) と検知器 `premise_skip_name_case_fold_creates_no_separator`・`-- 対応: … matcher_config` の指紋
- `formal/experiment/lean_premises.rs`: T2（Z2）
- `SPEC.md` §4.2（クエリ正規化）。§4.1 のパスマッチングは小文字化だけを共有する

## 再利用できるパターン

- 照合器の側の変換を切り、正規化の入口に寄せる: #1395 の `normalize=false`
- 正規化の意味が変わったときの版上げ: #1395・#1285・#1309（旧版は cache-miss）
- 全コードポイントの検知器: `query.rs` の `all_codepoint_inputs`

## 技術的な制約

- 正規化は冪等でなければならない（履歴キーの再正規化・`normalize_for_match_is_idempotent_on_every_codepoint`）
- 照合器の表（`nucleo_normalize`）は U+1D00 以降で壊れている（#1395）。`to_lower_case`（ケースフォールディング表）は別の表で、壊れているかは未確認
- `char::to_lowercase` とケースフォールディングは向きが違う字がある（チェロキー文字: 小文字化は大文字→小文字、フォールディングは小文字→大文字）

## 未解決の疑問

1. 畳む位置と表: `fold_char` の中のどこで、どの表（nucleo の `to_lower_case`・自前の表・Rust 標準に無いので crate）で畳むか。冪等性（`ẛ`）とチェロキー文字の向きをどう閉じるか
2. 畳み込みが非 ASCII を ASCII に変える字があるか（あればビットマスク・プレフィルタの意味も変わる）
3. v11 の索引を cache-miss にするか、名前から派生列を作り直して書き戻せるか
4. `ignore_case=false` で Fuzzy のスコア（camelCase の加点など）が変わらないか。名前は小文字化済みだが、小文字化で残る大文字（`fold_latin` の出力を最後に小文字化しているので無いはず）があるか
5. パスマッチング（§4.1）にも畳み込みを足すか（足さなければ `µ\` と `μ\` は Substring のパスで食い違う）

## 敵対的調査（3b）と多視点レビューの採否

- 採: v10 の分岐が旧い派生列を書き戻す（敵対的調査・実装レンズが独立に）→ v10 も cache-miss
- 採: 「ẛ だけ」は 2 字の列では偽 → 位置を最初の小文字化の前へ（冪等でない字 0・実装レンズ）
- 採: camelCase の加点は「同じ」ではなく「もともと無い」→ A5 を不動点の検知器で守る
- 採: pinned と参照実装の 2 検知器が設計上落ちる → P2 で同時に直す
- 採（残余）: 先頭が結合文字のクエリは Fuzzy で外れる（graphemes。別原因）
- 採（記録）: 実機の config は normal=substring・folder=fuzzy、index.bin は v10。全走査 80〜94 秒
- 壊せなかった: 192 種の原因、実測の表、フォルダ展開、履歴の自動統合、非 ASCII→ASCII は ẛ のみ
- 詳細: workspace/adversarial-1593.txt・plan-review-user.md・plan-review-impl.md・plan-review-qa.md
