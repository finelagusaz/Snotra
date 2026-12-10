# #1634 計画: 名前の照合を飛ばすパスクエリでは、かなの照合と entry_view の名前の読み込みも飛ばす

## 目的と受け入れ条件

名前に区切りが無い索引のパスクエリで、当たりえないかなの照合と、照合に使わない `entry_view` の読み込みを、全件の走査から外す。結果・順位・スコア・履歴のブーストは変えない（`SPEC.md`「4.1 検索方式」の「名前マッチ・かなマッチ・パスマッチの順で試行」どおり）。

受け入れ条件:

1. かなの照合を飛ばすのは、`!any_name_has_path_sep` かつ **かなのクエリ（`kana_query`）自身が区切りを含む**ときだけにする。
   - needle（`needle_has_path_sep`）では判定しない。`/` は `to_kana` で `・` に変わるからである。
2. `any_name_has_path_sep` は、**かなの列も測る**（構築時の実測。wana_kana の変換の性質を前提にしない）。
   - かなの列を据える経路はすべて測る: `assemble`・列ファイルの `parse`・`set_kana`・`extend_with_path_entries`。
3. `entry_view` は、名前の照合を飛ばすときは、一致が決まるまで呼ばない。
   - 近道の不一致で抜ける候補では呼ばない。
   - 一致した候補でも 1 回だけ呼ぶ。
4. 全モード（Prefix・Substring・Fuzzy）で、変更の前後の検索結果が一致する。次を含む。
   - 区切りが残るかなのクエリ（`\bin\` 型）
   - 区切りが `・` に変わるかなのクエリ（`/bin/`・`a/i` 型）
   - 表示名に区切りを含む索引
   - かなの列だけに区切りを含む列ファイル
5. `measure_path_query_frame_cost_at_operating_point`（release・実 `index.bin`）で、Substring と Fuzzy の両方で、次の 2 つのクエリの p50 の範囲が基準と重ならない（速い側）: `\zzz-no-such-path\`、`\bin\`。
   - `/bin/`・`c:\`・`c:\users\` は、基準の 2 ビルドの揺れの幅を超えて遅くならない。
   - 満たさなければ、実装を止めて報告する（採否はユーザーと決める）。
   - 試作の値: Substring `\zzz-no-such-path\` 8156 → 7247、`\bin\` 9089 → 7272 µs。`/bin/` は試作で約 2 ms 退行した。原因は、試作が 1 件ごとに判定していたためと推定している。
6. `tests/path_query_cost.rs` の誤った主張（パスクエリのかなのクエリは常に `None`）を直す。
7. 読み込みの費用: `measure_real_index_footprint`（release・実 `index.bin`）の「ロード」と「構築」の壁時計と常駐を、変更の前後で 3 標本ずつ記録する。
   - 常駐（MiB・blocks）は不変であること。
   - 壁時計の増分は、かなの連結バイト列を 1 パス舐める分（数 ms）に収まること。名前の 3 本を舐める費用は、`PERFORMANCE.md`「対価: 構築が 2 → 7〜9 ms（3 標本）」が受容した額である。それを大きく超えるなら、実装を止めて報告する。

## 変更するファイル

- `snotra-core/src/search/query_plan.rs`
  - `QueryPlan` に `kana_has_path_sep: bool` を足す。
  - かなの照合器と区切りの判定を同じ 1 つの文字列から作る小さな関数 `kana_matcher_inputs(kana_query: &str) -> (Finder<'static>, bool)` を足す。`prepare_query_plan` はそれを呼ぶ。
- `snotra-core/src/search/scoring.rs`
  - `skips_kana_match(plan, any_name_has_path_sep) -> bool` を足す（`skips_name_match` と同じ形。doc は定理を指す）。
  - `score_one_entry`:
    - `skip_name` を先に決める。
    - `entry_view` は `(!skip_name).then(..)` で先に引き、`score.is_none() && plan.path_query.is_none()` の早期 return の直後で `unwrap_or_else` して 1 度だけ確定させる。
    - かなの照合の条件に `!skips_kana_match(..)` を足す。
  - 冒頭のコメント（「必ず関数先頭（entry_view より前）」）と、`score_one_entry` の内部順序の doc を直す。
  - `entry_view` の doc（「どのみち照合に要る文字列」）も直す。
- `snotra-core/src/search.rs`
  - `names_have_path_sep` が、かなの列の連結バイト列も舐めるようにする（引数に `kana: &NameArena` を足す）。
  - `SearchEngine::any_name_has_path_sep` の doc に、かなの列を測ることと、かなの照合も飛ばすこと（`skips_kana_match`）を足す。
  - `names_have_path_sep` の doc（「照合が読む文字列（`entry_view` が返す 2 本）は、どれもこの 3 本のいずれか」）を、かなの列を含む形に直す。
- `snotra-core/src/search/build.rs`
  - `assemble` の末尾の測りに、かなの列を渡す。直上のコメント（3 本のアリーナを舐める・額の正本は「対価」節）も直す。
  - `set_kana`: かなを建てたら、`any_name_has_path_sep |= <かなの列に区切りがある>` とする。
  - `extend_with_path_entries`: 区切りの OR に `contains_path_sep(&kana)` を足す。
- `snotra-core/src/indexer/colfile.rs`
  - `parse` の測りに、かなの列（在れば）を渡す。
  - `//!` の `any_name_has_path_sep` の記述を直す。
- `formal/Snotra/Search/SkipName.lean`
  - 系 `skip_kana_sound` を足す（Substring の照合 `find` に対して、needle が区切りを含み haystack が含まなければ当たらない。`.sub` の証明を使う）。
  - 反例の定理 `kana_sep_necessary` を足す（`to_kana` を変数に置き、needle が区切りを含んでも、変換後のかなのクエリが含まなければ当たりうる）。
  - `-- 対応:` 行に `skips_kana_match`・`kana_substring_score`・`kana_matcher_inputs` を足す。
  - `names_have_path_sep` の指紋は、モデルを読み直してから書き換える（`formal/CLAUDE.md`「指紋が赤になったら」）。
  - 冒頭の doc の「呼び出しの形は指紋に入れない」の列挙に、`score_one_entry` が `skips_kana_match` の真でかなの照合を飛ばす形を足す。
  - 既存のファイルへ系を足すので、`CheckAxioms.lean` の `canaryTheorems` は変えない（`formal/CLAUDE.md` が求めるのは新しいファイルの主定理だけである）。
- `snotra-core/src/search/tests/migemo.rs`:
  - `/` のクエリでかなの一致が残るテスト（全モード）。
  - 単体: `\bin\` 型のクエリで `plan.kana_has_path_sep` が真、`a/i` 型では偽。（実装時の変更）`skips_kana_match` は private のまま直接は呼ばない。`snotra-core/CLAUDE.md` がテストのために可視性を広げることを禁じ、private を読むテストの置き場（`search/scoring/tests.rs`）は formal のデータ生成専用である。合成（`kana_has_path_sep && !any_name_has_path_sep`）の誤りは挙動テストが捕らえる
- `snotra-core/src/search/tests.rs`（`names_have_path_sep` の単体テストの置き場所）: かなのアリーナだけに `\` がある入力で真を返す。
- `snotra-core/src/search/tests/path.rs`
  - `path_env_merge_does_not_raise_any_name_has_path_sep` の migemo 有効版。
  - `skipping_name_scoring_changes_nothing_over_real_index` を migemo 有効にし、`\bin\` 型のクエリを足す。
  - `entry_view` の後回しで順序とブーストが変わらないテスト（履歴と同点を含むパスクエリ。`any_name_has_path_sep = true` に強制した同じエンジンと順序ごと比べる）。
- `snotra-core/src/indexer/colfile/tests.rs`: かなの列だけに区切りがある列ファイルで、フラグが立つテスト（`path_separator_in_a_name_is_measured_not_read_from_the_file` の隣）。
- `snotra-core/tests/path_query_cost.rs`: `migemo_enabled` の項の誤りを直す。
- `docs/architecture.md`: `score_one_entry` の段の表の name / file_name の行と kana の行に、パスクエリで飛ばす条件を書く。
- `PERFORMANCE.md`
  - 採用の節を足す（前後の p50 と条件）。
  - 「パスクエリでも kana の照合が全件に走る」の段落（「削れる区間の候補である（試していない）」）を、新しい節を指す形に直す。
  - 「対価: 構築が 2 → 7〜9 ms（3 標本）」に、かなの列も舐めるようになったことと、受け入れ条件 7 の実測値を追記する（歴史の数値は書き換えない）。

## 実装の順序

1. `names_have_path_sep` にかなの列を足し、4 つの経路で測る。かなの列のテスト（colfile・PATH 併合）を先に書いて Red を確かめる。
2. `kana_matcher_inputs`・`QueryPlan::kana_has_path_sep`・`skips_kana_match` はシグネチャだけ置き、中身を `false` にする。かなの照合のテストを書く。守りのテストは緑のままである（`false` は「飛ばさない」）。
3. 中身を入れ、`score_one_entry` を書き換えて Green にする。
4. `entry_view` を後回しにし、順序とブーストのテストを通す。
5. Lean の系と反例を書き、指紋を更新して `formal:check` を通す。
6. 文書と計測。

## 不変条件と異常系

- `any_name_has_path_sep` は保守側（`true`）から組み、測って `false` にする形を保つ。測り損ねても「飛ばさない」になる。
- かなの列を据える 4 経路のどれかで測りを忘れると、その経路でかなに区切りがあっても飛ばしてしまう。
  - ただし、名前から作るかなは、wana_kana 5.0.0 では区切りを含まない（`research.md` の総当たり）。そのため、テストで赤にできるのは列ファイルの経路だけである。
  - ほかの 3 経路は、同じ関数か同じ OR の形を通すことで揃える。
- `set_kana(false)` でかなの列を空にしても、フラグは下げない（保守側のまま）。
- `plan.kana_query` を `None` に潰す形で飛ばさない。`IncrementalCache` の `prev_kana_query` と `kana_monotonic` が読み書きの対を持つ。`prepare_query_plan` は索引に依らない自由関数のまま保ち、索引のフラグを plan に入れない。
- `needs_fn_score` の `!skip_name &&` の短絡は残す（外すと、`v` が無いのに `v.entry` を読む）。（実装時）短絡は `v_early` の `Some` の腕が担う形にした（`Some` ⟺ `!skip_name`）。
- `ScoredEntry.lower_name`（同点の第 3 キー）は `entry_view(i).lower_name` から取る。`lower_names.get(i)` だけを読むなどの近道をしない（`c:\` のように同点が大量に出るクエリで、順序だけが静かにずれる）。
- 区切りの判定は `crate::query::contains_path_sep` 1 本を通す。
- `kana_available = false`（migemo 無効で構築）の panic ガードは残し、意味を混ぜない（`skips_kana_match` とは別の条件として書く）。
- `entry_view` を後回しにした後で、`v` を読む箇所は次のとおり。どれも一致が決まった後か、`skip_name` が偽のときだけである。
  - 名前の照合（`skip_name` が偽のとき）
  - `has_dot` の file_name の照合（`skip_name` が偽のとき）
  - `finish` の `lower_name`
  - フォルダ展開の照合の `is_folder`
- U+FF9E・U+FF9F で `to_kana` が戻らない件（別 issue にする）は、この変更で増えも減りもしない。

## テスト方針と検証コマンド

- かなの列の測り:
  - colfile: かなの節だけに `\` を含む列ファイルを組み、`parse` のフラグが `true` になる。
  - PATH 併合（migemo 有効）: 区切りの無い PATH エントリを足してもフラグが立たない。
- かなの照合:
  - `/` のクエリでかなの一致が残る（全モード）。名前 `あ・い`・クエリ `a/i` 型。`needle_has_path_sep` や `skip_name` で飛ばす変異を検出する。
  - 表示名が区切りを含む索引で、`\bin\` 型のかなの一致が残る。
  - 実 `index.bin`（無ければ自動スキップ）: migemo 有効で、`\bin\` 型を含むクエリの結果が、フラグを `true` に強制した版と一致する。
- `entry_view` の後回し: 履歴と同点を含むパスクエリで、フラグを `true` に強制した同じエンジンと順序ごと一致する。
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A（Rust）と G（formal・ガバナンス）。E・F は常に走る。
- 計測: `measure_path_query_frame_cost_at_operating_point`。基準は `origin/main` を 2 度ビルドしたもので、順・逆の 2 巡で測る（#1631 と同じ形）。

## SPEC.md・関連文書

- `SPEC.md`: 変えない。当たりえない照合を飛ばすだけで、試行の順序と結果は同じである。
- `snotra-core/CLAUDE.md`: 変えない。
- そのほかの文書は「変更するファイル」のとおり。

## 作業項目

### フェーズ 1: かなの列も測る

- [x] colfile と PATH 併合（migemo 有効）のテストを書き、Red を確かめる — colfile は Red を確かめた。PATH 併合は「立たない」向きの守りなので、変更前から緑（計画の「守りのテストは緑のまま」）
- [x] `names_have_path_sep` の単体テスト（かなのアリーナだけに区切り）を書き、Red を確かめる
- [x] `names_have_path_sep` にかなの列を足し、`assemble`・`parse`・`set_kana`・`extend_with_path_entries` で測る
- [x] `any_name_has_path_sep` の doc と colfile の `//!` を直す

### フェーズ 2: かなの照合を飛ばす

- [x] `kana_matcher_inputs`・`QueryPlan::kana_has_path_sep`・`skips_kana_match` を置く（中身は `false`）
- [x] かなの照合のテスト（`migemo.rs`・`path.rs` の実 index 版）を書く
- [x] 中身を入れて Green にする

### フェーズ 3: entry_view を後回しにする

- [x] 順序とブーストのテストを書く
- [x] `score_one_entry` を書き換え、コメントと doc を直す

### フェーズ 4: 定理

- [x] `SkipName.lean` に `skip_kana_sound` と `kana_sep_necessary` を足し、`-- 対応:` と指紋を更新する
- [x] `npm run formal:check` を通す（定理 103 件・モデル 5014 件）

### フェーズ 5: 文書と計測

- [x] `tests/path_query_cost.rs` の誤りを直す（あわせて実運用点の計測に `\bin\`・`/bin/` の行を足した）
- [x] `docs/architecture.md` の段の表を直す
- [x] 計測して `PERFORMANCE.md` に節を足し、旧段落を直す（検索の p50 と、受け入れ条件 7 の読み込みの費用）

### 検証とレビューのラウンド

- [x] ラウンド 1（d12a0c1f）— ツール green（A・E・F・G、warnings なし）。委譲: High 1・Medium 3・Low 3・⚠️ 5。変異 11 件のうち生き残り 7 件（M3 連言を外す＝H1、M6a・M6b は予告どおり、M6c は差分より前からの形、M7 は同点の第 3 キーで差分より前からの欠け、M8・M9 は性能のみで検知器なし）。実地: formal:check・governance:check を打ち、計画の値と一致。直したもの: H1（計画にあったのに書いていなかった「表示名が区切りを含む索引で `\bin\` 型の kana の一致が残る」テストを足し、M3 で赤を確認・doc の検知器名を直す）、M-a（基準を 2 ビルドにして順・逆で測り直す）、M-b（構築の壁時計を記録）。残したもの: M-c と L3（差分より前から）、L1・L2 と ⚠️ の言い回し（挙動を変えない）
- [x] ラウンド 2（244025b9）— ツール green（A・E・F・G、warnings なし）。委譲: H1 解消（M3 で新しいテストが assert で赤）。新しい所見 Low 2・⚠️ 2、L1・L2 と M-c への異論。直したもの: L1（entry_view を引かない範囲を、近道で不一致と決まった候補に限る書き方へ・scoring.rs・architecture.md・PERFORMANCE.md）、L2（経路の数を消す）、R2-L1（生き残り 7 件）、R2-L2・R2-W1（構築で測り足す 262 件と、読み込みの額が揺れの幅と同じであることを書き添える）、M-c（c: で alpha が Beta より前の assert を足し、M7 で赤を確認）。残したもの: L3（差分より前から）、R2-W2（表の元の出力を委譲先が数え直せない・主の scratchpad にある）
- [x] ラウンド 3（85e03e46）— ツール green（A・E・F・G、warnings なし）。委譲: Critical/High/Medium/Low 0・⚠️ 3。M7 で新しい assert が赤、直した記述が score_one_entry の事実と合うことを確認。残したもの: R3-W1（assert が Option どうしを比べる。直前の件数 6 の assert が両方を Some に保つ）、R3-W2（構築で測り足すのが 262 件だけなのは列ファイルが kana を持つ前提）、R3-W3（行の長さ）——どれも挙動を変えない
- [x] 軸の違うレビュー（/code-review high・85e03e46）— 立った条件: (1) 委譲先の ⚠️ を主の裁定で退けた。対象 origin/main...HEAD。2 件（nit 2）・直した 2・残した 0: entry_view の doc が L1 と同じ強さで残っていた 1 文、同点の第 3 キーの assert が Option どうしを比べていた（R3-W1 と同じ）
- [x] ラウンド 4（a973fc85）— ツール green（A・E・F・G、warnings なし）。委譲: Critical/High/Medium 0・Low 1。M7 で unwrap した assert が順序で赤。残したもの: R4-L1（score_one_entry の中のコメント 1 行「一致が決まった後で引く」が強い。挙動を変えない）
- [x] 軸の違うレビューの再実行（/code-review high・a973fc85）— 直した 2 件の解消を確認。新しい所見は nit 1（R4-L1 と同じもの）で、残した

## 未確定（実装前に潰す）

- [x] 前提の検知器の debug での所要時間 — 1 文字の全 1,112,059 字で 0.58 s、ASCII 3 文字の全 804,357 通りで 0.65 s だった。ただし、下の設計変更で wana_kana の前提を置かなくなったので、検知器は置かない
- [x] 敵対的調査（`workspace/adversarial-1634.txt`）の所見を計画へ反映する — 採否は `research.md`「敵対的調査（3b）の所見と採否」に残した。計画へは「`entry_view` を 1 回だけ引く」を不変条件に足した
- [x] wana_kana の前提で論証するか、かなの列を測るか — 独立導出（`workspace/plan-review-1634-derive.md`）の推す (b)（かなの列も構築時に測り、既存の `any_name_has_path_sep` へ OR する）を採る
  - 既存の doc が、このフラグを「契約ではなく構築時に測った結果」と定めている。列ファイルの値を信じない形にも揃う。
  - フィールドは増えない。
  - wana_kana の前提の検知器も、`CheckAxioms.lean` の変更も要らなくなる（セーフティネットに触れない）。
  - 却下した (a)（wana_kana の前提を Lean の `Premises` と検知器で持つ）の理由は、撤去コミットへ回収する: 列ファイルの kana は検証されずに読まれる。前提は総当たりの範囲しか測れない。

## 承認

- [x] 自己承認 — 2026-12-10 / 仕様変更: なし — `SPEC.md` を変更ファイルに含まない（当たりえない照合を飛ばすだけ） / 戻せない変更: なし — `index.bin` の形式も版も変えない（フラグはファイルに持たず、読み込み時に測る） / 人の裁定: なし

## セルフレビュー

- リスク: 高（`names_have_path_sep` の引数が `search` と `indexer/colfile` をまたぐ。`formal/` の定理を変える）
- plan-review: 独立レビュー1体（Step 2b の独立導出・`workspace/plan-review-1634-derive.md`。計画は見ていないと申告）
- エージェント数: 1（ほかに 3b の敵対的調査 1 体）
- 要対処: 2 件。
  - 導出の推す (b)（かなの列も測る）を採り、計画を書き直した。
  - 導出の全文（テストと不変条件の節）と突き合わせ、計画に無かったものを足した: `skips_kana_match` の単体テスト、`kana_query` を潰さない・`needs_fn_score` の短絡・同点の第 3 キー・判定関数 1 本の不変条件。あわせて、読み込みの費用の受け入れ条件 7 と、`names_have_path_sep` の単体テストを足した。
  - 導出 ∖ plan の残りは無い。
  - plan ∖ 導出は `kana_matcher_inputs` の切り出しだけである。定理の指紋を小さな関数へ向けるためのものである。
- 追加のレビュー: 書き直した差分は導出そのものなので、再導出はしない
- 未検証:
  - `/bin/` の試作での退行の原因（受け入れ条件 5 の計測で確かめる）
  - かなの列の測りのうち、テストで赤にできるのは `parse` の経路と `names_have_path_sep` そのものだけである。`assemble`・`set_kana`・`extend_with_path_entries` は、名前から作るかなが区切りを含まない（wana_kana 5.0.0）ので、測りを外しても挙動が変わらない。同じ関数か同じ OR の形を通すことで揃える
- check スキル: /dry-check 相当の照合。`skips_kana_match` は `skips_name_match` と並べて別に持つ。片方だけが変わる将来（かなの判定は `kana_query` を見る）があるので、束ねない
- 散文の全件列挙:
  - 1 回目（語 5: `kana_substring_score` `skips_name_match` `entry_view` `kana_finder` `entry_kana`）: 総件数 79 行 / ★未掲載 10（計画へ足した 2: `search.rs` の `any_name_has_path_sep` の doc・`PERFORMANCE.md` の旧段落。残り 8 はテストと `entry_view` の読み替えの一般的な記述で、偽にならない） / ☆行未掲載 0
  - 2 回目（設計 (b) の語 4: `names_have_path_sep` `any_name_has_path_sep` `set_kana` `extend_with_path_entries`）: 総件数 82 行 / ★未掲載 12（計画へ足した 0。どれもテストの呼び出しか、PATH 併合・ツリーの記述で、かなの列を測っても偽にならない） / ☆行未掲載 0。掲載済みのファイルのうち、偽になる行を計画へ足した: `names_have_path_sep` の doc、`build.rs` の測りの直上のコメント、`PERFORMANCE.md`「対価: 構築が 2 → 7〜9 ms」、`SkipName.lean` の冒頭の doc。`snotra-core/CLAUDE.md` の kana の行は、測る列を列挙していないので偽にならない
