# 計画: issue #1635（パスクエリの親の照合状態をオートマトンの状態で持つ）

調査は `workspace/research.md`、敵対的調査は `workspace/adversarial-1635.txt`。基準 `origin/main` = `ab383cd6`。

## 目的と受け入れ条件

パスクエリの近道（`with_parent_match`）では、子を持つフォルダごとに、親のキーを `buf` へ組み立ててキー全体に `find` をかけていた。
これを、needle の照合オートマトン（KMP の DFA）の状態を段ごとに持ち回る形へ替える。照合のためには `buf` へ書かない。

- A1: 全モードで、キーを組み立てて `find` する経路と結果が一致する。確かめるのは次の 3 つ。
  - `search/tests/path.rs` の `path_boundary_*` がすべて緑。`BOUNDARY_QUERIES` に `c:\e`・`\a\e` を足した状態で確かめる（3b の E1 の回帰）
  - 新しい全数テストが緑。中身は、`PathStore` を経由して組んだ段の列で、オートマトンの縮約が `parent_match_state(親のキー, find, head)` と全数で一致すること
  - 長い needle のテストが緑。長い needle では近道を使わないが、そのときも参照と一致すること
- A2: `PathCursor::normalized` は、近道と交互に呼んでも `normalize_entry_key` とバイト一致する。確かめるのは次の 2 つ。
  - `path_store_cursor_matches_*` が緑
  - 新しい遅延書き込みのテストが緑
- A3: `measure_path_query_frame_cost_at_operating_point` で、0 件のクエリ（`\zzz-no-such-path\`）の p50 が縮む。判定: 4 構成すべてで、変更後の 2 巡の最大が、基準（2 ビルド × 2 巡）の最小を下回る
- A4: `c:\` の p50 が退行しない。判定: 4 構成のそれぞれで、変更後の 2 巡の最大が、基準の 2 ビルド × 2 巡の最大を超えない。#1631 の記録では、`c:\` はビルドの間で約 1 ms 揺れる。範囲の内側に入る差は「区別できない」として受け入れる

## 変更するファイル

- `snotra-core/src/search/path_store.rs`
  - 新規 `PathAutomaton`（`new`・`next`・`feed`・`parent_match`）
    - needle の KMP の DFA。行は `m`、列は 256、要素は `u16`
    - `m` が 0 または 1024 を超えるなら作らない
    - `feed` は段のバイトを流す。バイトは `/` → `\` に直し、ASCII 小文字化する。これは `push_segment` の ASCII の規則の写しで、一致は全数テストが守る
    - 非 ASCII のバイトに当たったら `Poison` にする
    - `Found` に届いた段、または `Found` を受け取った段でも、段のバイトに非 ASCII があれば `Poison` にする（E1）
    - 最後に流したバイトが `\` なら、その手前の状態と長さを `front` として持つ
  - 新規 `SegMatch`（`Poison` / `Found(u32)` / `Run { q, front_len }`）
  - `ChainSeg`
    - `state: Option<ParentMatch>` を `state: SegMatch` に替える
    - `len` は、`buf` に書いた段でだけ有効とする
  - `PathCursor`
    - `written` を足す
    - `load`・`load_root`・`truncate_to` はチェーン（段の index）だけを扱い、`buf` へ書かない
    - `append` を消す。代わりに新規 `materialize` が、`written` より深い段を `buf` へ書く
    - `normalized` は `load` → `materialize` の順に呼ぶ
  - `PathCursor::parent_match`
    - 今の検索の状態を持つ最も深い段から末尾まで、`PathAutomaton::feed` で流す。根は `table[aux].trim()` を状態 0 から流し、根でない段は `\` を 1 つ流してから名前と拡張子を流す
    - 結果を `PathAutomaton::parent_match` で縮約する。`Run{q, front_len}` は、`δ(q, '\\') == |h|+1` なら `Boundary(front_len - |h|)`、そうでなければ `Miss` になる
  - `BoundaryNeedle`: `finder` を `automaton: &PathAutomaton` に替える
  - `use` から `parent_match_state` と、使わなくなる `Finder` を外す
  - doc を直す: `//!`（「パスマッチの大半は…」の段）・`PathCursor`・`ChainSeg`・`BoundaryNeedle`・`with_parent_match`・`with_cursor`・`push_segment`（写しがあることを書く）
- `snotra-core/src/search/query_plan.rs`
  - `QueryPlan::path_automaton: Option<PathAutomaton>` を足す
  - `prepare_query_plan` は、`path_split` があるときだけこれを作る
  - `boundary_needle` は `automaton` を渡す。`path_automaton` が `None` なら `None` を返す
- `snotra-core/src/search/scoring.rs`
  - `parent_match_state` を `#[cfg(test)]` の参照実装にする。本体は変えない。指紋は `fn` から本体の閉じ括弧までを見るので変わらない（3b で実測済み）
  - `ParentMatch` の doc に 3 点を書く
    - 製品は、状態をオートマトンから縮約して得る
    - Lean が証明するのは参照実装である
    - 製品の経路と参照実装の一致は、新規の全数テストが守る
- `snotra-core/src/search/tests/path.rs`
  - `BOUNDARY_QUERIES` に `c:\e`・`\a\e` を足す
  - 新規テスト `path_boundary_automaton_matches_reference_exhaustively`（実装時に名前と照合の相手を替えた。
    `parent_match_state` と照らすには `PathCursor::parent_match` をテストのために公開する必要があり、
    `.claude/rules/rust.md` の可視性の規則に反する。そこで、既に `pub(super)` の `boundary_match` を通して、
    葉の位置をキーを組み立てて合成してから `find` する参照と照らす形にした。縮約の誤りは、葉の位置の誤りとして現れる）
    - 小さい字母（`a`・`b`・`B`・`/`、根には空白とドライブ直下の `c:\` 形）で、根と、名前・拡張子に分けた段（段数 1〜3）の木を張る
    - その木を `PathStore` に入れ、親ごとに次の 2 つを照らす
      - `PathCursor` がオートマトンで求めた縮約
      - `normalized_into` で組んだ親のキーに `parent_match_state(key, find, head)` をかけた値
    - needle（`\` を含むもの）の全組で照らす。`h` が自己重複するもの（`a\a\x` 形）を含める
    - 非 ASCII の段を、出現の直後の結合文字の形で混ぜる
    - 件数の下限を assert する
  - 新規テスト `path_cursor_materializes_lazily_between_shortcut_and_normalized`
    - 近道で深い段を積んだ後、巻き戻した後、索引を替えた後に、それぞれ `normalized` を呼ぶ
    - 結果が参照（`PathStore::normalized_into`）とバイト一致することを確かめる
  - 新規テスト `path_boundary_falls_back_when_needle_is_too_long_for_automaton`
    - 1024 バイトを超える needle では `boundary_needle()` が `None` を返すことを確かめる
    - そのときの検索結果が参照と一致することを確かめる
  - 既存 `path_boundary_matches_find_exhaustively` の doc を直す。参照実装を照らすテストであり、製品の経路との一致は新規テストが守る
- `formal/Snotra/Search/PathBoundary.lean`
  - 先頭の doc に 1 文足す。製品は状態を照合オートマトンから縮約して得ること、`parent_match_state` との一致は Rust の全数テスト（上の新規テスト名）が守ることを書く
  - `-- 対応:` の行と定理は変えない
- `docs/architecture.md`
  - 286 行（近道の表の行）: 親 1 件の費用を「O(親のキー長 × クエリ長)」から「O(その段の長さ)」へ直す
  - 293 行（組み立ての段落）: 近道では親のキーも組み立てないことを書く
- `snotra-core/CLAUDE.md`
  - 43 行（`with_parent_match` の段）: オートマトンと `parent_match_state` の一致を守るテストを足す
  - 写しの列挙は、書かずに、`path_store.rs` の doc を指す
- `docs/glossary.md`: 「照合オートマトン」を足す
- `PERFORMANCE.md`: 「採用: …（#1635）」の節を足す（同文書「この文書へ記録するときの規約」に従う）

## 実装の順序

1. 失敗するテストを先に書く。新規の全数テストと長い needle のテストは、`PathAutomaton` が無いのでコンパイルが落ちる（Red）。`BOUNDARY_QUERIES` の追加は、オートマトンを入れた後の回帰の検知器として先に入れる
2. `PathAutomaton`・`SegMatch` を入れ、全数テストを緑にする
3. `PathCursor` の `buf` とチェーンを分け、`parent_match` をオートマトンへ替える。`QueryPlan` と `BoundaryNeedle` も替える
4. 既存の `path_*` と新規テストを緑にし、カテゴリ別の検証を通す
5. 計測（A3・A4）を行い、`PERFORMANCE.md` に記録する
6. 文書を直す（doc・architecture・CLAUDE.md・glossary・Lean の doc）

## 不変条件と異常系

- I1: `written ≤ stack.len()`。`written > 0` なら `buf.len() == stack[written-1].len`。`buf` は先頭 `written` 段の正規化キーそのものである（A2 が検知する）
- I2: 段の `SegMatch` は `match_id == search_id` のときだけ有効。検索をまたいだ古い状態の整数を使わない（`path_boundary_state_expires_between_searches` が検知する）
- I3: 縮約は `parent_match_state(push_segment の規則で組んだキー, find, head)` と等しい（新規の全数テストが検知する）
- I4: キーのどこかに非 ASCII があれば、状態が `Found` でも近道を使わない（`BOUNDARY_QUERIES` の `c:\e`・`\a\e` と全数テストが検知する）
- I5: 索引の差し替え（世代の違い）では、`stack`・`buf`・`written` をまとめて捨てる（`path_store_cursor_discards_chain_across_stores` と新規の遅延書き込みテストが検知する）
- 異常系
  - needle が空、または 1024 バイトを超える: `path_automaton` が `None` になり、近道を使わず従来の経路へ戻る。結果は変わらない（新規の長い needle のテストが検知する）
  - 非 ASCII のキー: `Poison` になり、従来の経路へ戻る
  - needle が非 ASCII: DFA は 256 列で組めるので、近道を使う（キー側は ASCII だけを流す）
- 値の出所: `Option<ParentMatch>` の出所が、`parent_match_state` からオートマトンの縮約へ替わる。下流は `child_match` → `with_parent_match` → `score_one_entry` の近道の分岐である
  - この変更で初めて走る行: `path_automaton` が `None` のときに、`boundary_needle()` が `None` を返して従来の経路へ回る行
  - この行の検知器: 長い needle のテスト
  - 永続化する消費者は無い

## テスト方針と検証コマンド

- `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリから、当てはまるものをすべて実行する。Rust の fmt・clippy・test、governance、formal の指紋と `npm run formal:check` を含む
- 計測は `docs/build-commands.md` の `path_query_cost at_operating_point` の行のコマンドで行う
  - 基準（`origin/main`）を別の `target` で 2 ビルドする
  - 変更後と、順・逆の 2 巡で交互に走らせる
  - 前後で、実 `config.toml`・`index.bin`・`history.bin` のハッシュが変わらないことを確かめる
- 変異注入は `/implement`「3b. 委譲へ渡すもの」の委譲先が行う（主エージェントの作業項目にしない）。当てる変異の候補:
  - 縮約の `|h| + 1` を `|h|` にする
  - `feed` の `front` の巻き戻しを外す
  - `truncate_to` の `written` の更新を外す
  - `match_id` の比較を外す
  - `Found` の後の ASCII の確かめを外す（E1）
  - 3b で `path_` を全緑のまま生き残った 4 変異
    - 親の段の `/` → `\` を外す
    - 根の `trim` を外す
    - 親の段の拡張子を流さない
    - DFA 構築の restart 状態を 0 に固定する

## SPEC.md・関連文書の更新の要否

- `SPEC.md`: 更新しない。検索結果と挙動を変えない最適化で、A1 が同一性を守る
- 関連文書: 上の「変更するファイル」に挙げた `docs/architecture.md`・`snotra-core/CLAUDE.md`・`docs/glossary.md`・`PERFORMANCE.md`・Lean の doc

## 新しく導入する用語

- 「照合オートマトン」（原語 string-matching automaton）
  - (A): 文字列照合の分野の標準語で、今の分野と同じである
  - (B): 「文字列照合オートマトン」は、日本語のアルゴリズムの教科書・解説で使われている
  - 初出に「（KMP の DFA）」を添える
  - `path_store.rs` と `docs/architecture.md` に書くので、`docs/glossary.md` に足す

## 作業項目

### フェーズ 1: テスト（Red）

- [x] `BOUNDARY_QUERIES` に `c:\e`・`\a\e` を足す
- [x] `path_boundary_automaton_matches_reference_exhaustively` を書く（Red: 長い needle のテストだけが現行の実装で落ちた。他の 2 本と回帰の 2 クエリは現行の実装が満たす性質で、効き目は変異注入で測る）
- [x] `path_cursor_materializes_lazily_between_shortcut_and_normalized` を書く
- [x] `path_boundary_falls_back_when_needle_is_too_long_for_automaton` を書く

### フェーズ 2: 実装（Green）

- [x] `PathAutomaton`・`SegMatch` を `path_store.rs` に入れる
- [x] `PathCursor` の `buf` とチェーンを分け、`materialize` を入れる
- [x] `PathCursor::parent_match` をオートマトンへ替え、`BoundaryNeedle` と `QueryPlan` を替える
- [x] `parent_match_state` を `#[cfg(test)]` にする
- [x] 検証チェックリストを通す
  - ラウンド 1（アンカー `2632d5ad`）: verify:tree A,E,F,G green。委譲のレビュー: High 1（M8 の検知漏れ・fixture に親のファイルが無い）・Medium 1（消えた `append` を指す doc）・Low 2（長い needle の境界が未固定・`u16` の上限）・⚠️ 2（`Poison` の doc の厳密さ＝挙動を変えないので残す、訳語「縮める」＝「導く」へ替えた）。変異 14 本で赤 10・生き残り 4（M5a・M11 は結果を変えない、M8・M10' は検知器の穴）。直した 5 件はすべて採り、M8・M10' が赤になることを主ツリーで測った（内容ハッシュで巻き戻しを照合）。実地の確かめ: 該当なし（手順・ツールの挙動を述べる差分ではない）。check スキル: /symmetric-check（`materialize` ↔ `truncate_to`・`clear`・`load_root`、`ChainSeg::new` ↔ `parent_match` の書き込み、すべて対あり）・/dry-check（`feed` の `/`→`\`・小文字化と根の `trim` は意図した写しで、所在を doc に書いた。新たな重複なし）
  - ラウンド 2（アンカー `28556dad`）: verify:tree A,E,F,G green。委譲: 前ラウンドの 5 件はすべて解消。変異 14 本と追加 3 本（M8b・M10''・Mu16）を当て直し、赤 15・生き残り 2（M5a・M11 は結果を変えない）。新しい指摘は Low ⚠️ 2。①`snotra-core/CLAUDE.md` が写しの所在として `push_segment` の doc だけを指すので、根の `trim` の写しにたどり着けない（読み手の行動を変える）→ `push_segment` の doc に所在を足して直した。②fixture のコメントの「型は」の厳密さ（言い回しだけ）→ 直さない。実地の確かめ: 該当なし
  - ラウンド 3（アンカー `2a570d00`）: verify:tree A,E,F,G green（12 コマンドすべて exit 0・warnings なし）。委譲: ⚠️ 1 は解消。新しい指摘は Low 1（「両方」の言い回し）→ 挙動を変えないので直さない。⚠️（private な intra-doc link の着地）→ `cargo doc --document-private-items` が緑。変異注入: 該当なし（差分は `///` と plan.md だけ）。実地の確かめ: 該当なし。軸の違うレビュー: 該当なし（(1) 退けた所見は挙動を変えないものだけ (2) 安全機構・回復機構を足していない (3) 規範・ADR の前提を反転させていない）

### フェーズ 3: 計測と文書

- [x] A3・A4 を測り、`PERFORMANCE.md` に記録する（`0975a15b` 対 `ab383cd6` の 2 ビルド・8 本。0 件 5.60〜5.78 対 6.21〜6.41 ms、`c:\` 14.07〜15.06 対 15.69〜16.47 ms。4 構成すべてで A3・A4 を満たした）
- [x] doc・`docs/architecture.md`・`snotra-core/CLAUDE.md`・`docs/glossary.md`・Lean の doc を直す
- [x] 試作の足場を撤去する（`proto1635` と、計測用の基準 `base1635` を `git worktree remove` で消した。`git worktree list` に残らない）
  - `git worktree remove` で、scratchpad の `proto1635` を消す
  - `git worktree list` に試作が残らないことを確かめる
  - 実装は試作を写さず、この計画から書く。試作の差分は参考として読むだけにする

## 未確定（実装前に潰す）

- [x] 試作が勝つか — E1 を直した試作を、基準 2 ビルドと交互に測った。8 本の巡（`research.md`「計測結果（E1 を直した試作）」）で A3・A4 を満たした。
  - 0 件のクエリ: 試作 5.55〜6.04 ms、基準 6.21〜6.72 ms
  - `c:\`: 試作 13.89〜15.12 ms、基準 15.70〜17.58 ms
  - 先の 6 本の巡は揺れが大きく、2 構成で最大 65 µs 届かなかった。その巡では基準そのものが 0.5〜1 ms 高く出ていた。両方の巡を `PERFORMANCE.md` に記録する。
  - 判定: 実装する（クローズへの書き換えは行わない）
- [x] （裁定）「合わせて検討」の 1 ビット（1 段が ASCII で区切りを含まないかの判定・約 0.9 ms）を今回の範囲に入れるか — `AskUserQuestion` で問うた。
  候補は 3 つだった。(1) 今回は入れず、別 issue にする。(2) 読み込みのときに求める。(3) 列ファイルに載せる。
  回答は「別 issue にする」。#1647 を立てた。今回の範囲から外し、`boundary_match` の判定は変えない

## 承認

- [x] 承認済み — 2026-12-11 / 問い: "workspace/plan.md の計画で、実装へ進めてよろしいですか。人の承認が要る理由は、上の裁定が計画に含まれることです。仕様変更も、戻せない変更もありません。" / 回答: "承認して実装へ進む"

## セルフレビュー

- リスク: 通常
  - 永続形式・設定キー・公開 API・UI の状態遷移を変えない
  - スレッドローカルのカーソルの置き方は変えない（worker・channel・共有状態は変えない）
  - 変えるインターフェース（`BoundaryNeedle`・`QueryPlan`）は、どちらも `search` モジュールの中の `pub(super)` である
  - ガバナンス文書は変えない
  - 裁定で (3) を選んだ場合は、永続形式の変更になり高リスクへ変わる。そのときは計画を書き直し、`/persistence-check` と `/plan-review` を実行する
- plan-review: 該当なし（通常リスク）
- エージェント数: 1（3b の敵対的調査）
- 要対処: 5 件を反映した
  - 3b の E1（`Found` の後の非 ASCII）
  - 3b の E2（オートマトンを通る全数テスト・生き残った 4 変異）
  - ⚠️1（Lean と製品の経路の断絶を、テストと doc でつなぐ）
  - ⚠️4（needle の上限）
  - 値の出所（長い needle で従来の経路へ回る行に検知器を置く）
- 自己照合（「5a. check スキルによる計画検証」の 5 項目）
  - issue の要件と作業項目の対応: オートマトン・キーを組み立てない・`ParentMatch` の縮約・Lean・非 ASCII・状態の形・先に測る、のすべてに作業項目か未確定項目がある。1 ビットは裁定に回した
  - 境界条件: `h` が空・`t` が空・`h` の自己重複・`\` で終わるキー・空の段・`/` を含む段・根の空白・非 ASCII（`Found` の後を含む）・長い needle・検索の失効・索引の差し替え。それぞれに A1・A2 のテストがある
  - 正常／失敗／破棄の経路: `SegMatch` は正常が `Run`/`Found`、失敗が `Poison` から従来の経路へ、破棄が `match_id` と世代である。`written` は `materialize` で増え、`truncate_to`・`load_root`・世代で減るか 0 に戻る
  - より単純な形: キーを組み立てたまま照合だけを替える形は、内訳の `load` の大半を残す。試作では、`buf` へ書かないことが `c:\` の縮みに効いたと読める
  - 不変条件の検知: I1〜I5 にそれぞれ検知器がある
- 未検証
  - 非 ASCII の段を含む木で、近道と `normalized` を乱順に交互に呼ぶ形は試していない（3b は fixture の 3 順序だけ）。新規の遅延書き込みテストで、非 ASCII の段を含む fixture を使う
- check スキル: `/dry-check`（新規の `PathAutomaton::feed`・`materialize`）
  - [維持] `feed` のバイトの直し方（`/` → `\`・ASCII 小文字化）と根の `trim` は、`push_segment`（`path_store.rs`）・`PathStore::push_own_segment` の写しである。`buf` へ書かずに流すことが目的なので、共有関数にできない。一致は全数テストが `normalized_into` を通して守る
  - [維持] `materialize` の段の書き方は、消す `append` と `load_root` の書き方を 1 か所にまとめたものである
  - `/symmetric-check`: `buf` の書き足し（`materialize`）と巻き戻し（`truncate_to`）の対を、I1 と遅延書き込みテストで扱う
  - `/race-check` は計画段階では実行しない
- 散文の全件列挙: 該当なし（通常リスク）
