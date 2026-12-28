# 調査: issue #1698 の 1（全コードポイントの正規化テスト）

## 要約

`snotra-core/src/query.rs` の 2 本のテストが、全コードポイントを 1 スレッドで調べていて、`cargo test -p snotra-core --lib` の時間を決めている。調べる入力と判定を変えずに並列にする。issue の 2（実 git を使うテスト）は、1 の後で要否を決める。

## 事実

1. 対象は `normalize_for_match_agrees_with_the_owned_reference_on_every_codepoint` と `normalize_for_match_is_idempotent_on_every_codepoint`。入力はどちらも `all_codepoint_inputs` が作る。ほかにこの関数を使うものは無い
2. 入力の数は、スカラー値 1,112,064 個 × 5 文脈 = 5,560,320 件である
3. main `6d376bd0`・手元（論理 16 コア・debug）の実測: 単独で 26.36 秒と 45.03 秒、`--lib` 全体で 56.66 秒（1 回ずつ）
4. CI の `rust-check`（windows-latest）の `cargo test (snotra-core)` は、2 回の実行で 173 秒と 93 秒だった。揺れが大きいので、前後の比較には複数回を使う
5. `rayon` は `snotra-core` の製品の依存で、同じファイルの `normalize_for_match_is_idempotent_on_composing_pairs` がすでに `par_bridge` で使っている
6. 範囲の `into_par_iter` に `filter`・`filter_map`・`flat_map_iter` をつないで `collect::<Vec<_>>()` した結果は、元の順序を保つ（rayon 1.12.0 の実装の読解と、件数と順序を含むハッシュの一致による）
7. 判定に使う `normalize_for_match`・`reference_normalize`・`normalize_history_query_key` は、スレッドをまたぐ可変の状態を持たない
8. 2 本の名前は `query.rs` の doc が名指している。名前は変えない

## 再利用できるパターン

- `normalize_for_match_is_idempotent_on_composing_pairs` の、`filter_map` で失敗だけを文字列にして集める形

## 技術的な制約

- 失敗の報告は先頭 8 件だけを出す（`report`）ので、順序が実行ごとに変わると報告も変わる

## 敵対的調査の採否（`workspace/adversarial-1698.txt`）

- 採用: 事実 6 の一般形は偽（`walk_tree` は順序を保証しない）。使う形に限定した
- 採用: 手元の単独の秒数から CI の短縮幅は見積もれない。CI では対象の 2 本だけが残る末尾が約 31% で、残りは他のテストと競合する。CI の幅は PR の実測で書く
- 採用: `debug_assert!` が発火する変異では、報告の一覧ではなく panic になる。前後の比較には panic しない変異を使った。panic の文がテストの出力から消えることは、レビューの実測で確かになった
- 残す（⚠️・未確認）: 全体プールを使う長いテストが 1 本から 3 本に増え、ほかのテストの時間を乱しうる。失敗ではなく時間の話なので、全体の実測（手元と CI）で見る
- 壊せなかった: 判定に使う関数に共有の可変状態が無いこと、対象の 2 本の名前と挙動に依存する文書・検査が `query.rs` の doc だけであること

## 未解決の疑問

- CI での短縮幅（PR の CI で測る）
