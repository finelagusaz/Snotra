# 計画: issue #1597 — 製品が読まなくなった index.bin v10 の読み込み型を撤去する

## 目的と受け入れ条件

製品が読まなくなった v10（postcard の線上表現）を読むコードを撤去する。内訳の計測コード（`cache_byte_breakdown_in`）は、v7〜v10 の `index.bin` に対して `None`（「この計測コードが読める版では読めなかった」）を返すようになる。

受け入れ条件:

- `cargo build -p snotra-core --all-targets`、両 crate の全テスト、clippy `--all-targets -D warnings`、`cargo doc`、`npm run governance:check` が通る。
- v2〜v6 を読むテスト（`frozen_v6_bytes_load_as_collapsed_through_load_cache_in` ほか）と、v7〜v12 の cache-miss のテスト（`frozen_v7/8/9_is_a_cache_miss_and_is_not_rewritten`・`frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten`・`load_cache_in_reports_the_version_it_actually_read`）が緑のまま残る。
- 内訳の計測コードが v7〜v10 の凍結バイト列に `None` を返すことをテストが固定する（Red → Green）。
- `git grep` で `IndexCacheV10`・`GOLDEN_V10`・`INDEX_V10`・`INDEX_WIRE_SINCE`・`TreeColumns`・`from_parts`（`IndexTree` の）・`IndexTree::columns`・`arena_wire_format_is_identical_to_vec_of_string`・`index_cache_on_disk_format_is_stable`・`NameArenaVisitor` が、在る前提の記述として残らない（歴史を述べて真のままの記述は残す）。

範囲を縮めたもの（issue の「着手するときに確かめること」による）: `LowerNameColumn` / `LowerFileColumn` の serde 実装と、その線上表現の検知器 2 本は残す。製品の v6 の読み込み（`IndexCacheV6` → `upgrade_legacy_cache_in`）と内訳の v6 分岐が使う（`workspace/research.md`）。

## 変更するファイル

- `snotra-core/src/indexer/cache.rs` — `IndexCacheV10`・`INDEX_V10`・`INDEX_WIRE_SINCE` を消す。`use std::borrow::Cow` と `NameArena` の import を消す。`INDEX_CACHE_VERSION`・`INDEX_V11`・`index_built_at_in`・`load_cache_in_with` の旧版の分岐のコメントの doc を直す。`index_built_at_in` の doc は「`index_cache_on_disk_format_is_stable` の assertion 1 本が固定している」を、測れる事実だけに替える: 現行版は `colfile/tests.rs` の `built_at_sits_right_after_the_header_as_a_varint` が固定し、旧版は v4 を `index_built_at_in` で読む `load_cache_skip_does_not_upgrade_a_legacy_format` が通るだけで、v2・v3・v5・v6 の先頭を固定するテストは無い（構造体の先頭フィールドが `built_at` であることによる）。
- `snotra-core/src/indexer/cache/breakdown.rs` — v7〜v10 の分岐を消す。`EntryRepr` を畳み、`&[AppEntry]` を直接受ける。`CacheByteBreakdown` の `rows`/`entry_rows` と `cache_byte_breakdown_in` の doc を直す（v6 と v11 の間に読めない版がある）。
- `snotra-core/src/indexer/cache/tests.rs` — `index_cache_binary_roundtrip`・`index_cache_on_disk_format_is_stable` を消す。`golden_fixture` を `entries` だけ返す形へ縮め、doc を v11 の golden の入力として直す（`GoldenFixture` を消す）。`GOLDEN_V10` 定数を消す。v10 のバイト列は、版の欄を差し替える補助で凍結 v9 から作る。補助は新設せず、`v11.rs` の `with_current_version` を `tests.rs` の `with_version(bytes, from, to)`（`pub(super)`。前提の版を assert してから版の欄を差し替える）へ一般化して移し、`v11.rs` の 4 か所は `with_version(.., INDEX_V11, INDEX_CACHE_VERSION)` で呼ぶ（`/dry-check` の重複を作らない。`snotra-core/CLAUDE.md` の手順 8 の `with_current_version` の名指しも直す）。`GOLDEN_V7/8/9`・`GOLDEN_V6` の doc を直す（`GOLDEN_V10` と消えるテスト名を名指さない。`LowerFileName` のタグの割り当ての正本は `GOLDEN_V6` の doc へ移す）。`breakdown_still_reads_the_frozen_v7/8/9` を「読めない」を固定するテスト（名前も `breakdown_does_not_read_*` へ）へ替える。v4/v2/v3 のテストの `IndexCacheV10` を使う assertion（版の不一致で落ちるだけの空虚な検査）を消し、v4 → v5 の偽のコメントも消す。`load_cache_in_reports_the_version_it_actually_read` の v10 を補助で作るバイト列へ替える。
- `snotra-core/src/indexer/cache/tests/v11.rs` — `frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten` の v10 を補助で作るバイト列へ替える。`breakdown_still_reads_the_frozen_v10` を「読めない」を固定するテストへ替える。
- `snotra-core/src/index_tree.rs` — `NameArena` の `Serialize`/`Deserialize`/`NameArenaVisitor` と、serde・`StrSink`・`capped_capacity` の import を消す。`NameArena` の doc から線上表現の節を消す。`TreeColumns`・`IndexTree::columns`・`IndexTree::from_parts` を消す。`from_parts` の doc が持つ「壊れた列の 4 つの帰結」を `tree_shape_valid` の doc へ移す。`IndexTree`・`OwnedTreeColumns`・`empty`・`into_columns`・`Default for NameArena`・`extend_with_roots` 内のコメント（`empty` / `build` / `from_parts`）の doc を直す。テスト `arena_wire_format_is_identical_to_vec_of_string`・`corrupt_length_prefix_fails_instead_of_preallocating`・`from_parts_accepts_healthy_columns_and_rebuilds_paths`・`from_parts_rejects_each_broken_invariant`・`Parts`/`healthy_parts` を消し、`empty_arena_roundtrips_and_reports_zero_len` から postcard の往復を外す（名前も直す）。
- `snotra-core/src/binfmt.rs` — `peek_first_field_from_bytes` の doc「golden テストが保存せずに同じ復号を当てるための口」は呼び手（`index_cache_on_disk_format_is_stable`）が消えて偽になる。呼び手は `BinFile::peek_first_field` だけになるので、`pub` を外して private にし、doc を `BinFile::peek_first_field` の本体として直す（`git grep` で他 crate の呼び手が 0 件であることを確認済み）。
- `snotra-core/src/str_arena.rs` — `//!` と検知器 2 本・`LowerFileNameRef`・`MAX_PREALLOC_BYTES`・`capped_capacity`（「表示名も派生文字列も」の導出の共有）の doc を、v6 の読み込みを根拠に書き直す（`NameArena` の訪問子を指さない）。実装は変えない。
- `snotra-core/src/search/tests/path.rs` — `tree.columns().parent` を `TreeNodes::parent_of` へ替える。
- `snotra-core/src/search/path_store.rs` — `adopt` の doc の `from_parts` への言及を直す。
- `snotra-core/src/search.rs` — `kana_lower_names` の doc の「v10 の postcard には載らなかった」を消す。
- `snotra-core/src/search/build.rs` — `new_with_cached_masks` 付近の doc の「kana 列は postcard を通らない `NameArena` の消費者である」を、「v11 の列ファイルは … kana を連結バイト列のまま持つ」だけに縮める（`NameArena` の serde が消えると「通らない」という区別が空虚になる）。
- `snotra-core/src/indexer/colfile.rs` — `//!`「検証」の `IndexTree::from_parts` を `tree_shape_valid` へ替える。
- `snotra-core/src/indexer.rs` — `IndexMaterial::from_untrusted` の doc の `IndexTree::from_parts` / `from_parts` の doc への言及を、過去形の記述と `tree_shape_valid` の doc へ直す。
- `snotra-core/CLAUDE.md` — 「IndexCache バージョン変更チェックリスト」末尾の「postcard の旧版（v2〜v10）を読む型は残す」を v2〜v6 と `str_arena` の serde に直す。
- `PERFORMANCE.md` — 「この一致を守るのは `index_tree.rs` の `arena_wire_format_is_identical_to_vec_of_string`」の段落へ、#1597 で撤去した旨の注記を添える（記録の本文は書き換えない）。

`SPEC.md` は変えない（オンディスクの内部表現であり、仕様の記述に関わらない）。

## 実装の順序

1. Red: 内訳のテスト 4 本（v7・v8・v9・v10）を「`cache_byte_breakdown_in` が `None` を返す」へ書き換え、落ちることを確かめる。
2. Green（1 単位）: 計測コードの v7〜v10 の分岐と `EntryRepr::Tree`、`IndexCacheV10`・`INDEX_V10`・`INDEX_WIRE_SINCE`、それらを使うテストを同時に消し、`GOLDEN_V10` を `with_version` へ置き換える。**分岐だけを先に消すと、`IndexCacheV10` と版の定数が非テストのターゲットで参照 0 になり、`-D warnings` の下で `dead_code` で落ちる**ので分けない。
3. `NameArena` の serde、`TreeColumns`・`columns`・`from_parts` とそのテストを消し、doc を移す。
4. 散文を直す。
5. 語彙の全数を数えて残りを直し、検証を回す。

## 不変条件と異常系

- 製品の読み込みの挙動は変えない。v2〜v6 は読んで昇格、v7〜v11 は cache-miss、v12 は読む。`load_cache_in_with` の分岐のコードには触らない（コメントだけ）。
- `LowerNameColumn` / `LowerFileColumn` の線上表現は v6 の凍結バイト列と一致し続ける（`frozen_v6_bytes_load_as_collapsed_through_load_cache_in` と検知器 2 本が守る）。
- ツリーの形の検証（`tree_shape_valid`）は製品経路の `colfile::parse` で条件ごとにテストされ続ける（`colfile/tests.rs` の `rejects_*`）。
- 内訳の計測コードは v7〜v10 で `None` を返す。`report_cache_bytes` はそれをスキップとして出す（新しい出力は足さない）。

## テスト方針と検証コマンド

- 上の Red → Green。消すテストは、守っていた対象（v10 の線上表現・`from_parts`）ごと消える。
- 変異注入（`/implement` の委譲先が行う）: (a) 計測コードに v7〜v10 を読む分岐を戻すと、書き換えた 4 本が落ちる。(b) 製品の v6 の読み込みが使う**読む側**を壊す——`OptionStrSink::visit_some` で読んだ文字列に `trim_end` を挟む変異と、`LowerFileTag` の添字の割り当て（`visit_u64` の 1 と 2）を入れ替える変異を 1 本ずつ当て、どのテストが落ちるか（少なくとも残した検知器 2 本の逆向きの読み戻しと `frozen_v6_bytes_load_as_collapsed_through_load_cache_in`）を記録する。(c) `tree_shape_valid` の `pi >= i` を外すと `colfile/tests.rs` の `rejects_a_parent_that_is_not_earlier` が落ちる。
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A（fmt・clippy・テスト・`cargo doc`）と、文書を触るので governance のカテゴリ。
- 語彙の数え直し: `git grep -n -E "IndexCacheV10|GOLDEN_V10|INDEX_V10|INDEX_WIRE_SINCE|TreeColumns|from_parts|\.columns\(\)|arena_wire_format|index_cache_on_disk_format_is_stable|NameArenaVisitor|index_cache_binary_roundtrip"` と、概念語 `git grep -n -E "v10|線上表現|postcard|凍結|golden" snotra-core/ PERFORMANCE.md docs/`。

## SPEC.md・関連文書の更新の要否

- `SPEC.md`: 不要。
- `snotra-core/CLAUDE.md`: 要（上記）。モジュール構成（ファイルの追加・削除）は無いので `governance:check` のモジュール表は変わらない。
- `PERFORMANCE.md`: 注記のみ。

## 作業項目

### Phase 1 — 計測コードと v10 の型・凍結バイト列（1 単位で Green にする）

- [x] `breakdown_still_reads_the_frozen_v7/8/9`（`tests.rs`）と `breakdown_still_reads_the_frozen_v10`（`v11.rs`）を「`None` を返す」テストへ書き換え、Red を確かめる
- [x] `breakdown.rs` の v7〜v10 の分岐を消し、`EntryRepr` を畳む。doc を直す
- [x] `cache.rs` の `IndexCacheV10`・`INDEX_V10`・`INDEX_WIRE_SINCE`・不要な import を消し、doc を直す
- [x] `tests.rs` の `index_cache_binary_roundtrip`・`index_cache_on_disk_format_is_stable` を消し、`golden_fixture` を縮める
- [x] `with_current_version` を `tests.rs` の `with_version` へ一般化し、`GOLDEN_V10` を `with_version(GOLDEN_V9, 9, 10)` へ置き換える。`tests.rs`・`v11.rs` の利用箇所と `GOLDEN_V*` の doc を直す
- [x] v4/v2/v3 のテストの空虚な assertion を消し、コメントを直す
- [x] `binfmt.rs` の `peek_first_field_from_bytes` を private にし、doc を直す
- [x] ここで Green（clippy `--all-targets -D warnings` とテスト）を確かめる
- [x] （計画外）Phase 1 の終わりでは `TreeColumns` が `dead_code` になった（呼び手の `index_cache_on_disk_format_is_stable` が消えるため）。Phase 2 の `columns` 撤去まで進めてから Green を確かめた（clippy `--all-targets -D warnings` 無警告・`cargo test -p snotra-core` 795 通過）

### Phase 2 — `NameArena` の serde とテスト専用の口

- [x] `index_tree.rs` の `NameArena` の serde 実装とテストを消し、doc を直す
- [x] `TreeColumns`・`IndexTree::columns`・`IndexTree::from_parts` とそのテストを消し、帰結の記述を `tree_shape_valid` の doc へ移す
- [x] `search/tests/path.rs` を `TreeNodes::parent_of` へ替える

### Phase 3 — 散文

- [x] `str_arena.rs` の doc を v6 の読み込みを根拠に書き直す
- [x] `colfile.rs`・`indexer.rs`・`path_store.rs`・`search.rs`・`search/build.rs` の言及を直す
- [x] `snotra-core/CLAUDE.md` の「postcard の旧版を読む型は残す」を直す
- [x] `PERFORMANCE.md` の該当段落へ撤去の注記を添える
- [x] 語彙と概念語を `git grep` で数え直し、在る前提の記述を直す
- [x] 検証（カテゴリ A・governance）を回す
- [x] ラウンド 1（アンカー 604d910e）: ツール green（A/E/F 全 exit 0・warnings なし）。委譲の指摘 High 1・Medium 3・Low 2（⚠️ 含む）。直した 5（H1 CLAUDE.md の v11 の記述・M1 `index_built_at_in` の doc・M2 `golden_fixture` の並びの主張・M3 PERFORMANCE.md 2075 行の注記・L1 `v10_bytes` の版の assert）。残した 1（L2: 注記の置き場所。挙動を変えない）。変異 13 件中 生き残り 2（d3・d5。L1 の修正後に d5 を主が再注入し、`v10_bytes` の assert で赤を確認）。実地の確かめ: 手順 8 の `with_version` を `v11_on_disk_format_is_stable` で確認
- [x] ラウンド 2（アンカー 8048d479）: ツール green（A/E/F 全 exit 0・warnings なし）。前ラウンドの 5 件の解消を委譲先が確認。新しい指摘 Medium 1・Low 2。直した 2（N2: `sorted_prefix_len` を検証しない理由と帰結を、撤去した `from_parts` の doc から `colfile.rs` の `parse` と `//!` へ移した・N1: PERFORMANCE.md の注記の「postcard を通らず」を狭めた）。残した 1（N3: assert のメッセージ。挙動を変えない）。d3・d5 の当て直しで生き残り 0。実地の確かめ: 該当なし（手順・コマンドの記述を足していない）
- [x] ラウンド 3（アンカー fbfe89e6）: ツール green（A/E/F 全 exit 0・warnings なし）。N1・N2 の解消を委譲先が確認。新しい指摘 Low 1・⚠️ 2、直した 0、残した 3（⚠️A: PATH の末尾があると「順序は安定」は言い切れない——帰結の範囲は同点の並びに閉じる・⚠️B: kana の書き戻しが読んだ `sorted_prefix_len` を持ち越す——帰結の範囲は同じ・L1: field doc から `parse` のコメントへの導線。いずれも挙動を変えない）。変異注入: 該当なし（コメントと文書だけで検知器を変えていない）。軸の違うレビュー: 該当なし（(1) 退けた所見は挙動を変えない区分によるもの (2) 安全機構・回復機構を足していない (3) 規範・ADR の前提を変えていない）

## 未確定（実装前に潰す）

- [x] 開発機の実 `index.bin` の版 — 敵対的調査が先頭 8 バイトを読んだ: v12（`%APPDATA%\Snotra\index.bin`、`SNOTRA_CONFIG_DIR` 未設定）。最新リリース v0.21.0 も v12 を書く（`git show v0.21.0:snotra-core/src/indexer/cache.rs`）。v10 を書くのは v0.20.0 以前で、v0.21.0 以降を起動すれば cache-miss で書き直される。裁定は要らない
- [x] `GOLDEN_V10` の扱い — 版の 1 バイトを 10 に替えた `GOLDEN_V9` は `GOLDEN_V10` とバイト一致した（主と敵対的調査の両方で実測）。issue のとおり定数を消し、補助で作る
- [x] postcard 1.x の `from_bytes` が末尾の余りを許すか — 許す（Cargo.lock は postcard 1.2.0。敵対的調査が probe で、版 4 の `IndexCacheV5` として v4 を読むと成功することを確かめた）。v4 → v5 の assertion とそのコメントは消す
- [x] 「読めない版と報告する」の解釈 — `cache_byte_breakdown_in` は読めない版で `None` を返し、唯一の呼び手 `tests/memory_footprint.rs` の `report_cache_bytes` は `None` を「この計測コードが読める版では読めなかったためスキップ」と出す。issue の「読めない版と報告する」はこの出力で満たされるので、新しい出力は足さない。テストは `None` を assert する

## 承認

- [x] 自己承認 — 2026-12-08 / 仕様変更: なし — `SPEC.md` を変更ファイルに含まず、製品の読み込みの挙動（v2〜v6 は昇格・v7〜v11 は cache-miss・v12 は読む）を変えない / 戻せない変更: なし — オンディスク形式も識別子/キー形式も変えない（製品が既に読まない v10 の読み込み型とテスト専用の口を消すだけ） / 人の裁定: なし

## plan-review 結果

- リスク: 高（機構の撤去で網羅性が要件・`snotra-core/CLAUDE.md` を変更）
- レビュー方式: 独立導出1体（Step 2b。成果物 `workspace/plan-review-independent-1597.md`。委譲先は `workspace/` の計画を目にしていないと明記）
- エージェント数: 1

### 要対処
- `search/build.rs` の kana の doc（「kana 列は postcard を通らない `NameArena` の消費者である」）が漏れていた — 計画の修正（変更ファイルと Phase 4 へ追加） — 主が `search/build.rs` の該当 doc を読んで確かめた

### 軽微
- 導出 ∖ plan: ほかは無し。`PathStore::from_parts` / `PathStore::columns` は同名の別物で触らない（両者一致）
- plan ∖ 導出: `PERFORMANCE.md` の注記・`golden_fixture` の縮小・`EntryRepr` の畳み込みは導出側で「要決定」または未言及。計画どおり行う
- 導出 ⚠️4「`None` を固定すると『旧版で黙るな』と逆向きの検知器になる」— issue が v7〜v10 を読まないことを求めており、`cache_byte_breakdown_in` の doc を v6 と v11 の間の穴を明記する形へ直す（計画済み）
- 導出 ⚠️6「`snotra-core/CLAUDE.md` は規範文書」— ルート `CLAUDE.md` の最重要ルールが規範文書と呼ぶのはルート `CLAUDE.md` と `AGENTS.md`、セーフティネットの範囲は `.claude/rules/safety-nets.md` の `paths` で、`snotra-core/CLAUDE.md` はどちらにも当たらない。合意待ちのマージは要らない

### 未検証
- dead_code・clippy は撤去後のコンパイルで確かめる（実装時）

### 判断
- 実装着手: 可

## セルフレビュー

- リスク: 高
- plan-review: 独立レビュー1体
- エージェント数: 1（ほかに 3b の敵対的調査 1 体）
- 要対処: 2 件（`search/build.rs` の doc と `binfmt.rs` の `peek_first_field_from_bytes` を変更ファイルへ追加）
- 未検証: dead_code・clippy（実装時の検証で確かめる）
- check スキル: なし（永続形式を変えない・対称ペア/状態/並行性に触らない。補助は新設せず `with_current_version` を一般化するので `/dry-check` の重複は生まれない）
- 散文の全件列挙: 1 回目 語 10 / 総件数 147 行 / ★未掲載 5（計画へ足した 0。`history.rs`・`window_data.rs`・`ui_types.rs` は別の形式の「線上表現」、`search/build.rs:689` は `PathStore::from_parts`、`indexer/columns.rs:62` は v6 の読み込みで今も真） / ☆行未掲載 0。2 回目（概念語 `postcard`・`v10`・`凍結`・`golden`・`NameArena`）語 5 / 総件数 407 行 / ★未掲載 30（計画へ足した 1: `binfmt.rs` の `peek_first_field_from_bytes` の doc。残りは別の形式（history・window・config）の凍結、scripts・skills の一般語、`NameArena` の型としての利用で、偽にならない） / ☆行未掲載 16（`search/build.rs` の `NameArena` の型の利用。計画が名指す 520 行の doc 以外は偽にならない）。2 回目の追加は独立導出（`workspace/plan-review-independent-1597.md`）とも照合した（あちらは `binfmt.rs` を挙げていない）
- advisor の指摘で直した点: Phase 1 と Phase 2 の境界（分岐だけ消すと `dead_code` で落ちる）を 1 単位へ併合、変異 (b) を読む側へ、`index_built_at_in` の doc の中身、補助は `with_current_version` の一般化、`capped_capacity` の doc
