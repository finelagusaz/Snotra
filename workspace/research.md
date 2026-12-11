# 調査: issue #1635（パスクエリの親の照合状態をオートマトンの状態で持つ）

基準: `origin/main` = `ab383cd6`。ブランチ `perf/path-parent-match-automaton`。

## issue の要約

- #1631 の近道（`with_parent_match`）で、0 件のパスクエリ（約 7.6 ms）の内訳のうち大きいのは、
  親をチェーンに載せる `PathCursor::load`（約 3.0 ms）と、親のキー全体への `find`（約 1.4 ms）。
  1 段が ASCII で区切りを含まないかの判定（約 0.9 ms）がそれに続く。
- 案: 親の照合状態を、needle の KMP 型オートマトンの状態で持つ。子の段の状態は、親の状態に自分の 1 段の
  バイトだけを流して求める。照合のために親のキーを組み立てない。
- 合わせて検討: 1 段の判定（0.9 ms）を、構築時に求めた 1 ビットで置き換える（列ファイルに載せるなら永続形式の変更）。
- 確かめること: Lean の `child_find_eq` の扱い／非 ASCII の段／状態の大きさと `ChainSeg` に置く形／
  オートマトンが `memchr` の `find` より遅くならないか（**先に最小の実装で測る**）。
- 受け入れ条件: 全モードで参照経路と結果が一致する（`path_boundary_*` と同じ網羅）／
  `measure_path_query_frame_cost_at_operating_point` で 0 件のクエリの p50 が縮む／`c:\` が退行しない。

## 関連するファイル・シンボル（grep で実在を確認済み）

- `snotra-core/src/search/path_store.rs`
  - `PathCursor`（`buf`・`stack: Vec<ChainSeg>`・`generation`）、`ChainSeg`（`index`・`len`・`match_id`・`state: Option<ParentMatch>`）
  - `PathCursor::{normalized, load, load_root, position, truncate_to, append, boundary_match, parent_match}`
  - `BoundaryNeedle`（`search_id`・`finder`・`head`・`tail`）、`with_parent_match`、`with_cursor`、`CURSOR`（thread_local）
  - `push_segment`（ASCII は `/` → `\`、非 ASCII は `to_lowercase` で長さが変わりうる）、`PathStore::push_own_segment`（根は `table[aux].trim()`）
- `snotra-core/src/index_tree.rs`: `push_separator`（`buf` が `\` で終わっていなければ `\` を足す）、`walk_to_root`、`NO_PARENT`
- `snotra-core/src/search/scoring.rs`: `ParentMatch`（Found / Boundary / Miss）、`parent_match_state(key, found, head)`、`child_match`、
  `score_one_entry` の近道の呼び出し（`plan.boundary_needle()` → `with_parent_match`）
- `snotra-core/src/search/query_plan.rs`: `QueryPlan::{path_query, path_finder, path_split}`、`PathSplit`（`last_sep`・`search_id`）、
  `boundary_needle()`、`prepare_query_plan`（`path_query` は `normalize_entry_key` + `compose_for_path_match`）
- テスト: `search/tests/path.rs` の `path_boundary_matches_find_exhaustively`・`path_boundary_shortcut_matches_reference_over_fixture`・
  `path_boundary_state_expires_between_searches`・`path_boundary_falls_back_on_segments_with_separators`・
  `path_boundary_search_matches_reference_in_every_mode`・`path_boundary_match_receives_history_boost`・
  `path_boundary_shortcut_matches_reference_over_real_index`（実 index が無ければスキップ）、`path_store_cursor_matches_*`
- `search/scoring/tests.rs`: `render_cases` が `parent_match_state` と `child_match` から `formal/model-cases.txt` の
  `path_boundary` 行（2,618 行）を作り、`formal_model_cases_match_current_functions` が照合する
- 計測: `snotra-core/tests/path_query_cost.rs` の `measure_path_query_frame_cost_at_operating_point`（コマンドは `docs/build-commands.md` 276 行）
- 形式: `formal/Snotra/Search/PathBoundary.lean`（`-- 対応:` が `parent_match_state`・`child_match`・`push_separator` を指紋で名指す）、
  `formal/CheckModels.lean` の `path_boundary` 行、`formal/CheckAxioms.lean` の `child_find_eq`
- 指紋: `scripts/governance/checks/G-formal-links.mjs` の `rustFnFingerprint` は `fn <名前>` から本体の閉じ括弧までの字句を見る
  （**関数の前の属性〈`#[cfg(test)]` など〉は指紋に入らない**）
- 文書: `PERFORMANCE.md`「採用: パスクエリの照合を親の照合状態から決める（#1631）」、`docs/architecture.md` 286・293 行、
  `docs/glossary.md`「親の照合状態」、`snotra-core/CLAUDE.md` 43 行、`path_store.rs` の `//!` と `PathCursor` の doc

## 現状の仕組み（#1631）

- 葉 `i` について: 根でない・名前と拡張子が ASCII で `\` `/` を含まない → `parent_match(親)` → `child_match(state, name, ext, tail)`。
- `parent_match`: `load(親)` で親のキーを `buf` に組み立て、`match_id != search_id` なら `parent_match_state(key, finder.find(key), head)`
  （`key.is_ascii()` でなければ `None`）。状態は兄弟で共有される。
- 子を持つフォルダごとにキー全体（平均 6 段ぶん）へ `find` をかけている。`load` は親を 1 段書き足す（コピー + 小文字化）。

## 設計（オートマトンの状態）

needle `n`（`path_query` のバイト列・長さ `m`・最後の `\` の位置 `|h|`）の KMP の DFA を、検索 1 回に 1 度作る
（`QueryPlan` に持たせる。行 `m`・列 256・`u16`）。

- 段の状態 `SegMatch`: `Poison`（キーが ASCII でない）／`Found(pos)`（キーが needle を含む・最初の出現）／
  `Run { q, front_len }`（含まない。`q` は `front(K)`〈末尾の `\` を 1 つ除いたキー〉を流した状態、`front_len` はその長さ）。
- 根: `table[aux].trim()` の各バイトを（`/` → `\`・ASCII 小文字化して）状態 0 から流す。非根: 親の `Run` に
  `\` を 1 つ流し、続けて名前と拡張子のバイトを流す（`front(K) ++ \ ++ s` = `join(K, s)`。`push_separator` の規則と一致）。
  最後に流したバイトが `\` なら、そのバイトの前の状態と長さを `front` として持つ（空の 1 段・`\` で終わる 1 段・ドライブ直下の根）。
  ASCII でないバイトで `Poison`。`q == m` に届いたら `Found(off - m)`。ただし、`Found` に届いた段と、`Found` を受け取った子の段も、
  段のバイトが ASCII でなければ `Poison` にする（出現の直後の結合文字が合成で一致を消すため・3b の E1）。
- `ParentMatch` への縮約: `Poison` → `None`、`Found(p)` → `Found(p)`、`Run{q, front_len}` → `δ(q, '\\') == |h| + 1` なら
  `Boundary(front_len - |h|)`、そうでなければ `Miss`。
  - 根拠: KMP の DFA では `δ(q, c) = 1 + max{ j : n[..j] が front(K) の接尾辞 かつ n[j] = c }`（無ければ 0 か先頭一致）。
    `n` の `\` の位置はすべて `|h|` 以下で最大が `|h|` なので、`δ(q, '\\') = |h|+1` ⇔ `h` が `front(K)` の接尾辞。
    「状態が `|h|` に等しい」ではなく「境界の連鎖に `|h|` を含む」を、`\` の遷移 1 回で判定している（`h` が自己重複する needle でも成り立つ）。
  - `t` が空（needle が `\` で終わる）で `K` が `\` で終わらない場合、`δ = m` は境界での一致で `Boundary` になる（`parent_match_state` と同じ）。
    `K` が `\` で終わる場合、その `\` は流してあるので `Found` が先に立つ。
- 葉は今の `child_match`（`t` の前置比較）のまま。葉のバイトは流さない（流すと葉 1 件ごとの仕事が増える）。
- 状態は `search_id` で持ち主を見分ける（今と同じ）。親の段が古ければ、今の検索の状態を持つ最も深い祖先から末尾まで流し直す。
- **`buf` とチェーンを分ける**: `load` はチェーン（段の index）だけを積み、`buf` には書かない。`normalized()` が、
  `written`（`buf` に書いてある段の数）より深い段を書き足す。`truncate_to` は `written` を超える段を捨てるときだけ `buf` を巻き戻す。
  不変条件: `written ≤ stack.len()`、`written > 0` なら `buf.len() == stack[written-1].len`。
- 非 ASCII: 今と同じく近道を使わない（`Poison`）。合成（NFC）は `\` をまたがない（`\` は starter で、どの文字とも合成しない）ので段ごとに
  合成して流す案は成り立ちうるが、位置を合成後のバイト列で数えるため長さの持ち方が変わる。今回は範囲外にする。
- needle が非 ASCII でも DFA は 256 列で作るので組める（キー側は ASCII だけ流す）。

## 試作（計画の前提の測定）

- 別 worktree（scratchpad の `proto1635`・`origin/main` から detached）に上の設計を最小で実装した。`parent_match_state` の呼び出しを
  外し、`BoundaryNeedle.finder` を `automaton` に替えた。
- `cargo test -p snotra-core --lib path_` が 102 件すべて通った（実 `index.bin` での `path_boundary_shortcut_matches_reference_over_real_index`・
  `path_store_cursor_matches_normalize_entry_key_over_real_index` を含む・HAL9000）。
- 測定は「計測結果」へ書く（基準 2 ビルド × 2 巡・試作 2 巡）。

## 計測結果

条件: 2026-12-11 / HAL9000 / release / 基準 `ab383cd6`（`origin/main`）を別 `target` で 2 ビルド（A・B）/ 試作 P /
実 `%APPDATA%\Snotra` を直読（実 config: Substring・migemo 有効・`include_path_env = true`・`result_limit = 200`・履歴 global 21 件）/
ツリー 1,696,676 件（PATH マージで +262 件）/ `measure_path_query_frame_cost_at_operating_point`（ウォームアップ 2・100 標本）/
順 A1 B1 P1 → 逆 P2 B2 A2。実 `config.toml`・`index.bin`・`history.bin` の md5 は前後で一致した。生の出力は scratchpad の `bench/`。

| クエリ（p50・ms） | 構成 | 基準（A1 B1 B2 A2） | 試作（P1 P2） |
|---|---|---|---|
| `\zzz-no-such-path\` | マージあり・Substring | 6.69 6.66 6.91 6.73 | 5.81 6.29 |
| | マージあり・Fuzzy | 6.58 7.17 7.48 6.65 | 5.74 5.80 |
| | マージなし・Substring | 6.62 6.55 6.56 6.52 | 5.81 5.71 |
| | マージなし・Fuzzy | 6.66 6.47 7.14 6.48 | 5.79 5.79 |
| `c:\` | マージあり・Substring | 17.58 17.29 17.91 17.72 | 14.80 14.68 |
| | マージあり・Fuzzy | 17.26 17.97 16.83 17.65 | 14.81 15.33 |
| | マージなし・Substring | 16.94 16.83 17.36 16.86 | 14.68 14.74 |
| | マージなし・Fuzzy | 17.09 17.02 18.82 17.10 | 14.97 15.10 |

- 0 件のクエリは、4 構成すべてで試作の最大が基準の最小を下回った（約 0.7〜1.0 ms・約 12% 縮む）。
- `c:\` は約 2〜2.5 ms 縮んだ。全件が近道で一致する行で、親の段を `buf` に書かなくなった分と読める（内訳は分けていない）。
- `\program files\`・`\bin\`・`/bin/` も同じ向き（約 0.7〜0.9 ms）。B2 は全体に揺れが大きい巡だった（p90 以上が他より高い）。
- issue の見込み（3.0 ms + 1.4 ms の大半）より小さい。`load` のうち `buf` の書き込みでない部分（`position` の走査・`walk_to_root`・名前の読み）と、
  オートマトンに流す費用が残るため。

## 計測結果（E1 を直した試作）

E1 を直し、needle の上限（1024 バイト）を入れた試作を、同じ条件で測り直した。

- 1 回目（bench2・A1 B1 P1 P2 B2 A2）は全体に揺れが大きかった。基準そのものが前回より 0.5〜1 ms 高く出た（`\zzz` の基準 6.87〜8.38）。
  この巡では、`\zzz` で「試作の最大 < 基準の最小」が 4 構成中 2 構成で成り立たなかった。不足は最大 65 µs だった。
  `\zzz` の経路は `Found` に届かないので、E1 の修正のコードは動かない。この巡だけでは揺れと分けられないので、本数を増やして測り直した。
- 2 回目（bench3・A1 P1 B1 P2 B2 P3 A2 P4 の 8 本・実データの md5 は前後で一致）の結果は次の表のとおりである。

| クエリ（p50・ms・4 構成の範囲） | 基準（A1 B1 B2 A2） | 試作（P1〜P4） |
|---|---:|---:|
| `\zzz-no-such-path\`（0 件） | 6.21〜6.72 | 5.55〜6.04 |
| `c:\` | 15.70〜17.58 | 13.89〜15.12 |
| `\bin\` | 6.19〜6.91 | 5.52〜5.87 |
| `\program files\` | 6.35〜6.90 | 5.67〜6.07 |

- A3: 4 構成のそれぞれで、試作の最大が基準の最小を下回った。構成ごとに並べると、6.04 < 6.27、5.95 < 6.21、5.75 < 6.22、5.83 < 6.22 である。
- A4: `c:\` は退行しなかった。むしろ約 1.5〜2 ms 縮んだ。E1 の修正で `Found` の段も ASCII を確かめるようになったが、それでも縮む向きは変わらない。
- 生の出力は scratchpad の `bench2/`・`bench3/` にある。

## 敵対的調査（3b）の所見と採否

全文は `workspace/adversarial-1635.txt`。

壊せた項目:

- **E1（採る）: 縮約が参照と一致しない入力がある。** 試作の `feed` は `q == m` に届いた時点で `Found` を返し、その後ろの非 ASCII バイトを見ない。
  `Found` の段の子でも段を見ない。参照（`parent_match_state`）はキー全体が ASCII でなければ近道を使わず、合成（NFC）してから照合する。
  needle の出現の直後に結合文字が続くと、合成で一致が消える（`c:\e` と `C:\e\u{301}\bin.exe`）。試作は偽陽性を出した。
  機序はコードで確かめた。**直した**: `Found` に届いた段も、`Found` を受け取った段も、段のバイトが ASCII でなければ `Poison` にする
  （参照と同じく「キーのどこかに非 ASCII があれば退く」）。`BOUNDARY_QUERIES` に `c:\e` と `\a\e` を足し、直した試作で `path_` 102 件が緑。
- **E2（採る）: 既存テストは `PathAutomaton` の誤りを捕まえきれない。** 親の段の `/` → `\`・根の `trim`・親の段の拡張子・DFA の restart 状態を壊す変異が、
  `path_` の 102 件を全緑のまま生き残った（委譲先の実測）。`path_boundary_matches_find_exhaustively` は参照実装を照らすだけで、オートマトンを通らない。
  計画の新規の全数テストを、オートマトンを段の列で流す形にし、根の空白・親の段の `/`・拡張子・`h` が自己重複する needle・非 ASCII の段を母集団に入れる。
  生き残った 4 変異を、委譲先の変異注入の候補に入れる。

壊せなかった項目: KMP の縮約の論証（ASCII の範囲。`/`・`\` を含む親の名前を 25 箇所入れた木で約 8.2 万件が参照と一致）／`buf` の遅延書き込み
（近道と `normalized` の交互・索引 2 本の往復で一致）／指紋（`#[cfg(test)]` を足しても `7b625c4996787ab5` のまま）／計測の前提（実 config・
基準のソース・試作のバイナリの出所・表の数値・実データの不変）。

⚠️ の所見:

- ⚠️1（採る）: 製品の経路が Lean の証明した関数を通らなくなる。G-formal-links は名前と指紋しか見ないので、この断絶は緑のまま残る。
  対処: `formal/CLAUDE.md`「使う場所の基準」の第 3 条件（検知器を置けない）が立たないので Lean は使わない。そのぶん、オートマトンと
  `parent_match_state` の全数照合テスト（E2）を検知器として置き、`ParentMatch` の doc と Lean の先頭の doc に、製品の経路と証明の間をそのテストが
  つなぐことを書く。
- ⚠️2（採る）: 縮みは E1 を持つ試作の値だった。直した試作を同じ手順で測り直す（「計測結果（直した試作）」）。
- ⚠️3（採らない・主張を弱める）: `c:\` の縮みの内訳は分けていない。「読める」の推測として残し、`PERFORMANCE.md` にも推測と書く。
- ⚠️4（採る）: `PathAutomaton::new` は長いクエリで表が大きくなる（m × 256 × 2 B）。`m > 1024` なら作らない（近道を使わず従来の経路。結果は変わらない）。
  上限 1024 で表は 512 KiB。
- ⚠️5（採る）: E1 の形が実データにどれだけあるかは測っていない。直した版では参照と同じく退くので、頻度は正しさに関わらない。

## 再利用できる既存のパターン

- 検索ごとの状態の失効: `PathSplit::search_id` と `ChainSeg::match_id`。
- 網羅テストの形: `path_boundary_matches_find_exhaustively`（`all_words` で字母を張る）。
- 参照との照合: `path_boundary_shortcut_matches_reference_over_fixture`（順・逆・乱順・合間に `normalized`）。
- 計測の手順: `PERFORMANCE.md` の #1631・#1634 の節（基準 2 ビルド・順逆 2 巡・実データの不変を確かめる）。

## 技術的な制約

- `PathCursor::normalized` は履歴照合のキーの組み立て経路で、`normalize_entry_key` と 1 バイトも違ってはならない
  （`path_store_cursor_matches_*`）。`buf` を遅らせて書く形でもこれを保つ。
- `with_parent_match` と `with_cursor` は同じスレッドローカルのカーソルを借りる（入れ子禁止）。
- `formal/CLAUDE.md`「使う場所の基準」: Lean を使うのは、入力に上限が無く・黙って結果が変わり・外部ライブラリをまたぐか検知器を置けない論証。
  オートマトンは自前のコードで、`find` との全数照合（小さい字母）という検知器を置けるので、オートマトンの正しさは Lean の対象にしない。
  `parent_match_state`・`child_match` を変えなければ指紋は赤にならない（`parent_match_state` は製品から呼ばれなくなる）。
- `PERFORMANCE.md` の記録は同文書「この文書へ記録するときの規約」に従う。

## 未解決の疑問

- ~~試作は勝つか~~ → 勝った（「計測結果」）。
- `parent_match_state` を製品から外したあと、Lean の `-- 対応:` が名指す関数をどこに置くか（`#[cfg(test)]` の参照実装として残すか、
  縮約の関数を `parent_match_state` の名前で置き換えて述べ直すか）。
- 「合わせて検討」の 1 ビット（約 0.9 ms）を今回の範囲に入れるか。
