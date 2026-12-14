# 計画: #1669 パスクエリでも、伸ばしたクエリで前回の一致候補を使い回す

## 目的と受け入れ条件

パスクエリを 1 文字ずつ伸ばす打鍵で、前回の一致候補だけを走査する。集める件数は索引の件数の 1/2 までにする（フィーネの裁定）。

- 結果は全件の走査と一致する（伸ばす・縮める・モードを変える列の打鍵ごとに、新品の engine と順序込みで一致する。`path_query_reuse_matches_a_fresh_engine_on_every_keystroke`）
- 非パス → パスの遷移では使い回さない（`path_query_results_are_identical_to_a_fresh_engine` が緑のまま）
- 一致が上限を超えたクエリでは `prev_candidates` が空になり、確保の容量も残さない
- 非パスのクエリの挙動は変えない（上限を置かない・葉の間の数え合わせを通らない）。費用は一致ごとに `usize::MAX` との比較が 1 回乗るだけで、HAL9000 の A/B の `c`・`c:` の列で差が出ないことを試作で測った
- 両機の計測（試作で済み）を `PERFORMANCE.md` に記録する。伸ばした後の打鍵の p50 が 0 件の全件走査を下回る列と、下回らない列（HAL9000 の `c:\users\`）を書き分ける

## 変更するファイル

- `SPEC.md`「4.2.1 インクリメンタル検索の不変条件」: 条件 5 を「`path_query` が単調（今回 None なら可、今回 Some なら前回も Some で、今回の `path_query` が前回の接頭辞の拡張）」に替え、背景を書き直す。条件 7 の背景に、集める件数の上限で候補を持たないことがある旨を足す
- `snotra-core/src/search.rs`
  - `IncrementalCache`: `prev_path_query` を足す（試作どおり）。`can_reuse` の doc と本体（path_monotonic）、`update`。型の doc の「全 4 フィールド」と、`update` の doc の「残り 3 フィールド」の列挙を 5 / 4 へ直す
  - `IncrementalCache::candidate_cap`: 試作の env の切り替えを外し、上限を `entries / PATH_CANDIDATE_CAP_DIV`（定数 2）にする。非パスは `usize::MAX`
  - `search_with_options`: 試作の `SNOTRA_PROTO_PATH_CAP_SHARED` を外し、葉の間の数え合わせ（`collected`・`COLLECT_TALLY_STEP`）を上限が有限のときだけ通す。コメントを整える
  - 定数 `PATH_CANDIDATE_CAP_DIV`・`COLLECT_TALLY_STEP` の doc
- `snotra-core/src/search/footprint.rs`: `IncrementalCache::footprint_row`（試作どおり）
- `snotra-core/src/search/scoring.rs`: `score_one_entry` の doc の `caches_candidates` を `candidate_cap` へ
- `snotra-core/src/search/query_plan.rs`: `//!` の「全エントリの走査が毎打鍵で走る唯一の経路」を、伸ばした後は前回の候補に絞られる旨へ直す
- テスト
  - `snotra-core/src/search/tests/incremental.rs`: `path_query_reuse_matches_a_fresh_engine_on_every_keystroke`（試作）を残す。`path_query_leaves_the_incremental_candidates_empty` を「一致が上限を超えたら集めない」へ書き直し、上限以下なら集めることを 1 本足す（`path_query_collects_candidates_up_to_the_cap`）。`path_query_leaves_no_candidates_capacity_when_split` の doc を上限の超過へ直す。`path_query_results_are_identical_to_a_fresh_engine` の doc の「has_path_sep だけが分岐点」を path_monotonic へ直す
  - `snotra-core/src/search/tests/path.rs`: `path_query_whose_needle_has_no_separator_does_not_reuse_candidates` の doc（`caches_candidates` の名指し）を直す。命題（非パス → パスで使い回さない）は残す。冒頭付近のコメント「!has_path_sep ガードで無効化」と、`path_match_incremental_disabled_avoids_accent_false_negative` の doc を、非パス → パスで使い回さない機序へ直す（名前は `path_match_accent_change_does_not_reuse_candidates` へ改名し、命題は変えない。実装時の訂正: `cafe\\` → `café\\` は 2 打鍵ともパスクエリなので、機序は非パス → パスではなく `path_query` の接頭辞の不一致である。計画の名前はこの取り違えを含んでいた）
  - `snotra-core/tests/search_allocations.rs`: `path_query_full_scan_does_not_allocate_per_entry` と `path_query_composing_nfd_paths_does_not_allocate_per_entry` のクエリを、件数によらず 10 件だけ当たるパスクエリへ替える（全件が当たるクエリでは、上限 1/2 までの収集が件数に比例して乗るため、上限 1/2 で赤になることを試作で測った）。doc を直す
  - `snotra-core/tests/path_query_cost.rs`: `measure_path_query_keystrokes` を恒久の計測コードとして残す（env の表示を外し、撤去条件を書き直す）。`measure_path_query_frame_cost` の doc の「無条件で無効化する」を直す（同じクエリを続けて叩くと 2 回目から使い回しになる旨を書く）。`//!` の「毎打鍵で走る」、列のコメント「区切りを打った瞬間から全件走査」、`measure_path_query_keystrokes` の「伸ばした先では前回の候補が空なので使い回さない」を直す
- `snotra-core/CLAUDE.md`「incremental cache とパスクエリの非互換」: 節を書き直す（見出しも変える。`.claude/rules/snotra-core-search.md` の参照を同じ変更で直す）
- `.claude/rules/snotra-core-search.md`: 上の見出しの参照と、括弧内の「has_path_sep との非互換」の語（`has_path_sep` に触れたら `can_reuse` の doc を読む行は、今も正しいので変えない）
- `docs/architecture.md`「パスクエリだけが 2 つの絞り込みを同時に失う」: 見出し（「同時に失う」が偽になる）・「両方を無効にする」の文・表の incremental cache の行・「毎打鍵払う唯一の経路」の段落を直す。見出しを変えたら旧名で `git grep` して参照を直す
- `docs/build-commands.md`: `measure_path_query_keystrokes` の計測コマンドの行を足す
- `scripts/smoke-egui.ps1`: パスクエリ打鍵のブロックのコメント 3 か所（「`c:\` は has_path_sep が真になり incremental cache が無効化される」と、「全件走査の経路（has_path_sep）」の 2 か所）を、非パス → パスの遷移で全件走査になる旨へ直す（smoke は `c` → `c:` → `c:\` と打つので、全件走査の経路であることは変わらない。セーフティネットのファイルなので、マージは合意してから）
- `PERFORMANCE.md`: 「採用: パスクエリでも伸ばしたクエリで前回の候補を使い回す（#1669）」の節を足す（HAL9000 と GPD の表と測定条件）

## 実装の順序

1. `SPEC.md` を直す（仕様変更）
2. 製品コードの試作の切り替えを外し、定数にする
3. テストを直す（Red を確かめる: 上限以下で集めるテストは、試作前の main の形に当てて落ちることを確かめる）
4. 散文（`CLAUDE.md`・rules・architecture・query_plan の `//!`・計測コードの doc）
5. `PERFORMANCE.md`・`docs/build-commands.md`

## 不変条件と異常系

- 正しさは `can_reuse`（read）が担う。収集の上限・数え合わせは最適化で、誤って集めなくても全件走査に戻るだけである。逆に、集めた候補が一致の一部だけになる誤り（葉の超過を reduce で無視する）は結果を変える。検知器は `path_query_reuse_matches_a_fresh_engine_on_every_keystroke`（試作で変異 3 種が赤になることを確かめた）
- 数え合わせは一致の件数を超えて数えない（数える時点で、その件まで含めて一致している）。ゆえに「超えた」と見たら本当に超えている。逆向きは起きる（64 件ごとに足すので、上限を少し超えて集めてから捨てる）。doc は「超えたと分かった時点で捨てる」と書き、「上限を超えたら集めない」と断定しない
- `prev_candidates` を空にする経路では `Vec::new()` に置き換え、容量を次の打鍵まで残さない
- `with_parent_match` のカーソルは飛び飛びの添字でも正しい（親のチェーンを読み直す）。同一性は上のテストが 4 スレッドで見る

## テスト方針と検証コマンド

- `cargo test -p snotra-core`（lib と統合テスト）、`cargo clippy`、`cargo doc`、`npm run governance:check`（`docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A・E・F。ツール `verify:tree` が回す）
- 計測は試作で済んだ版と製品の版の差が定数化と env の撤去だけなので、測り直さない。差が出うる変更（数え合わせを上限が有限のときに限る）は試作の最終版にすでに入っている

## SPEC.md・関連文書の更新

上の「変更するファイル」のとおり。`formal/` には置かない（下の未確定を参照）。

## 新しく導入する用語

- 「収集の上限」（候補を集める件数の上限）: 標準の語で言える（(A)）。`docs/glossary.md` には足さない（1 か所の doc と SPEC で閉じる）
- 「数え合わせ」（葉の間で集めた件数を共有の数に足し合わせること）: 標準の日本語。初出の doc で括弧に説明を添える

## 作業項目

### フェーズ 1: 仕様と製品コード

- [x] `SPEC.md` 4.2.1 の条件 5 と背景、条件 7 の背景を書き直す
- [x] `search.rs` の試作の env の切り替え 2 つを外し、`PATH_CANDIDATE_CAP_DIV = 2` にする。数え合わせを上限が有限のときだけ通す
- [x] `search.rs`・`scoring.rs`・`footprint.rs`・`query_plan.rs` の doc とコメントを、新しい不変条件へ揃える

### フェーズ 2: テスト

- [x] `path_query_collects_candidates_up_to_the_cap` を足し、main の形（パスクエリは集めない）に当てて赤を確かめる
- [x] `incremental.rs`・`path.rs` の旧挙動を名指す doc とテストを直す
- [x] `search_allocations.rs` の 2 本のクエリを、件数によらず 10 件だけ当たる形へ替える
- [x] `path_query_cost.rs` の計測コードを恒久の形へ直す

### フェーズ 3: 文書

- [x] `snotra-core/CLAUDE.md` の節と `.claude/rules/snotra-core-search.md` の参照
- [x] `docs/architecture.md` の表と段落
- [x] `docs/build-commands.md` の計測コマンドの行
- [x] `scripts/smoke-egui.ps1` のコメント
- [x] `PERFORMANCE.md` に採用の節を足す

## 検証とレビューのラウンド

- ラウンド 1（eeaa7bed）: verify:tree green（A・E・F）。3a: /race-check 境界 1（collected）[安全]・/symmetric-check 取り違えの候補 1（update の kana/path 引数）を変異へ回した・/dry-check 重複 0。委譲: 指摘 High 2・Medium 2・Low 3・⚠️ 3、変異 9 本で生存 2（a: reduce の超過の伝播・c: reduce の合計判定）。直した: High-1 と Medium-2（変異 a・c を検知するテスト 2 本を足した）・Low-2（keystrokes の doc と見出しに include_path_env）。直さない（挙動を変えない）: High-2 の訳語「数え合わせ」・Medium-1（根で超過の印を捨てる形。葉が 1 枚なら fold が守り、変異 b は赤）・Low-1（PERFORMANCE.md の過去の節は歴史の記録）・Low-3（変異 h は reused > 0 で赤）。実地: keystrokes のフィルタが 1 本だけを選ぶことを確かめた
- ラウンド 2（9797b7a8）: verify:tree green（A・E・F）。委譲: High 0・Medium 0・Low 1・⚠️ 2、変異 8 本で生存 0（新しい 2 本が a・c を assert で赤）、新しい 2 本は 1・4 スレッドで各 5 回安定。直さない: Low-1（2 本目は 4 スレッドでも緑・c で赤と実測）・⚠️-1（葉の割れ方を assert しない。rayon の割れ方が変わると検知器が空振りする）・⚠️-2（訳語。挙動を変えない）
- 軸の違うレビュー 1 回目（/code-review high・9797b7a8。立った条件: (1) 委譲の所見を主が退けた）: 6 件。直した 4 件: 恒久の計測 at_operating_point と frame_cost が同じクエリを続けて叩き、2 回目から使い回しの額を測る（標本ごとに RESET_QUERY を挟む）・「収集を止めても結果は変わらない」の 3 か所（全部捨てるのが不変条件）・PERFORMANCE.md 2631 行の消えた関数名・query_plan と architecture の全走査の打鍵の数え上げ（can_reuse を指す）。残した 2 件: fold が一致ごとに共有の件数を load する（GPD の +135〜431 µs の原因かもしれない。直すと記録した計測が製品の版を表さなくなり、測り直しが要る。費用の改善で結果は変わらない）・search_allocations の文言（MAX_RESULTS と一致件数が同じ 10 である前提。文言だけ）
- ラウンド 3（24206e82）: verify:tree green（A・E・F）。軸の違うレビュー 2 回目（/code-review high・24206e82）: 7 件。直した 4 件: SPEC の「含まないクエリ（から含むクエリ）への遷移」の読み違い・「区切りを打った打鍵は使い回さない」の説明（2 つ目以降の区切りは伸ばした打鍵として使い回す。初めて区切りを打った打鍵に限る）・計測の users 行まで切っていた（パスクエリの行だけ切る）・snotra-core/CLAUDE.md に理由を書いていた。残した 3 件: 一致ごとの共有の件数の load（前回と同じ）・葉自身の超過を共有の件数へ伝えない（ほかの葉が無駄に集めてから reduce で捨てる。費用だけで結果は変わらない）・search_allocations のパスクエリが 10 件だけに当たり、一致したエントリごとの確保を見なくなった（全件に当てると次の打鍵のための収集が件数に比例して確保するので、同じ形では測れない）
- ラウンド 4（b6c2d381）: verify:tree green（A・E・F）。軸の違うレビュー 3 回目（/code-review high・b6c2d381）: 3 件・正しさの不具合 0。直した 2 件: 打鍵ごとの同一性テストが上位 20 件しか比べていなかった（索引の件数まで比べる）・上限のテスト 2 本が上限 1 件を写していた（PATH_CANDIDATE_CAP_DIV から計算して前提を assert）。残した 1 件: 一致ごとの共有の件数の load（3 回とも出た。直すと記録した計測が製品の版を表さなくなるので、2 機で測り直す別の作業として PR に残す）
- ラウンド 5（d1798bbf）: verify:tree green（A・E・F）。軸の違うレビュー 4 回目（/code-review high・d1798bbf）: 8 件・正しさの不具合 0・すべて nit。挙動を変える指摘は無く、直さずに Step 3 を出る。残した要旨: 一致ごとの共有の件数の load（4 回とも出た・測り直しが要る）・query_plan と architecture の「区切りを打った打鍵など」（正本の can_reuse を指している）・計測のハーネスが区切りの一覧を写す・doc のフィールドの数・上限の値 1/2 の写し・数え合わせを >= にする変異を見るテストが無い（性能だけの退行）・#1070 後の表との差に収集の費用が入る

## 未確定（実装前に潰す）

- [x] （裁定）上限の割る数 — 試作で DIV 2・4・8 を両機で測り、結果を示して問うた。問い: 「DIV 2 で製品化してよろしいでしょうか。」 回答: 「ok」（2026-12-14）
- [x] `formal/` に論証を置くか — 置かない。`formal/CLAUDE.md`「使う場所の基準」の 3 つ目を満たさない: 比べるのは正規化を通した後の `path_query` の実値どうしで、外部の変換をまたがない（部分文字列の推移だけ）。検知器もテストで置ける（変異 3 種が赤になった）
- [x] `search_allocations.rs` が上限 1/2 で緑か — 赤。`SNOTRA_PROTO_PATH_CAP_DIV=2` で `path_query_full_scan_does_not_allocate_per_entry`（+29,288 バイト、基準 24,000）と NFD の 1 本が落ちた。全件が当たる fixture で、上限までの収集が件数に比例するため。クエリを件数によらず 10 件だけ当たる形へ替える（作業項目へ）
- [x] 0 件の後の打鍵（条件 7）と、kana の None → Some で全件走査に戻る件 — 今回の範囲に入れない。どちらも非パスのクエリの挙動も変える別の変更で、issue の要求に無い。報告書に記録済み。必要なら別 issue

## セルフレビュー

- リスク: 高（rayon の葉の間で共有する数え合わせ・セーフティネットのファイル `scripts/smoke-egui.ps1` と規範文書 `snotra-core/CLAUDE.md` を触る）
- plan-review: 独立レビュー1体（計画準拠。issue に無い人の裁定＝上限 1/2 が前提にあるため Step 2。観点は並行性と網羅性）
- エージェント数: 1（3b の 1 体を除く）
- 要対処: 6 件。すべて計画へ反映（tests/path.rs のコメントとテスト 1 本・search.rs の型と update の doc の列挙・architecture.md の見出しと文・rules の 2 行・smoke の残り 2 か所・path_query_cost.rs の 2 か所）
- 未検証: 変異 3 種（reduce の超過の伝播を外す・超過後も push を続ける・reduce の合計判定を外す）を製品の版で当てて赤になるかは、/implement の委譲先が変異注入で測る（試作では prefix 判定を外す・非パス→パスを許す・reduce の超過を無視する、の 3 種が赤になった）
- check スキル: /symmetric-check（can_reuse と update の対。どちらも prev_path_query を読み書きし、網羅パターンで片方だけの変更はコンパイルが止める）・/state-check（UI モードとガードは触らない。該当なし）。/race-check は計画段階では起動しない
- 散文の全件列挙: 語 5 / 総件数 183 行 / ★未掲載 16（計画へ足した 1: scripts/smoke-egui.ps1。残り 15 はパスキーの構築・has_path_sep の名前照合の飛ばしなど、incremental cache と無関係の出現） / ☆行未掲載 0

## 承認

- [x] 承認済み — 2026-12-14 / 問い: "この計画のとおり実装し、PR を作ってよろしいでしょうか（マージはこれまでどおり、フィーネの合意を待ちます）。" / 回答: "PR作成してください"
