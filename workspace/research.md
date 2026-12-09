# 調査: #1631 パスクエリの照合を親フォルダ単位にし、葉のフルパスを組み立てない

## issue の要約

パスクエリ（クエリが区切り `\` `/` `¥` を含む）は、名前・kana で当たらなかった全エントリについて正規化キー（フルパス）を組み立て、`memmem::Finder` で照合している。#1613 の分解では、0 件のパスクエリの下限（約 9 ms・168 万件）のうち約 6.5 ms がこの組み立てだった。親のパスの照合の状態を子へ引き継げば、子のキーを組み立てずに一致と位置を決められる。索引の形式は変えない。

## 関連するファイル・シンボル

- `snotra-core/src/search/scoring.rs`
  - `score_one_entry`（パスマッチは `with_normalized_key` の中。`score.or_else(|| plan.path_finder ... find)`。キーが ASCII なら `pq.find(key)`、非 ASCII なら `compose_for_path_match` してから `find`）
  - 位置からスコア: `(score_tier::PATH_BASE - (pos as i64).min(score_tier::PATH_POS_CAP)).max(1)`
  - 早期 return: 名前で一致し `!history.may_hit(&self.entries, i)` ならキーを組み立てずに `finish(base_score, 0, 0)`（#1450）。**パスマッチで一致した候補は、この早期 return を通らない**（score が `None` の段で `with_normalized_key` に入り、パスマッチと履歴照合が同じキーから始まるため）
  - `with_normalized_key` → `path_store::with_cursor`
  - `HistoryLookup::may_hit`（末尾セグメントだけを `PathStore::key_tail_into` で書き、履歴の末尾の集合と照合）
  - `skips_name_match`（`plan.needle_has_path_sep && !any_name_has_path_sep`）
- `snotra-core/src/search/path_store.rs`
  - `PathCursor { buf, stack: Vec<(u32, u32)>, generation }`、`PathCursor::normalized`（親がチェーンにあれば巻き戻して 1 段 `append`、無ければ `walk_to_root` で作り直し、根は `push_own_segment` + `make_ascii_lowercase`）
  - `PathCursor::append`（`push_separator` → `push_segment(names.get(idx))` → `push_segment(table[aux])` → 書き足した範囲だけ `make_ascii_lowercase`）
  - `push_segment`（ASCII は `/` → `\` だけ直して追記、非 ASCII は 1 字ずつ `to_lowercase`）
  - `with_cursor`（スレッドローカル `CURSOR`）、`key_tail`、`PathStore::key_tail_into`
- `snotra-core/src/search/query_plan.rs`: `path_query = compose_for_path_match(normalize_entry_key(query.replace('¥', "\\")))`、`path_finder = Finder::new(path_query)`。`has_path_sep = contains_path_sep(query.trim())`
- `snotra-core/src/index_tree.rs`: `NO_PARENT`、`walk_to_root`、`push_separator`、`CHAIN_CAP`
- `snotra-core/src/search.rs`: `search_with_options` の並列 fold（`(0..candidate_count).into_par_iter().map(|j| reused.map_or(j, |c| c[j])).with_min_len(MIN_PAR_CANDIDATES)`）。incremental の再利用候補でも同じ `score_one_entry` を通る
- テスト: `snotra-core/src/search/tests/path.rs`（`path_store_cursor_matches_full_rebuild`・`path_store_cursor_matches_normalize_entry_key_over_real_index`・`path_store_cursor_discards_chain_across_stores` ほか）
- 計測: `snotra-core/tests/path_query_cost.rs` の `measure_path_query_frame_cost_at_operating_point`（実 `index.bin`・PATH マージあり・実 config）
- 形式: `formal/Snotra/Search/SkipName.lean`（区切りの論証の先例）、`formal/CLAUDE.md`

## 中核の論証（バイト列で述べる）

記号: 親の正規化キー `K`（バイト列）、子の 1 段 `s`（`name` と `table[aux]` を連結し ASCII 小文字化したもの）、子のキー `K' = K ++ "\" ++ s`。needle `n`（`path_query` のバイト列）。`find(n, x)` は最初の出現位置。

前提: (P1) `s` は区切りのバイト `0x5C` を含まない。(P2) `n` は `0x5C` を 1 つ以上含む。(P3) `find` は最初の出現を返す（memchr の `Finder::find` の契約）。

`n = h ++ "\" ++ t`（最後の `0x5C` で割る。`t` は `0x5C` を含まない）とすると:

1. `find(n, K) = Some(p)` なら `find(n, K') = Some(p)`。`K` の中の出現は、境界をまたぐ出現より必ず前に始まる（またぐ出現は `|K| - |h|` で始まり、`|h| < |n|` なので `|K| - |n| < |K| - |h|`）。
2. `find(n, K) = None` なら、`K'` での出現は `n` の最後の `0x5C` が `K` と `s` の間の `0x5C` に重なるものに限る（`s` は `0x5C` を含まず、出現は `K` の外の字を含むので）。ゆえに `find(n, K') = Some(|K| - |h|)` ⟺ `K` が `h` で終わり、かつ `s` が `t` で始まる。そうでなければ `None`。

`UTF-8` では `0x5C` が多バイト文字の途中に現れないので、バイトの論証で足りる。

**補正（敵対的調査の所見 1・採用）**: `push_separator`（`index_tree.rs`）は、`buf` が既に `\` で終わっていれば区切りを足さない。ドライブ直下の根（`c:\`）の子のキーは `K ++ s` になり、上の式は偽になる（`K="c:\"`・`s="windows"`・`n="\win"` で実際は 2、式は 3）。境界の区切りの位置を `b`（`K` が `\` で終わるなら `|K| - 1`、そうでなければ `|K|`）とし、`K̂ = K[..b]` と置けば、2. は「`K̂` が `h` で終わり、`s` が `t` で始まる」⟺ 位置 `b - |h|` で一致、と読み替えて成り立つ（反証役の総当たり 3,000,800 件で食い違い 0）。issue 本文の「`P\` が `head\` で終わる」はこの補正と同じ意味である。

## 合成（NFC）の扱い

`score_one_entry` は、キーが非 ASCII のときだけ `compose_for_path_match` を当ててから `find` する。上の論証は「`find` に渡すバイト列」について述べる。親のキー `K` と子の 1 段 `s` がどちらも ASCII なら、子のキーも ASCII で合成は当たらず、`find` に渡るのは `K'` そのものである。**近道を ASCII のキー（`K` と `s` の両方）に限れば、NFC の論証は要らない。** 非 ASCII のキーは今の経路（組み立て → 合成 → `find`）へ戻す。実データの名前の 99.9% は ASCII だった（`index.bin` の写しで 1,694,403 / 1,696,676 件）。

## 再利用できる既存のパターン

- `PathCursor` のチェーン（`stack` の段ごとの長さ）。段ごとに照合の状態を足せば、巻き戻し・作り直し・世代の破棄と同じ寿命で済む
- #1450 の「キーが要らない候補は組み立てない」早期 return。パスマッチで一致した候補にも `may_hit` を当てられるようになる
- `key_tail_into` が「フルパスを組み立てずに 1 段だけ書く」先例
- 実 `index.bin` 全件で現物と照合するテストの形（`path_store_cursor_matches_normalize_entry_key_over_real_index`。実インデックスが無ければ自動スキップ）
- `SkipName.lean` の「外部の関数を変数で置き、仮定を `Premises` に書く」形

## 技術的な制約

- `score_one_entry` はホットループ（`#[inline]`）。`with_cursor` は `f` の中から再入すると `borrow_mut` で panic する（同じスレッドローカルを 2 度借りない）
- 正規化キーは識別用のキー（履歴の記録 `normalize_entry_key` と 1 バイトも違わない）。近道は照合の判定だけに使い、キーの出力（`normalized`）は変えない
- 並列の塊の先頭や再利用候補では、親がチェーンに無いことがある（作り直しの経路）。状態は遅延で求める必要がある
- 根（`parent == NO_PARENT`）の 1 段は `table` のフルパスで区切りを含む。根は今の経路（組み立て → `find`）で求める
- PATH マージの末尾のエントリ（並び順の外）も同じ経路を通る。外れても結果は変わらず、速さだけが落ちる形を保つ
- 名前の照合を飛ばすか（`skip_name`）と、名前・kana の一致はパスマッチより先に決まる。パスマッチは「名前・kana が全滅したとき」だけ走る

## 未解決の疑問

- 状態を段ごとに持つとき、子を持つエントリ（内部ノード、実データで 45%）は自分のキーを書く（子のチェーンのため）。近道で省けるのは、葉のキーの組み立てと、全エントリの `find` である。0 件クエリの何割が縮むかは測るまで分からない
- パスマッチで一致した候補に `may_hit` の早期 return を当てたとき、`c:\` のような全件一致のクエリで、キーの組み立てがどれだけ減るか（top-k への push は残る）
- 状態を求める判定（`K` が `h` で終わるか）を、段を積むたびに先に求めるか、子に問われたときに遅延で求めるか
- `formal/` に定理を置くか（「使う場所の基準」の 3 条件: 入力に上限が無い・黙って結果が変わる・外部ライブラリ〈memchr の `find`〉の約束をまたぐ）

## 敵対的調査（3b）の所見と採否

出力は `workspace/adversarial-1631.txt`。

| # | 所見 | 採否 | 理由・反映 |
|---|---|---|---|
| 1 | 親のキーが `\` で終わるとき（ドライブ直下）、境界の式が偽 | 採る | `push_separator` を読んで確かめた。上の「補正」へ反映 |
| 2 | 状態を `PathCursor` の段に持つと、カーソルは検索をまたいで残り（スレッドローカル・`generation` は索引の差し替えしか見ない）、前の打鍵の needle の状態を引き継ぐ | 採る | `with_cursor` の `CURSOR` を読んで確かめた。状態に検索 1 回ごとの通し番号を添え、番号が違えば捨てる |
| 3 | `tests/path_query_cost.rs` は digest を出さない（digest は `tests/match_cost.rs`）。件数だけでは `result_limit` の内側の偽陰性を検出できない | 採る | grep で確かめた。受け入れ条件を「全エントリで近道と現行の判定・位置が一致する差分テスト」に替える |
| 4 | 「組み立てがおおよそ半分」は過大。単一スレッドの模型で、遅延で状態を積む版は約 15% 減、葉を前もって知る版で約 35% 減 | 採る（⚠️ 額は未確定） | 模型は名前アリーナの読みを含まない。額は実装後に `path_query_cost` で測る。見込みの記述を弱める |
| 5 | 実データはフォルダが 99.97% で、葉を前もって知る手段が形式の中に無い | 採る | 葉の列は足さない（形式を変えない）。状態は遅延で求める |
| 6 | ⚠️ 1 段が区切りを含まないことを強制するのは構築側だけ。`any_name_has_path_sep` は拡張子（`table[aux]`）を測らない | 採る | 近道の入口で 1 段（名前・拡張子）が `\` と `/` を含まないことを確かめ、含めば現行の経路へ戻す。`any_name_has_path_sep` には頼らない |
| 7 | ⚠️ 近道から外れる非 ASCII のキーは 0.68%（名前の非 ASCII 0.13% の約 5 倍。祖先のどこかが非 ASCII なら外れる） | 記録のみ | 結果は変わらず速さだけの話。日本語名の大きな木では割合が上がる |
| 8 | ⚠️ パスマッチの一致に `may_hit` を当てる費用は未測定 | 採る（測る） | `c:\` の行で、当てる前後を測る |
| 9 | 同じ総当たりを Rust の全数テストとして置けば、formal より安い検知器になる | 一部採る | 有限の字母（`a`・`b`・`\`）と長さの上限での全数テストを置く。`formal/CLAUDE.md`「使う場所の基準」の 3 条件（上限の無い入力・黙って結果が変わる・memchr の `find` の約束をまたぐ）は立つので、定理も置く |

壊せなかった項目: 争点 1（親が一致なら子も同じ位置）・争点 3 の木の子（`resolve_one` が名前と拡張子から区切りを締め出す）・争点 4（ASCII に限れば NFC は当たらない。U+212A・U+037E は近道から外れる側）・争点 5（`may_hit` の早期 return は結果を変えない）・測定環境（0 件クエリは名前・kana 全滅からパスマッチの `find` を通る。実データで `any_name_has_path_sep` は偽）。
