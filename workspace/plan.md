# 計画: #1631 パスクエリの照合を親フォルダ単位にし、葉のフルパスを組み立てない

調査は `workspace/research.md`、反証は `workspace/adversarial-1631.txt`。

## 目的と受け入れ条件

パスクエリで名前・kana が全滅した候補について、子のキー（フルパス）を組み立てて `find` する代わりに、親のキーの照合の状態と子の 1 段から一致と位置を決める。索引の形式・検索の結果・履歴のブーストは 1 件も変えない（挙動を変えないので、`SPEC.md` は変えない）。

受け入れ条件:

1. **同値**: 近道の判定（一致するか・位置）が、現行の「キーを組み立てて（非 ASCII なら合成して）`find`」と全件で一致する。
   - 有限の字母での全数テスト（下の「テスト方針」）が緑。
   - 合成の fixture（ドライブ直下の根 `C:\`・深い木・兄弟・PATH の末尾・非 ASCII の祖先・名前に `/` を含む入力）で、検索の結果（`result_limit` を全件より大きくした全一致の集合・順位・スコア）が、近道を通らない参照と一致する。
   - 実 `index.bin` の全件で、近道の判定が現行の判定と一致する（実インデックスが無ければ自動スキップする既存の形）。
2. **状態の寿命**: 同じスレッドで needle の違う検索を続けても、前の検索の状態を使わない（反証の所見 2 の再現テストが緑）。索引の差し替えをまたいでも同じ。
3. **速さ**: `tests/path_query_cost.rs` の `measure_path_query_frame_cost_at_operating_point` を、基準（`origin/main`）と変更後で交互に測り、`\zzz-no-such-path\`（0 件）の p50 が同じ版の 2 回の揺れより大きく縮む。`c:\`・`c:\users\`・`\bin\` の各行が、揺れの幅を超えて退行しない。結果を `PERFORMANCE.md` に記録する。
4. 既存のテスト・`formal:check`・`governance:check` が緑。

## 設計

### 中核（親の状態と子の 1 段から決める）

親のキーを `K`、子の 1 段（名前と拡張子を ASCII 小文字化して連結したもの）を `s`、needle を `n` とし、`n` を最後の `\` で `h \ t` に割る。境界の区切りの位置 `b` は、`K` が `\` で終わるなら `|K| - 1`、そうでなければ `|K|`（`push_separator` は既に `\` で終わる `buf` に区切りを足さない）。

- `find(n, K) = Some(p)` なら、子も `Some(p)`
- そうでなく、`K[..b]` が `h` で終わり、`s` が `t` で始まるなら、子は `Some(b - |h|)`
- どちらでもなければ `None`

近道を使うのは次をすべて満たすときだけ。満たさなければ現行の経路（組み立て → 合成 → `find`）へ戻す（「戻す」は結果を変えず速さだけを落とす）。

- 子が根でない（`parent != NO_PARENT`）
- 親のキー `K` と、子の名前・拡張子がすべて ASCII（合成〈NFC〉が当たらない）
- 子の名前と拡張子が `\` も `/` も含まない（`push_segment` は `/` を `\` に変える。`any_name_has_path_sep` は拡張子を測らないので頼らない）
- needle が `\` を 1 つ以上含む

### 状態の置き場所と寿命

- `PathCursor` のチェーンの段ごとに、親の状態（`find(n, K)` の結果・`K[..b]` が `h` で終わるか・`K` が ASCII か）を遅延で求めて持つ。親の状態は、その親に最初に子が問い合わせたときに 1 度だけ求める（兄弟で共有する）。
- 状態は needle ごとの値なので、**検索 1 回ごとの通し番号**を添える。`QueryPlan` が作られるたびに大域の `AtomicU64` から番号を振り、カーソルは番号が違えば段の状態を捨てる（チェーンの `buf` と `stack` は needle に依らないので残す）。索引の差し替え（`generation`）では従来どおりチェーンごと捨てる。
- 親をチェーンへ載せる処理は、`PathCursor::normalized` の「親まで巻き戻す／根から作り直す」部分を関数に切り出して共有する（`normalized` の出力は 1 バイトも変えない）。
- 親がチェーンに無いときは、根から作り直す前に、チェーンに載っている最も深い祖先から書き足す。ソート順では `a\b c`・`a\b.txt` が `a\b` とその子の間に挟まり（`\` は `0x5C` で空白・`.` より大きい）、子の番で親がチェーンから外れていることが多い（独立導出の落とし穴 4）。

### `score_one_entry` での使い方

- パスマッチの段で、まず近道を試す。決まれば、一致しなかった候補はキーを組み立てずに `None` を返す。
- 近道で一致した候補には、#1450 の早期 return（`!history.may_hit(..)` なら履歴照合を飛ばす）を当てる。`may_hit` が真の候補だけ、従来どおりキーを組み立てて履歴照合する（キーを読むのは履歴照合だけ。反証の争点 5 で確かめた）。
- 近道で決まらなかった候補は、今の `with_normalized_key` の経路（パスマッチと履歴照合が同じキーを使う）をそのまま通る。

## 変更するファイル

- `snotra-core/src/search/path_store.rs` — `//!` と `with_cursor` の doc（「正規化キーを得る経路はここ 1 本」など、近道の追加で偽になる記述）、`PathCursor`（段ごとの状態・検索の通し番号）、親までチェーンを載せる関数（`normalized` から切り出し）、親の状態を求めて子の判定を返す関数、`with_cursor` と同じ形の入口
- `snotra-core/src/search/query_plan.rs` — `QueryPlan` に、needle を最後の `\` で割った `h`・`t` と検索の通し番号を足す（`path_query` が `Some` で `\` を含むときだけ）
- `snotra-core/src/search/scoring.rs` — `score_one_entry` のパスマッチの段（近道 → 早期 return → 戻りの経路）、境界の判定の純関数
- `snotra-core/src/search/tests/path.rs` — 下の「テスト方針」のテスト
- `formal/Snotra/Search/PathBoundary.lean`（新規）— 境界の定理
- `formal/Snotra.lean` — import を足す
- `formal/CheckAxioms.lean` — `canaryTheorems` に主定理を足す
- `PERFORMANCE.md` — 計測の記録
- `docs/glossary.md` — 新しく導入する語
- `docs/architecture.md` — 計算量の表の「パスマッチ（部分文字列探索）」の行（葉は `O(フルパス長)` でなくなる）と、その下の `PathCursor` の段落（照合の状態も段ごとに持つ）
- `snotra-core/CLAUDE.md` — 「記録側と照合側は同じ関数を通す」の項に、照合の近道も `find` の規則を再実装していること・一致を守る検知器（全数テストと定理）を足す

## 実装の順序

1. 境界の判定を純関数として書き、全数テストで現行の `find` と突き合わせる（Red → Green）
2. 定理を書く（`formal/`）
3. `QueryPlan` に `h`・`t`・通し番号を足す
4. `PathCursor` に段の状態と通し番号を足し、親までチェーンを載せる処理を切り出す（既存のカーソルのテストが緑のまま）
5. `score_one_entry` に近道を入れる
6. 同値・寿命のテスト（合成 fixture・実 `index.bin`）
7. 計測と記録

## 不変条件と異常系

- `PathCursor::normalized` の出力（識別用のキー）は変えない。既存の `path_store_cursor_matches_full_rebuild`・`path_store_cursor_matches_normalize_entry_key_over_real_index`・`path_store_cursor_discards_chain_across_stores` が緑のまま
- 近道の条件を 1 つでも満たさない候補は現行の経路を通る。条件の判定を外す・弱めると全数テストか合成 fixture が赤になること（変異注入で確かめる）
- `with_cursor` と同じく、スレッドローカルを `f` の中から再び借りない（`borrow_mut` の二重取得は panic）。近道の入口と `with_normalized_key` を入れ子にしない
- 通し番号が一巡して同じ値になることはない（`u64`）
- 並列の塊の先頭・incremental の再利用候補・PATH の末尾（並び順の外）では、親がチェーンに無いことがある。作り直してから状態を求める（結果は同じで、速さだけが落ちる）

## テスト方針と検証コマンド

- **全数テスト**（`search/tests/path.rs`）: 字母 `a`・`b`・`\` で、`K`（長さ 1〜5）・`s`（`\` を含まない長さ 0〜4）・`n`（`\` を含む長さ 1〜4）の全組み合わせについて、境界の判定と `memchr::memmem::Finder::new(n).find(K')`（`K'` は `push_separator` と同じ規則で組む）が一致する
- **合成 fixture の検索**: 上の受け入れ条件 1 の fixture で、`search_with_options` の結果が参照（全エントリの `normalize_entry_key(target_path)` を合成して `find` した集合と位置から作る期待値）と一致する。Substring・Prefix・Fuzzy の 3 モード
- **並び**: `a\b`・`a\b c`・`a\b.txt`・`a\b\x` の順の fixture で、近道の判定と `normalized` の出力が現行と一致する
- **寿命**: 同じスレッドで needle の違うパスクエリを 2 回続け、2 回目の結果が単独で走らせた結果と一致する。索引を差し替えた後も同じ
- **履歴**: パスマッチで一致した兄弟のうち、履歴のある方だけがブーストされて順位が入れ替わる（#1450 の既存テストの形をパスクエリへ）
- **実 `index.bin`**: 全件で近道の判定と現行の判定が一致する（無ければ自動スキップ）
- 変異注入（`/implement` の委譲先が行う）: 区切りで終わる `K` の補正を外す・通し番号の比較を外す・ASCII の条件を外す・区切りの条件を外す、のそれぞれで上のテストのどれかが赤になる
- 検証コマンドは `docs/build-commands.md`「変更後の検証チェックリスト」の該当カテゴリ（Rust のテスト・clippy・`formal:check`・`governance:check`）
- 計測: `tests/path_query_cost.rs` の `measure_path_query_frame_cost_at_operating_point` を、実 `index.bin` の写しを `SNOTRA_CONFIG_DIR` で指して、基準と変更後を交互に各 2 回以上

## SPEC.md・関連文書

- `SPEC.md`: 変更なし（検索の結果を変えない）
- `PERFORMANCE.md`: 新しい節（測定条件・交互の A/B・測っていないもの）
- `docs/glossary.md`: 「親の照合状態」を足す
- `snotra-core/CLAUDE.md` のモジュール構成: `.rs` の追加・削除が無いので変更なし

## 新しく導入する用語

- **親の照合状態**（パスクエリの needle に対する、親のキーの `find` の結果と境界の判定をまとめたもの）— `docs/comment-guidelines.md`「言語（日英）」の判定: (A) 日本語の一般語の組み合わせで意味が通る。`path_store.rs`・`scoring.rs`・`formal/` の 3 か所で使うので `docs/glossary.md` に足す
- **境界の照合**（needle の最後の区切りを、親と子の間の区切りに重ねて判定すること）— (A)。定理と doc で使う。glossary には「親の照合状態」の項で説明する

## フェーズと作業項目

### フェーズ 1: 境界の判定と証明

- [x] 境界の判定の純関数を `scoring.rs` に書く（入力: 親の照合状態と子の 1 段。出力: 位置か不一致）
- [x] 全数テストを `search/tests/path.rs` に書き、現行の `find` と一致させる
- [x] `formal/Snotra/Search/PathBoundary.lean` に定理を書く（`find` は中身の見えない変数とし、「最初の出現を返す」を `契約: memchr の Finder::find（最初の出現の位置を返す）` の仮定に置く。`s` が区切りを含まない仮定には、外すと偽になる反例を置く）
- [x] `formal/Snotra.lean` と `formal/CheckAxioms.lean` に足す

### フェーズ 2: 状態と配線

- [x] `QueryPlan` に `h`・`t`・検索の通し番号を足す
- [x] `PathCursor` から「親までチェーンを載せる」処理を切り出し（最も深い祖先から書き足す形）、`normalized` がそれを使う
- [x] `PathCursor` に段ごとの親の照合状態と通し番号を足し、近道の入口を足す
- [x] `score_one_entry` のパスマッチの段に近道と、一致した候補への `may_hit` の早期 return を入れる

### フェーズ 3: 同値と寿命のテスト

- [x] 合成 fixture の検索の同値テスト（3 モード）
- [x] 並びのテスト（親と子の間に兄弟が挟まる fixture）
- [x] 寿命のテスト（needle を替えた連続検索・索引の差し替え）
- [x] 履歴のブーストのテスト（パスマッチの兄弟）
- [x] 実 `index.bin` の全件の同値テスト

### フェーズ 4: 計測と記録

- [x] `docs/architecture.md`・`snotra-core/CLAUDE.md`・`path_store.rs` の `//!` を直す（計画の「変更するファイル」）
- [x] `formal/CheckModels.lean` と `model-cases.txt` に `path_boundary` の照合を足す（`formal/CLAUDE.md`「定理を書くとき」の実行できる形の項・計画外で判明）

- [x] `measure_path_query_frame_cost_at_operating_point` を基準と変更後で交互に測る（基準 2 ビルド・順逆 2 巡。0 件 −1.2〜1.8 ms・`c:\` は区別できない）
- [x] `PERFORMANCE.md` に節を足す
- [x] `docs/glossary.md` に「親の照合状態」を足す
- [x] `docs/build-commands.md`「変更後の検証チェックリスト」の該当カテゴリをすべて実行する
- [x] ラウンド 1（`9297024f`）: verify:tree A・E・F・G green / 委譲の指摘 High 2・Medium 2・Low 1・⚠️ 3 / 変異の生存 3（M2 通し番号・M3 ASCII・M4 区切り。テストの穴）/ 実地: formal:check・実 index の近道 99.3% / 直したもの: 3 つの穴を塞ぐテスト（寿命の失効・非 ASCII の親と子・列ファイルから組んだ区切り入りの名前）と PERFORMANCE.md の縮み幅。言い回しだけの指摘（「近道」の用語・表の書き方）は直さない。全数テストの子の段の長さを計画どおり 0〜4 へ広げた（実装は 0〜3 だった）
- [x] ラウンド 2（`da718879`）: verify:tree A・E・F・G green / 委譲の指摘 0（⚠️ 1・assert の文面に合成前の文字が出る見た目だけ）/ 変異の生存 0（M2・M3a・M3b・M4 が新しいテストで assert の赤。M1・M5a・M6・M7 も赤のまま）/ 実地: 変異の書き戻しはハッシュ一致
- [x] 軸の違うレビュー: 立った条件 (1)（委譲の所見のうち「近道」の用語と表の書き方を、挙動を変えないとして退けた）/ `/code-review high perf/path-query-parent-state` / 件数 0・直した 0・残した 0

## 未確定（実装前に潰す）

- [x] 状態を求める時機（段を積むたびか、子に問われたときか） — 子に問われたときに遅延で求める。葉を前もって知る列は形式に無く（反証の所見 5）、足すと形式が変わる
- [x] `formal/` に定理を置くか — 置く。`formal/CLAUDE.md`「使う場所の基準」の 3 条件（上限の無い入力・黙って結果が変わる・memchr の `find` の約束をまたぐ）が立つ。全数テストは定理の代わりではなく、実物の `find` との照合として併置する
- [x] 状態の寿命の持たせ方 — 検索 1 回ごとの通し番号（反証の所見 2）。fold の init 側へ置く案は、`with_cursor` と別のスレッドローカルを足すことになり、チェーンとの同期が要るので採らない

## 承認

- [x] 自己承認 — 2026-12-10 / 仕様変更: なし — `SPEC.md` を変更ファイルに含まない（検索の結果を変えない） / 戻せない変更: なし — `index.bin` の形式・設定キー・識別子を変えない / 人の裁定: なし

## セルフレビュー

- リスク: 高（複数モジュール間のインターフェース〈`QueryPlan` → `PathCursor` → `score_one_entry`〉を変え、検索をまたぐ状態を持つ）
- plan-review: 独立レビュー1体（Step 2b の独立導出。成果物は `workspace/plan-review-path-parent.md`。委譲先は `workspace/` を 1 度 `ls` しようとして拒否され、中身は見ていない）
- エージェント数: 1（ほかに 3b の敵対的調査 1 体）
- 要対処: 2 件を反映（親がチェーンに無いときに最も深い祖先から書き足す・`path_store.rs` の doc を変更ファイルへ）。NFC の落とし穴は近道を ASCII のキーに限るので当たらない。digest の欠落は全件の差分テストへ置き換え済み
- 未検証: 速さの額（実装後に測る）
- check スキル: なし（関数の新設に伴う `/dry-check` と、カーソルの状態の設定・破棄の対に伴う `/symmetric-check` は、実装の差分に対して `/implement` で行う）
- 散文の全件列挙: 語 5 / 総件数 94 行 / ★未掲載 5（計画へ足した 2: `docs/architecture.md`・`snotra-core/CLAUDE.md`。残りの `index_tree.rs`・`query.rs`・`search.rs`・`tests/basic.rs` の該当行は近道の追加で偽にならない） / ☆行未掲載 0
