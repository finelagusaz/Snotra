# 計画: issue #1647 — パスクエリの近道で、1 段が ASCII で区切りを含まないかの判定を構築時の 1 ビットにする

## 目的と受け入れ条件

`PathCursor::boundary_match` の葉ごとのバイト走査（`plain`）を、`PathStore` が構築時に全件ぶん求めて持つビット列の参照に置き換える。
置き方は「読み込み時に求める」を採る（永続形式を変えない。比較と理由は `workspace/research.md`「案の比較」）。
あわせて、近道で `name`・`ext` を読むのを `ParentMatch::Boundary` のときだけにする（`Found`・`Miss` では `child_match` が読まない）。

受け入れ条件:

1. ビット列の値が、すべてのエントリで「根でなく、名前と拡張子がどちらも ASCII で `\` も `/` も含まない」と一致する。
   fixture は、非 ASCII の名前・非 ASCII の拡張子・区切り入りの名前（`with_name_for_test`）・PATH の根を足した後の末尾・64 件の語境界を含む
2. `boundary_match` の返り値が、置き換え前と全入力で一致する（既存の `path_boundary_*` がすべて通る。実 `index.bin` がある開発機では
   `path_boundary_shortcut_matches_reference_over_real_index` も通る）
3. `measure_path_query_frame_cost_at_operating_point` で、0 件のクエリ（`\zzz-no-such-path\`）の p50 が、基準 2 ビルドの揺れを超えて縮む
4. `measure_real_index_footprint` のロードの壁時計の伸びを測り、`PERFORMANCE.md` に記録する。常駐の増分（約 0.2 MiB）が内訳に
   `PathStore` の行として帰属する（未帰属に入らない）

## 変更するファイル

- `snotra-core/src/search/path_store.rs`
  - `PathStore` にフィールド `plain_segments: Bits` を足す（doc: 何を表すか・長さは `entries` と常に等しい・構築時にだけ決まる）
  - 導出関数 `plain_segment_bits(entries, names, table) -> Bits` を新設する（拡張子は `table` の添字ごとに 1 度だけ判定し、名前は
    rayon で 64 件ずつの語に並列）。判定述語 `segment_is_plain(&[u8]) -> bool` はこの 1 か所に置く
  - `PathStore::adopt`・`PathStore::from_parts` から `plain_segment_bits` を呼ぶ。`PathStore::extend_with_roots` は根を足すたびに `false` を足す
  - `PathCursor::boundary_match`: バイト走査をビットの参照へ置き換える。`name`・`ext` は `ParentMatch::Boundary` のときだけ引き、
    それ以外では空のスライスを `child_match` へ渡す（`child_match` は `Found`・`Miss` の腕で `name`・`ext` を読まない）。
    `Found`・`Miss` の結果を `boundary_match` 側で書き写さない（`child_match` の腕の写しになり、Lean のモデルが写した関数の外に判定が出る）
  - `#[cfg(test)] pub(super) fn plain_segment_at(&self, i: usize) -> bool` — テストがビットを直に読む口（`search/tests/path.rs` は
    `path_store` の子ではなく、根のビットは `boundary_match` の返り値に現れないため）
  - `PathStore::footprint_rows`: `plain_segments` の行（末尾の語の確保量）を足す
  - `PathStore::shrink_to_fit`: `plain_segments` も縮める（`Bits::shrink_to_fit` を呼ぶ）
  - `with_parent_match` の doc: 条件の述べ方は変えず、判定が構築時のビットであることを `plain_segments` で名指す
- `snotra-core/src/str_arena.rs`
  - `Bits` に、所有の語から組む口 `from_words(words: Vec<u64>, len: usize)` を足す（`pub(crate)`）。`push` を `pub(crate)` にする。
    `shrink_to_fit` を `pub(crate)` にする
- `snotra-core/src/search/scoring.rs`
  - `child_match` の doc の「呼び出し側が確かめる」を、確かめる所在（`PathStore` の `plain_segments`）で名指し、
    「`Found`・`Miss` では `name`・`ext` を読まない」を呼び出し側が頼る契約として書く。**本体（字句）は変えない**——
    `formal/Snotra/Search/PathBoundary.lean` の `-- 対応:` が `child_match` の指紋を持つ（指紋はコメントを数えないので、doc だけなら変わらない）
- `snotra-core/src/search/tests/path.rs`
  - 新規テスト `plain_segment_bits_match_byte_scan`（受け入れ条件 1。参照のバイト走査はテストの中に置く）
- `PERFORMANCE.md`
  - 節「採用: パスクエリの近道で、1 段が ASCII で区切りを含まないかを構築時の 1 ビットで判定する（#1647・<日付>計測・HAL9000）」を足す。
    #1635 の節の「測っていないもの」にある #1647 の行は、歴史の記述として真なので残す

## 実装の順序

1. `Bits` の口を足す
2. `PathStore` に `plain_segments` と読み口 `plain_segment_at` を足し、構築口ではまず全件 `false` で埋める仮実装にする。
   `plain_segment_bits_match_byte_scan` を書き、仮実装で赤になることを見る（Red）
3. `plain_segment_bits` と `segment_is_plain` を実装し、`adopt`・`from_parts`・`extend_with_roots` から使う（Green）。`footprint_rows`・`shrink_to_fit` を直す
4. `boundary_match` を置き換える
5. doc を直す
6. 計測して `PERFORMANCE.md` に記録する

## 不変条件と異常系

- **ビット列の長さは `entries` と常に等しい。** `Bits::get` は範囲外で release では黙って `false` を返しうる。`false` は「近道を使わない」
  側で結果は変わらないが、`debug_assert` で長さを確かめる（`adopt`・`from_parts`・`extend_with_roots` の末尾）
- **ビットが偽陽性を出してはならない**（区切り入りの段で近道を使うと、一致の位置が変わる）。偽陰性は速さだけが落ちる。
  受け入れ条件 1 のテストが両向きを見る
- 根のビットは `false`（`boundary_match` は根を先に `None` で返すので、値は使われない。`extend_with_roots` が足すのはすべて根）
- 製品の cache-miss 経路では `adopt` と `from_parts` の両方で求める（`adopt` の索引は `into_column_file_form` で組み直される）。
  `adopt` は `cfg(test)` の fixture も通るので、導出を 1 か所に置いて両方から呼ぶ形を保つ。重複は背景で走査を待つ経路の名前 1 パスである
- `PathStore::generation`: ビットは構築時にだけ決まり、構築後に書き換える口は `extend_with_roots` だけ（既に世代を進めている）
- 永続形式・`INDEX_CACHE_VERSION`・`colfile` は変えない

## テスト方針と検証コマンド

- 単体: `cargo test -p snotra-core --lib path_` と `plain_segment_bits_match_byte_scan`
- 形式: `npm run governance:check`（G-formal-links が `child_match` の指紋を照合する。本体を変えないので緑のままのはず。赤なら `formal/CLAUDE.md`「指紋が赤になったら」）
- 変異（`/implement`「3b. 委譲へ渡すもの」の委譲先が行う）: ビットが拡張子を無視する／区切りを見ない／ASCII を見ない／`extend_with_roots` で
  `true` を足す、の各変異が `plain_segment_bits_match_byte_scan` か `path_boundary_*` で赤になること
- 計測: `docs/build-commands.md` の `path_query_cost at_operating_point` と `memory_footprint` の行。基準（`origin/main`）2 ビルドと変更後を、
  別の worktree・別の `CARGO_TARGET_DIR` で、A N B N B N A N の順に 8 本ずつ。実 `config.toml`・`index.bin`・`history.bin` の md5 を前後で比べる。
  **計測中は委譲先やサブエージェントに cargo を走らせない**（計画の段の spike 計測は、敵対的調査の枠の読み作業と並走していた）
- 変更後の検証: `docs/build-commands.md`「変更後の検証チェックリスト」の当てはまるカテゴリ

## SPEC.md・関連文書の更新

- `SPEC.md`: 不要（挙動を変えない）
- `snotra-core/CLAUDE.md`: 不要（ファイルを足さない。「`normalize_entry_key` の冪等性契約」の近道の記述は判定の所在を述べていない）
- `PERFORMANCE.md`: 上記

## 作業項目

### Phase 1: ビット列

- [x] `Bits::from_words` を足し、`push`・`shrink_to_fit` を `pub(crate)` にする
- [x] `plain_segments`・`plain_segment_at` を仮実装（全件 `false`）で足し、`plain_segment_bits_match_byte_scan` が赤になることを見る（仮実装で `build: "C:\\a"` のビットが違う、の assert で赤になった）
- [x] `segment_is_plain`・`plain_segment_bits` を足し、`adopt`・`from_parts`・`extend_with_roots` から使い、テストを緑にする
- [x] `footprint_rows`・`shrink_to_fit` に `plain_segments` を足す

### Phase 2: 近道の置き換え

- [x] `boundary_match` をビットの参照へ置き換え、`name`・`ext` を `Boundary` のときだけ引く（それ以外は空のスライスを `child_match` へ渡す）
- [x] `with_parent_match`・`child_match` の doc を直す（`child_match` の本体は変えない）
- [x] `cargo test -p snotra-core` と `npm run governance:check` を通す

### Phase 3: 計測と記録

- [x] 基準 2 ビルドと変更後で、`measure_path_query_frame_cost_at_operating_point` と `measure_real_index_footprint` を交互に 8 本ずつ測る
- [x] `PERFORMANCE.md` に節を足す
- [x] 計測の足場（基準の worktree・`CARGO_TARGET_DIR`）を撤去する。worktree の場所は `git worktree list` で引き（計画の段で作った基準の worktree も
  `origin/main` の detached として載っている）、`git worktree remove` で消す。その隣の `tA`・`tB`・`tN`（target）も消す。
  spike のローカルブランチ `spike/path-plain-bit-1647` を消す（`git branch -D`）

### 検証のラウンド

- [x] ラウンド 1 — アンカー `95901f6b` / verify:tree green（A・E・F） / 委譲レビュー: Critical・High・Medium 0、Low 5、⚠️ 4 / 変異 16 本中 生存 3
  （f 根を除かない・o 拡張子の区切りを見ない・m は契約どおりの生存） / 実地の確かめ: `measure_real_index_footprint` を release で打ち、記録と一致。
  直したもの 3（Low-1: 根の除外を観測できる根を fixture に足す、Low-4: テストの doc から経路の数を外す、⚠️-1: 「唯一の」を落とす）。
  残したもの: Low-2（拡張子の区切り。製品の走査は作らず、測るにはテスト用の口が要る）・Low-3（長さの一致は `Bits::from_words` の
  `debug_assert` が見る）・Low-5・⚠️-2〜4（挙動を変えない）

- [x] ラウンド 2 — アンカー `0a7b11fb` / verify:tree green（A・E・F） / 委譲レビュー: Medium 1（ラウンド 1 の Low-1 の対処が効いていなかった。
  足した根は `extend_with_roots` の `push(false)` を通り、`plain_segment_bits` の根の除外を通らない。変異 f は生存）、Low-4・⚠️-1 は解消 /
  実地の確かめ: 該当なし（コメント・fixture・記録だけ）。直したもの 1（`build` を通る根 `tool` を fixture に置く。委譲先がプローブで、変異 f が
  assert で赤になることを測った）

- [x] ラウンド 3 — アンカー `8a369fd8` / verify:tree green（A・E・F、11 コマンドすべて exit 0、warnings なし） / 委譲レビュー: 0 件（Medium-1 は解消。
  変異 f は assert で赤） / 実地の確かめ: 該当なし（fixture だけ）

- [x] 軸の違うレビュー — 立った条件: (1)（ラウンド 1 の Low-2 を主の判断で退けた） / 対象 `perf/path-plain-bit`（`8a369fd8`）に `/code-review high` を 1 回 /
  4 件（nit 4）、直したもの 0、残したもの 4（どれも挙動を変えない）: テストの読み口 `plain_segment_at` が可視性を広げる（`plain_segment_bits` を
  直に試す形へ寄せる余地）・拡張子の区切りを見ない変異 o を捕まえる fixture が無い（製品の走査は作らず、`from_parts` へ壊れた `table` を渡す口が要る）・
  `adopt` のコメントが呼び出しの経路を述べる・`child_match` の doc が呼び手を名指す

## 未確定（実装前に潰す）

- [x] 0 件のパスクエリの p50 が縮むか — spike を基準 2 ビルドと交互に 8 本測った。基準 6,192〜7,576 µs → spike 4,713〜5,762 µs で、4 構成すべてで
  spike の最大が基準の最小を下回った（`workspace/research.md`「計測」）。読み込み時に求める案で実装する
- [x] ロードの壁時計の伸びが #1634 の前例（数 ms・揺れの幅）の内側か — 同じ 8 本で、基準 15〜16 ms → spike 17 ms（各 1 標本）。伸びは 1〜2 ms で前例の内側。
  列ファイル案（戻せない変更・#1640 の経路の新設が要る）は採らない

## 承認

- [x] 自己承認 — 2026-12-12 / 仕様変更: なし — `SPEC.md` を変更ファイルに含まない（照合の結果を変えない最適化） / 戻せない変更: なし — 永続形式・`INDEX_CACHE_VERSION`・列ファイルを変えない（ビットは読み込み時に求め、ディスクに持たない） / 人の裁定: なし

## セルフレビュー

- リスク: 通常（永続形式・状態遷移・並行処理・ガバナンス文書・モジュール間インターフェースのどれも変えない。`Bits` の口を 1 つ足すのは crate 内）
- plan-review: 該当なし（通常リスク）
- エージェント数: 0（3b の敵対的調査の 1 体は別に数える）
- 要対処: 0 件（3b の所見 3 件と ⚠️ 2 件は計画へ反映済み・`workspace/research.md`「敵対的調査（3b）の所見と採否」）
- 未検証: なし（効果とロードの費用は spike で測った）
- check スキル: /dry-check（新設の `segment_is_plain`・`plain_segment_bits`・`Bits::from_words`）。同じ述語の手書きは `boundary_match` の `plain` だけで、
  置き換えで消える。`query::contains_path_sep` は `¥` も区切りに数えるクエリ側の述語で、ASCII の段では同じ値になるが、走査が 3 回になるので
  使わない（ロードに乗る費用のため）。`PathAutomaton::feed` の `/` → `\` は正規化キーの規則の写しで、別の概念である
- 散文の全件列挙: 該当なし（通常リスク）
- `formal/` のトリガー: `formal/Snotra/Search/PathBoundary.lean` の `-- 対応:` が `child_match` を名指す。本体を変えず doc だけを直すので指紋は変わらない
  見込みで、`governance:check` で確かめる。`boundary_match` に `Found`・`Miss` の判定を書き写さない形にしたのはこのため（判定を Lean のモデルが写した関数の内側に残す）
- 承認の当て直し: 上の修正（`boundary_match` の形・テストの読み口・順序・計測の条件）の後に 3 基準を当て直した。どれも立たない
- 5a の照合: issue の要件（ビットへの置き換え・全件一致・p50 の縮み・ロードの伸びの計測）はすべて作業項目に対応する。境界条件（非 ASCII の名前と拡張子・区切り入りの名前・根・
  PATH の末尾・64 件の語境界）は受け入れ条件 1 のテストが持つ。新しい状態（ビット列）は 3 つの構築口で作られ、`PathStore` と一緒に捨てられる。
  より単純な既存パターン: `any_name_has_path_sep` と同じ「ディスクに持たず読み込み時に測る」を使う。壊してはならない不変条件（ビットが偽陽性を出さない・
  長さが `entries` と等しい）は、テストと `debug_assert` が見る
