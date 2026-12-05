# 計画レビュー（実装者・永続化のレンズ）— issue #1593

対象: `workspace/plan.md`・`workspace/research.md`。リポジトリのファイルは書き換えていない。

## 測定の足場（使い捨て・すべてスクラッチパッド）

- `fold-measure2`: fold_char の位置の候補を全コードポイントで比べた（`.../scratchpad/fold-measure2/src/main.rs`）。表は Unicode 15/16/17 の CaseFolding.txt（C+S）と照合した（`.../scratchpad/CaseFolding-*.txt`）
- `core-copy`: `snotra-core` の複製。`fold_char` に畳み込みを入れ、`matcher_config` で `ignore_case=false` にした版。`cargo test -p snotra-core --lib --release` を回した
- `fold-measure3`: 上の複製に対する、issue 表と全コードポイントの Substring/Fuzzy 照合（元の `fold-measure` の main をそのまま使用）と、`normalize_for_match` のマイクロベンチ。`fold-measure4`: 同じベンチを本体（無変更）に対して回した

## 要対処

### R1. v10 の読み込み分岐が、旧い意味の派生列を v12 として書き戻す（計画に無い）

- `snotra-core/src/indexer/cache.rs` の `load_cache_in_with` の v10 分岐（`try_deserialize_with_header::<IndexCacheV10>`、約 1218 行）は、v10 の `lower_names`/`lower_file_names`/マスクを `CachedMasks` へそのまま入れ、`LegacyUpgrade::Write` では `SearchEngine::new_with_cached_masks` → `write_back_engine_in` で現行版へ書き戻す。
- 版を 12 に上げて v11 だけを cache-miss にすると、v10 のユーザーは「旧正規化の派生列」を v12 として焼き込まれ、`µ` 系の名前だけが黙って当たらなくなる（クエリは新正規化、名前は旧正規化）。クラッシュも検索失敗も起きない型である。
- 計画の「変更するファイル」「未確定 3」は v11 しか見ていない。**v10 も v7〜v9 と同じ cache-miss に倒す**必要がある（1277 行付近のコメントの「v7〜v9 は読まない」を v7〜v11 へ）。
- 連動して直すもの:
  - `cache/tests/v11.rs` の `frozen_v10_upgrades_to_v11_through_load_cache_in` と `frozen_v10_is_not_rewritten_with_skip`（v10 を読めることを前提にしている）。`cache/tests.rs` の `load_cache_in_reports_the_version_it_actually_read` の v10 分岐。いずれも「cache-miss かつ書き換えない」へ（前例: #1395 の `frozen_v9_is_a_cache_miss_and_is_not_rewritten`、`git show 48d0f981`）
  - `INDEX_V10` の doc（「製品が読んで v11 へ昇格させる旧版」）と、`cache.rs` 冒頭の版の履歴
  - `snotra-core/CLAUDE.md`「IndexCache バージョン変更チェックリスト」と、その直下の「postcard の旧版（v2〜v10）を読む型は残す」。v10 を製品が読まなくなるので、残す理由が「内訳の計測コード」だけになる
- v6 以前（`entries` を持つ版）は、`Write` では `upgrade_legacy_cache_in` → `save_cache_sorted_in` → `derive_columns` が走査結果から派生列を導き直す（`cache.rs` 1005〜1070 行）ので、新正規化で作り直される。`Skip` は旧マスクのまま返すが書き戻さない（corpus テストの入口と走査しない再構築だけ）。この分岐は変えなくてよい。

### R2. `fold_char` の畳み込み位置は「最初の小文字化の直前」または「直後」にする。末尾は不可

全コードポイントで測った（`fold-measure2`）。出力に cf（`nucleo_matcher::chars::to_lower_case`）を当てる位置の候補:

| 案 | 現行から変わる字 | 冪等でない字 | 非 ASCII→ASCII の新規 | 備考 |
|---|---|---|---|---|
| A 末尾の小文字化の後に cf | 193 | `ẛ`（`ṡ`→`s`） | 0 | チェロキー文字 172 字が大文字側へ往復して変わる |
| C A の後にもう一度小文字化 | 21 | `ẛ` | 0 | チェロキーは閉じるが `ẛ` が割れる |
| D fold_latin の後に cf、最後に小文字化 | 21 | `ẛ` | 0 | 同上 |
| **B 最初の小文字化の後・fold_latin の前** | **21** | **0** | `ẛ`→`s` の 1 字 | |
| **E 最初の小文字化の前（`cur(cf(c))`）** | **21** | **0** | `ẛ`→`s` の 1 字 | B と全コードポイントで出力が同一（差 0 件） |
| F E の後に cf と小文字化 | 21 | 0 | 1 字 | 冗長 |

- 推奨は **E**: `cf(c)` を先に当ててから、現行の「小文字化 → fold_latin → 小文字化」を通す。`fold_latin` の doc（「小文字化した字に当てる」）が保たれる（B は fold_latin の入力にチェロキーの大文字が来て doc が偽になる。出力は同じ）。
- 現行から変わる 21 字: `µ`→`μ`、U+0345→`ι`、`ς`→`σ`、`ϐ`→`β`、`ϑ`→`θ`、`ϕ`→`φ`、`ϖ`→`π`、`ϰ`→`κ`、`ϱ`→`ρ`、`ϵ`→`ε`、U+1C80〜U+1C88 の 9 字（`в д о с т т ъ ѣ ꙋ`）、`ẛ`→`s`、U+1FBE→`ι`。issue の 4 件と `ος`↔`νομος` は `ς`→`σ` と `µ`→`μ` で閉じる。
- チェロキー文字は**小文字側に正規形を置く**（cf は小文字→大文字の向きだが、E/B は最後の小文字化で閉じる）。実装前の想定どおり、冪等性は壊れない。末尾に cf を置く案（A）は出力が大文字側に倒れ、nucleo の `char_class` では `Letter`（Upper でも Lower でもない）になるので、camelCase の加点の意味が変わる。避ける。
- `ẛ`: E/B では `ẛ`→`ṡ`→`s` で、非 ASCII が ASCII に畳まれる字が **1 字増える**（`ẛ` のみ。逆向きの、ASCII だったものが非 ASCII になる字は 0）。`ẛ` の名前は `name_char_mask` が `u64::MAX` から実マスクへ変わるが、`ṡ`→`s` の既存の経路と同じ意味で、プレフィルタの正しさは壊れない（クエリ側も同じ関数で `s` になる）。**ただし「非 ASCII を ASCII へ畳む字」の一覧の正本が変わるので、`ranking.rs` の `premise_prefilter_fold_keeps_normalized_ascii` 等の説明文を確認すること。**
- 計画の「未確定 2」への答え: 非 ASCII→ASCII の新規は `ẛ` の 1 字だけ。`ſ`（U+017F）は現行の nucleo_normalize 経由で既に `s`（A の測定で 0 件だったことから確認）。

### R3. 畳み込みは ASCII を飛ばす（ホットパス）

- `normalize_for_match` の ASCII 借用路（`folds_to_itself` の `c.is_ascii()` 分岐、`query.rs` 252 行）は畳み込みを通らないので影響しない（測定: ASCII 小文字 24.6 → 23.6 ns/call）。
- しかし**所有路は ASCII 1 字ごとに `fold_char` を通る**。`to_lower_case` を無条件に `.map` で挟むと、ASCII の表（A–Z が表の先頭にある）を二分探索する分だけ遅くなる。実測（200,000 件×5 回の最小・ns/call。本体 / 複製・無条件 / 複製・ASCII を飛ばす）:
  - ASCII 大文字入り（所有路）: 305 / **761** / 342
  - 日本語（非 ASCII の借用路）: 690 / 780 / 839
  - 欧文アクセント+日本語: 319 / 633 / 411
- 計画の A5 のために、`if c.is_ascii() { c } else { to_lower_case(c) }` の形にする（無条件だと 2.5 倍）。日本語の借用路は +10〜20%（測定の揺れ 10% 程度）で、非 ASCII 1 字ごとの二分探索の費用は残る。呼び出し元は、索引の構築（走査・cache-miss のとき）、`folder.rs` の `matches_filter` でディレクトリの全エントリ、クエリ 1 本、だけである。検索の 1 フレームの照合（`lower_names` は保存済み）には乗らない。`PERFORMANCE.md` の受け入れ基準の計測は計画どおり P8 で足りるが、フォルダ展開の絞り込み（打鍵ごとにディレクトリの全名前を正規化する）の費用は見ておくこと。
- `ignore_case=false` 側（照合器）は、照合の分岐が減る方向で、遅くなる根拠は無い。**未測定**（`tests/match_cost.rs` を回していない）。

### R4. 既存の検知器のうち、更新が必須のもの（計画の P3 は「query.rs」としか書いていない）

複製で `cargo test -p snotra-core --lib --release` を回した結果（784 件通過・5 件失敗）:

1. `query::tests::fold_char_below_1d00_is_pinned` — 失敗。理由は 2 つ。(a) 「字を変える出力がすべて ASCII であること」の assert が、畳み込みの非 ASCII の写像（`µ`→`μ` など 19 件）で落ちる。この不変条件は意味が変わるので、cf 由来の写像は別枠にする（固定値の表にするか、期待を cf の表との一致に替える）。(b) `PINNED` のダイジェスト `0xdc5f_e5cd_198b_1006` が変わる。docコメントの手順どおり、版上げの後に更新する。
2. `query::tests::normalize_for_match_agrees_with_the_owned_reference_on_every_codepoint` — 失敗（100 件、`µ` 系）。参照実装 `reference_fold_once`（`query.rs` 644 行付近）は `fold_char` と同じ関数列を**別に書き下している**。ここへ同じ畳み込みを足す（参照実装は意図して独立した写しである）。足さないと借用と所有の一致の検知器が畳み込みを検査しない。
3. 通過したもの: `normalize_for_match_is_idempotent_on_every_codepoint`、`normalize_for_match_is_idempotent_on_composing_pairs`（E ではなく B の形で測ったが、E は B と全コードポイントで出力が同じ）、`fold_char_agrees_with_0_3_1_where_both_fold`。2 字の列の母集団は `folds_to_itself` から導出する（`composing_pair_inputs`）ので、新しく変わる 21 字は自動で 1 字目に入る。
4. 複製で別に失敗した 3 件は測定の足場の都合で、計画と無関係: `search::build::tests::mismatched_*`（`--release` なので `debug_assert!` が無い）、`formal_model_cases_match_current_functions`（複製に `formal/` が無い）。

### R5. `ignore_case=false` に替えても、`ignore_case` 前提の検知器は赤くならない

- `search/tests/path.rs` の `premise_skip_name_case_fold_creates_no_separator`（1047 行）と `search/tests/ranking.rs` の `premise_prefilter_fold_keeps_normalized_ascii`（248 行）は、nucleo の表（`to_lower_case`）だけを見る。複製では 2 件とも通過した。`ignore_case` を切ると前提そのもの（照合器が畳む）が消えるので、**通過しても、何も守っていない**。
- ゆえに `matcher_config` の `ignore_case` を `true` に戻す変異は、計画で書き足す A1/A2 のテスト以外では 1 件も赤くならない。変異注入は A1 のテストが赤くなることを、実際に戻して確かめること（計画の「テスト方針」どおり）。
- 検知器の行き先（`formal` の (Z2)・(A)）は formal レビューの担当。実装側の注意は、**premise の 2 テストを残すなら、doc を「照合器が畳まない」前提へ書き直す**こと（残すだけだと散文が偽になる）。`ranking.rs` 10 行の `use ...to_lower_case` を消すなら、`-D warnings` の未使用 import に注意。

### R6. v11 の扱い（計画の未確定 3）— 推奨は cache-miss（v10 も同時に）

根拠:
- 前例 3 件（#1309・#1285・#1395 の版上げ）は、すべて派生列の意味だけを変えた版上げで、旧版は cache-miss だった。今回も「バイト形式は不変・意味だけ変わる」で、`snotra-core/CLAUDE.md`「データ永続化の注意」の「データの意味を変えるときは版をバンプ」に当たる。
- 版を上げないと退行する: `µTorrent` を持つ索引が v11 のままだと、名前側の派生列は旧い `µtorrent`（U+00B5）で、クエリは `μ`（U+03BC）へ畳まれる。**今当たっている `µ` のクエリが当たらなくなる**（Substring を含む）。名前の側が旧い意味で残ること自体が、版を上げる理由である。
- 影響の範囲は小さい。派生列が変わるのは、名前か file name に上の 21 字を含むエントリだけである。ただし「どのエントリか」を v11 のファイルから選んで直す方法は採らない（`lower_name == name` の共有の判定とマスクが連動して変わり、`derive_entry_collapsed` の単一の経路から外れる）。
- 代案（名前から派生列を作り直して書き戻す）は費用が小さい（索引の全名前の正規化は秒に届かない見込み・**未測定**）ように見えるが、採らない理由がある: (1) `snotra-core/CLAUDE.md`「indexer.rs の索引更新の契機」が「ツリーから作り直して昇格させない（ロード直後に全エントリの複製が戻る・#1326）」と書いている。v11 は `entries` 列を持つが `target_path` を持たず、作り直しは `IndexTree::materialize()` で全件の `AppEntry` を作ることになる。(2) 新しい書き手の経路（`LegacyUpgrade::Write`）が増え、`cache/tests.rs` の凍結バイト列のテストと内訳（`breakdown.rs`）まで足す。(3) 1 回きりの費用のために、永続化の分岐を 1 本足す。
- cache-miss の費用: 全走査が 1 回（`PERFORMANCE.md` の記録で 22〜30 秒・冷えた状態で 85 秒。`startup:ready` の `post_main_ms` は冷えた全走査を含めて 102,146 ms）。**これは裁定の外の費用なので、ユーザーに書いておくこと。** 過去 3 回の版上げは同じ費用を払った。
- 副次の影響:
  - 開発機の実 `index.bin`（v11）を読む corpus テスト（`search/tests/common.rs`・`tests/path_query_cost.rs`）は、アプリを 1 回動かして v12 を作るまで `Older` で読めない（`CachedEntriesMiss::Older`・#1400 に既出の仕様）。マージ後に周知する。
  - `cache_byte_breakdown_in`（`breakdown.rs` 265 行）は現行版（`INDEX_CACHE_VERSION`）だけを列ファイルとして読み、それ以前は postcard の `INDEX_WIRE_SINCE..=INDEX_V10` だけを読む。v12 の後は **v11 を計測コードが読めなくなる**（`None`）。製品の挙動には関係しないが、チェックリスト 8(a) が求める「直前の版を受け取る側」に当たる。直すなら `colfile` の版の下限の定数を足す。直さないなら `breakdown_still_reads_the_frozen_v11` を足さない理由を残す。**未決だが小さい**。

### R7. 版上げの機械的な手順（`snotra-core/CLAUDE.md` のチェックリスト 2・8・9 に当てる）

- `INDEX_CACHE_VERSION` 11→12（`cache.rs` 58 行）。`colfile::write` は `INDEX_CACHE_VERSION` をヘッダへ書く（`colfile.rs` 33 行で import）ので、golden のバイト（`cache/tests/v11.rs` の `GOLDEN_V11`・`GOLDEN_V11_KANA`）の版のバイトだけが変わる。ファイル名・関数名・定数名の `v11` は「現行版」の意味で使われている（`v11_on_disk_format_is_stable`・`read_v11_in`・`write_v11_in`・`breakdown_reads_v11_with_zero_residual`）。名前を替える範囲を決めること。散文に版の番号を書いている箇所（`snotra-core/CLAUDE.md`・`docs/build-commands.md`・`docs/glossary.md`・`PERFORMANCE.md`・`indexer.rs`・`index_tree.rs`・`search.rs`・`search/build.rs`・`search/path_store.rs`・`font_file/tests.rs` の `v11` の出現）は、「現行版」の意味か「v11 という版」の意味かを 1 件ずつ分ける（`git grep -n "v11\|V11"` の母集団）。
- 8(c): 「直前の版（v11）の凍結バイト列を `load_cache_in` 経由で読むテスト」は、cache-miss を選ぶ場合「読めない・書き換えない」へ変わる（`GOLDEN_V11` を使って `load_cache_in(.., Write).is_none()` と、バイト列が変わらないこと）。
- 新しい golden を作る fixture（`golden_fixture`）の名前は ASCII だけなので、派生列は新旧どちらの正規化でも同じ（#1395 の `GOLDEN_V9` の doc と同じ事情）。版を読まないことを守るのは版の判定であって列の中身ではない。**fixture に `µ` を含む名前を 1 件足すと、旧い意味の列を持つ凍結バイト列を作れる**（不動点にならない）が、golden を作り直す費用に見合うかは判断が要る。
- 不動点（`persistence-check` Step 3 の 2 つ目）: 計画の A6「旧版は 1 回だけ作り直され、作り直した後は新しい正規化で当たる」のテストは、期待値を `µ` を含む名前の原文（走査入力）から取る。旧い意味の v11 を新コードが読んで作り直した結果と比べる形にしない。

### R8. 変更するファイル一覧の漏れ

`normalize_for_match`／`normalize_history_query_key` の呼び出し元を `git grep` で、さらにその呼び出し元まで追った（LSP は使っていない）。

- 製品: `folder.rs`（34・98・161・191 行）、`history.rs`（154・278・412 行）、`indexer/columns.rs`（188 行 `derive_entry_lowers`、189 行 `lower_file_name`）、`search/build.rs`（125 行 `compute_wave1`、131 行、203 行 `to_kana(&normalize_for_match(..))`）、`search/query_plan.rs`（81・131 行）、`query.rs` の `lower_file_name`（176 行）。
- 計画の一覧にあって要らない: `folder.rs`・`history.rs` の**コード**は変えなくてよい（`matches_filter` は正規化した両辺を `fuzzy_match_score` へ渡す。`ignore_case` を切れば直る。履歴は読み込みのたびに `migrate_normalize_keys` が全クエリキーを `normalize_history_query_key` で正規化し直し、衝突は加算する）。テストだけでよい。履歴は版を持たない移行（読み込み時に毎回）なので、`history.bin` の版上げは要らない。
- 計画の一覧に無い・書いておくべきもの:
  - `snotra-core/CLAUDE.md`（v10 を製品が読まなくなること、v11 の cache-miss。R1・R6）
  - `snotra-core/src/indexer/cache/breakdown.rs`（R6 の副次）
  - `search/tests/common.rs`・`tests/path_query_cost.rs`・`tests/memory_footprint.rs`（版を定数で読むので書き換えは不要。ただし `memory_footprint.rs` 305・573 行は実 index の版を比べる。開発機の index が v11 のままだと落ちる箇所の有無を確かめる。未確認）
  - `formal/model-cases.txt`（計画の P6 に既出）
- 履歴の内側のパスキー（`normalize_entry_key`）には畳み込みを**足さない**（計画の未確定 5）。理由は永続化側にある: `normalize_entry_key` の出力は `history.bin` の `global`・`query` の内側・`folder_expansion` のキーそのもので、規則を変えると保存済みのキーとの一致が割れる（`migrate_normalize_keys` が毎回直すが、`index.bin` の `path_store`／`normalize_file_name_key_into` の写し・`tests/path_query_cost.rs` の写しも同時に直す必要が出る。`snotra-core/CLAUDE.md`「`normalize_entry_key` の冪等性契約」）。パスマッチでは `µ\` と `μ\` が食い違う残余は、SPEC に残余として書くのが、変更の大きさに見合う。別 issue にするなら、そちらで `/persistence-check` を当てる。

### R9. フェーズの順序（`-D warnings` の中間状態）

- P2（`fold_char`＋`matcher_config`）の直後は、`fold_char_below_1d00_is_pinned`・`..._agrees_with_the_owned_reference...` が赤になる（R4）。この 2 件は P2 と同じコミットで直す（`/implement` は Phase ごとに green でコミットする運用なので、P3 に分けると P2 のコミットが赤い）。「P2 と P3 を 1 コミットにする」か、P3 の query.rs の 2 件だけ P2 へ寄せる。
- P4（版上げ）は P2 の後でよい（開発中に落ちるのは版が古い fixture だけで、警告は出ない）。ただし**版上げを P2 より前に出せない**（意味が変わる前の版を新しいと言い張る）ので、順序は計画どおり。PR としては 1 本にまとまるので、マージ前に分離しない。
- 警告の観点: `premise_*` の 2 テストを書き換えて `to_lower_case` の import が余ると未使用 import（`-D warnings` で赤）。`reference_fold_once` を直すとき `nucleo_normalize` の import は `fold_char_agrees_with_0_3_1_where_both_fold` が使い続ける。

## 軽微

- nucleo の `to_lower_case` の表は、Unicode 15.0 の CaseFolding.txt（C+S）と**全コードポイントで 0 件の食い違い**（`fold-measure2`）。16.0/17.0 とは 30/58 件食い違うが、新しい字の大半は std の `char::to_lowercase`（Rust 1.100）が既に写す。cf だけが持ちたい写像で 16.0 が足したのは 3 件（U+1FD3→U+0390、U+1FE3→U+03B0、U+FB05→U+FB06）。前の 2 件は NFC が既に同一視する（`normalize_for_match` で `ΐ`＝U+1FD3 と U+0390 が一致）。残る U+FB05（`ﬅ`）と U+FB06（`ﬆ`）だけが一致しない（実測）。実害はほぼ無い。「畳み込みは Unicode 15.0 の表」とコメントへ書き、nucleo の更新で表が動いたときの検知器は不要（`fold_char_below_1d00_is_pinned` の拡張で足りる）。
- 正規化の冪等性: `U+0345`（結合文字・Mn）が `ι` へ畳まれ、NFC の合成に参加しなくなる。単独の U+0345 は `ι` になる。`α` + U+0345 は NFC が先に `ᾳ` へ合成するので変わらない。2 字の列の検知器は通過したが、3 字以上は一度きりの測定（#1285 の注記）の範囲外。`MAX_COMPOSE_ROUNDS = 8` に当たる列が増えないかは、`debug_assert!`（`--release` では無効）を有効にした `cargo test`（debug）で確かめる。**複製では `--release` で測ったので、この debug_assert は未検証**。
- `SPEC.md` §4.2 の 1 行は「大文字小文字の区別だけが違う字」と書く計画だが、畳む字の正本は `fold_char` が引く表（nucleo-matcher 0.3.1 の `to_lower_case`）である。字の一覧を SPEC へ写さず、「照合用の正規化が畳む」と参照だけにする（書き写しは版上げのたびに古くなる）。`ẛ`→`s` のように非 ASCII が ASCII になる字は、SPEC §4.2 の既存のラテン文字の折りたたみの記述との関係を 1 行で述べる。
- `matcher_config` の doc（`scoring.rs` 70〜72 行）は「照合器は名前の側にだけ壊れた表を当て直して」を書き換える。`ignore_case=false` の理由は「照合器は比べるだけ。畳み込みの入口は 1 つ」。
- `query.rs` の `//!`（1〜8 行）・`fold_char` の doc（183〜187 行）・`folds_to_itself` の ASCII の近道の注釈（「変わるのは大文字だけ」）は、cf を足したあとも ASCII で真（ASCII は cf で変わらない）なので、書き換えは要らないが「畳み込みを ASCII では飛ばす」と 1 行足す（R3）。

## 未検証

- ⚠️ `to_kana`（wana_kana）の出力に小文字化で動く字が残るか。`kana_lower_names` は `to_kana(normalize_for_match(name))`、クエリ側も同じ。照合器が `ignore_case=false` になるので、kana の列に大文字が残ると食い違う。**全コードポイントの測定は 3.3M 入力で wana_kana が遅く、完走しなかった**。推論としては、`normalize_for_match` の出力は最後の小文字化で閉じており（冪等性の全コードポイントの検知器が通る）、wana_kana は romaji→かなの変換で大文字を作らないはずだが、実測していない。実装時に `to_kana` を全コードポイントの 1 字（制限した母集団）で測ること。
- ⚠️ `tests/match_cost.rs`・`tests/search_frame_cost.rs`（`ignore_case=false` のスコアと速さ）。複製では回していない。A5（順位の同一性）は、「正規化の出力が ASCII のとき ASCII の大文字を含まない」から導かれる（最後の小文字化で閉じている）が、既存の順位のテストの通過（784 件通過・順位系の失敗 0 件）は測った。速さは未測定。
- ⚠️ `memory_footprint.rs`（305・573 行）が開発機の v11 の `index.bin` を前提にしないか。
- ⚠️ `formal/` の変更の可否・(Z2)・(A) の行き先は、formal レビューの担当。実装側の依存は R5 のとおり。
- v11 を「名前から作り直す」代案（R6）の費用は未測定。採る場合は、全名前の正規化を実測してから決める。

## 計画への主な修正案（要約）

1. v10 も cache-miss にする（R1）。計画の P4 と未確定 3 へ書く。
2. `fold_char` は `cf(c)` を最初の小文字化の前へ置く（E）。ASCII では cf を飛ばす（R2・R3）。
3. P2 と同じコミットで、`fold_char_below_1d00_is_pinned` と `reference_fold_once` を直す（R4・R9）。
4. 版上げは cache-miss を推奨し、全走査 1 回の費用（22〜30 秒）をユーザーへ明示（R6）。
5. パスキー（`normalize_entry_key`）には畳み込みを足さない理由を、永続キーの観点で残余の説明に書く（R8）。
