# 調査: #1669 パスクエリでも、伸ばしたクエリで前回の一致候補を使い回す

## issue の要約

パスクエリ（区切りを含むクエリ）は、前回の一致候補を使い回さない（`IncrementalCache::caches_candidates`・#1070）。`norm_query` と `path_query` で正規化が違い、単調性を保証できないからである。そのため、1 文字打つごとに全件を走査する（HAL9000 で約 1 ms、GPD WIN Mini で約 3.4 ms）。issue の要求は 3 つ: 単調性の条件を書き出すこと、集める件数に上限を置くこと、1 文字ずつ打つ列を両機で測ること。受け入れ条件は、伸ばす列ごとに全件走査と結果が一致すること、伸ばした後の打鍵の p50 が 0 件の全件走査を下回ること。

試作はブランチ `claude/project-thread-ctqjnz`（d487431e）で済んでいる。両機の計測は `/mnt/project-files/1669-report.md`（HAL9000）と `1669-gpd-report.md`（GPD）にある。フィーネは上限を件数の 1/2 に決めた（2026-12-14 のスレッドで「ok」）。

## 関連するファイル・シンボル

- `snotra-core/src/search.rs`
  - `IncrementalCache`（`prev_query` / `prev_candidates` / `prev_mode` / `prev_kana_query`。試作で `prev_path_query` を足した）
  - `IncrementalCache::caches_candidates`（main。試作では `candidate_cap` に置き換えた）・`can_reuse`・`update`・`take_candidates`
  - `SearchEngine::search_with_options`（fold / `reduce_with`、`collect_candidates` → 試作で `collect_cap`・`collected`）
  - `MIN_PAR_CANDIDATES`
- `snotra-core/src/search/query_plan.rs`: `QueryPlan::path_query`（生クエリから `¥` → `\`、`normalize_entry_key`、`compose_for_path_match`）・`has_path_sep`。`//!` に「全エントリの走査が毎打鍵で走る唯一の経路になる」
- `snotra-core/src/search/scoring.rs`: `score_one_entry` の doc が `IncrementalCache::caches_candidates` を名指す
- `snotra-core/src/search/footprint.rs`: `IncrementalCache::footprint_row`（網羅パターン。試作で `prev_path_query` を足した）
- `snotra-core/src/search/path_store.rs`: `with_parent_match`（スレッドローカルのカーソル。使い回し時は添字が飛び飛びになる）
- テスト
  - `snotra-core/src/search/tests/incremental.rs`: `path_query_leaves_the_incremental_candidates_empty`・`non_path_query_still_populates_the_incremental_candidates`・`path_query_results_are_identical_to_a_fresh_engine`・`path_query_leaves_no_candidates_capacity_when_split`。試作で `path_query_reuse_matches_a_fresh_engine_on_every_keystroke` を足した
  - `snotra-core/src/search/tests/path.rs`: `path_query_whose_needle_has_no_separator_does_not_reuse_candidates`
  - `snotra-core/tests/search_allocations.rs`: `path_query_full_scan_does_not_allocate_per_entry`（doc が `caches_candidates` を名指す）
  - `snotra-core/tests/path_query_cost.rs`: `measure_path_query_frame_cost` の doc（「`has_path_sep` は incremental cache を無条件で無効化する」）。試作で `measure_path_query_keystrokes` を足した
- 文書
  - `SPEC.md`「4.2.1 インクリメンタル検索の不変条件」の条件 5 と、その背景
  - `snotra-core/CLAUDE.md`「incremental cache とパスクエリの非互換」
  - `.claude/rules/snotra-core-search.md`（「has_path_sep との非互換」と節名を指す）
  - `docs/architecture.md`（「パスクエリは全件 × 全段を毎打鍵払う唯一の経路」）
  - `PERFORMANCE.md`「採用: パスクエリで再利用されえない候補を集めない」（#1070。歴史の記録なので書き換えない）
  - `docs/build-commands.md`（`path_query_cost` の計測コマンドの行）

## 再利用できる既存のパターン

- kana の単調性（`prev_kana_query` の実値の接頭辞比較・(None,_) は可）。パスの単調性も同じ形で書ける
- `can_reuse` と `update` の網羅パターン（`..` を書かない）。状態を足すと read と write の両方でコンパイルが止まる
- 葉の予約（#1280）と `reduce_with`

## 技術的な制約

- 正しさは read 側（`can_reuse`）が担う。収集を止めても、空の `prev_candidates` で全件走査に戻るだけで結果は変わらない（`caches_candidates` の doc の論証）
- 一致集合は name・file_name・kana・path の和。パスの一致は `compose_for_path_match` を当てたキーに対する `path_query` の部分文字列。`path_query` が前回の `path_query` の接頭辞なら、今回の一致キーは前回にも一致する（部分文字列の推移）。他の 3 成分は既存の条件が単調性を持つ
- `has_path_sep` のときはビットマスクの前段を通らない。全件近くが当たるクエリ（`c:\`）で候補を集めると、全件ぶんの push と reduce の写しが乗る（試作で葉ごとの上限だけでは +300〜500 µs。葉の間の数え合わせで消えた）
- rayon の葉は `with_min_len(MIN_PAR_CANDIDATES)` で決まり、葉の数は外から見えない
- 上限は件数の 1/2 に決まった。代償は、上限の手前まで集めて捨てる打鍵（GPD の `c:\u` で +0.8 ms）

## 未解決の疑問

- `formal/` に論証を置くか（`formal/CLAUDE.md`「使う場所の基準」の 3 つ目を満たすか）
- `search_allocations.rs` の `path_query_full_scan_does_not_allocate_per_entry` が、上限 1/2 で今も緑か（試作の 1/8 では緑だった）
- 0 件の後の打鍵（`SPEC.md` 4.2.1 の条件 7）と、kana の None → Some で全件走査に戻る件は、今回の範囲に入れるか

## 敵対的調査（3b）の所見と採否

出力は `workspace/adversarial-1669.txt`。

- 壊せなかった: 一致集合の部分集合（`with_parent_match` を含む）／パス → 非パスで `norm_query` が接頭辞になる組は到達不能（区切りは正規化で消えも生まれもしない）／上限で集めなくても結果は変わらず、数え合わせは偽陽性を出さない（一致の下界を数える）／`formal/` は不要／測定環境（`Engine::search` は `search_with_options` をそのまま呼ぶ。config は substring・migemo 有効・PATH 併合で報告と一致）
- 壊せた（採る）: 旧挙動を前提にした散文の見落とし。`docs/architecture.md` の「両方を無効にする」と表の「無条件で無効」、`scripts/smoke-egui.ps1` のコメント。計画の変更ファイルへ入れた
- 壊せた（採る）: `search_allocations` は上限 1/2 で赤（自分の実測と一致）。計画で fixture のクエリを替える
- ⚠️（採る）: 数え合わせは 64 件ごとに遅れるので、上限を少し超えて集めてから捨てることがある。doc では「上限を超えたら集めない」と断定せず、「超えたと分かった時点で捨てる」と書く
- ⚠️（採らない）: 数え合わせの変異テストが無い。数え合わせを誤っても、集めない向きなら全件走査に戻るだけ、集める向きなら上限を超えて集めるだけで、どちらも結果は変わらない（費用だけの性質）。検知器は計測コード
- ⚠️（採る）: HAL9000 の `c:\users\` は受け入れ条件に届かない（索引の 48% がその下）。`PERFORMANCE.md` に書き分ける（計画に記載済み）
- ⚠️（採らない）: GPD の報告が見つからない — 委譲先の手元に無かっただけで、`/mnt/project-files/1669-gpd-report.md` にある
