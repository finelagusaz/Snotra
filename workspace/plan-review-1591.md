# #1591 の独立導出（変更ファイルとシンボル）

対象: GitHub issue #1591（ビットマスクのプレフィルタが Fuzzy の一致を落とさないことの、テストと定理）。基準は `ab348638`（ブランチ `chore/prefilter-soundness`）。

`C:/workspace/Snotra/workspace/` の中は読んでいない（Read も grep もしていない。計画の内容も目にしていない）。測定は scratchpad の使い捨て crate と `snotra-core` の複製で行い、作業ツリーには触れていない（書いたのはこのファイルだけ）。

## 一覧

| 区分 | ファイル | シンボル | 要否 |
|---|---|---|---|
| コード | `snotra-core/src/search/scoring.rs` | 新規: ラテン側のマスク判定だけを持つ小さな関数（名前は任意。例 `name_mask_may_match`）。変更: `SearchEngine::score_one_entry` の冒頭とそのコメント | 必須 |
| コード（doc だけ） | `snotra-core/src/query.rs` | `name_char_mask`・`char_bitmask`・`file_char_mask` の doc | 必須（本体は変えない） |
| コード（doc だけ） | `snotra-core/src/search/build.rs` | `compute_wave2` の doc | 必須 |
| コード | `snotra-core/src/search/query_plan.rs` | `QueryPlan::query_mask` の doc / `prepare_query_plan`・`matcher_inputs` | ⚠️ 下の決定事項 2 |
| テスト | `snotra-core/src/search/tests/` の既存ファイル（`ranking.rs` にマスクのテストがある） | 新規: Fuzzy の結果を落とさない回帰テスト（name の経路と file_name の経路） | 必須 |
| テスト | 同上 | 新規: `premise_*` の検知器（仮定ごと） | 必須 |
| Lean | `formal/Snotra/Search/<新規>.lean` | 新規: `Premises`・主定理・`premises_satisfiable`・反例の定理 | 必須 |
| Lean | `formal/Snotra.lean` | `import` を 1 行 | 必須 |
| 検査 | `formal/CheckAxioms.lean` | `canaryTheorems` に主定理 | 必須（セーフティネット） |
| 文書 | `PERFORMANCE.md` | 「採用: ビットマスクの事前フィルタを Substring / Prefix にも通す（#1445）」の「論証は `score_one_entry` のコメントにある」 | 必須 |
| 文書 | `docs/architecture.md` | 「どのモードでも原理的に正しい」の段落 | 必須 |
| 文書 | `.claude/rules/snotra-core-search.md` | 「`compute_wave2` の doc（false-negative の不変条件）」の行き先 | 必須（セーフティネット） |
| 触らない | `SPEC.md`・`INDEX_CACHE_VERSION`・`G-formal-links.mjs`・`ci.yml`・`snotra-core/src/folder.rs` | — | 理由は 1 の末尾 |

## 1. ファイルとシンボル（なぜ要るか）

### 1-1. 判定の切り出し（`search/scoring.rs`）

- 判定は `scoring.rs:489-501` に直に書かれている。`score_one_entry` は約 165 行あり、丸ごと指紋にすると定理と無関係な変更でも赤になる（`SkipName.lean:21-23` が同じ理由で小さい関数だけを名指している）。
- 切り出すのは `latin_match`（492-493 行）の式。入力は `query_mask`・`has_dot`・`name_mask`・`fn_mask`。`skips_name_match`（297 行）が手本で、`#[inline]` の自由関数である。
- `(mask & x) == mask` の形は、製品では `scoring.rs:492-496` の 3 か所だけ（name / file_name / kana）。`folder.rs` の Fuzzy は `fuzzy_match_score` を共有するが、プレフィルタを通らない。
- 名前は `scoring.rs` の中で一意にする。同名の `fn` が 2 つあると、指紋が「対象が決まらない」で赤になる（`G-formal-links.mjs:175`）。

### 1-2. 赤になるテスト

- 変異で差が出ることを、`snotra-core` の複製で測った（`name_char_mask` の `u64::MAX` を `char_bitmask(lower)` に変えた）:

| クエリ | 表示名 | パスの file name | 現行 Fuzzy | 変異 Fuzzy |
|---|---|---|---|---|
| `\u{600}a` | `\u{600}xyz` | `y.exe` | 1 件 | **0 件** |
| `\u{600}a.` | `zzz` | `\u{600}b.exe` | 1 件 | **0 件** |
| `\u{600}a` | `xyz` | `y.exe` | 0 件 | 0 件 |

- Prefix / Substring は、どの行も現行・変異とも 0 件。つまり**見張れるのは Fuzzy だけ**である。
- name の経路と file_name の経路は別の式（`||` の左右）なので、**両方の fixture を置く**。file_name の側は、表示名を ASCII にし、`.` を含むクエリにする。
- 第一候補の形: `SearchEngine::search` の Fuzzy の結果を、`fuzzy_match_score` を直に呼んだ結果と比べる。母集団は先頭字 27 種 × 英数字 36 字。fixture が空振りしないよう、「needle から英数字が消えている」ことも assert する（`path.rs` の `fuzzy_name_match_does_not_depend_on_unrelated_names` が同じ作り）。
- ⚠️ 代案の `assert_eq!(name_char_mask("あ"), u64::MAX)` は赤になるが、実装を固定するだけで、結果が欠けることは見ない。将来、正しいまま絞り込みを強めた変更まで赤にする。
- この回帰テストの名前を `premise_` で始めない。ラベルから名指されない `premise_*` は赤になる（`G-formal-links.mjs:156-161`）。
- 「変異を当てても既存の `cargo test` が失敗 0 件」は issue の実測で、こちらでは測り直していない。既存の近いテスト（`ranking.rs` の `bitmask_filter_*`、`query.rs` の `nfd_and_nfc_normalize_to_the_same_key`）は、ASCII へ畳まれる名前しか見ていない。

### 1-3. Lean

- 定理: 照合器が当てる名前（name か、`has_dot` のときの file_name）を、プレフィルタは棄却しない。
- `-- 対応:` に挙げる関数（モデルが写すもの）: 切り出した関数・`query.rs` の `char_bitmask` / `name_char_mask` / `file_char_mask`・`scoring.rs` の `match_score_single_cached` / `fuzzy_match_score` / `utf32_haystack`・`query_plan.rs` の `matcher_inputs`。前の 3 つの `query.rs` の関数は、どれも定義が 1 つであることを確かめた。
- `name_char_mask` が指紋に入るので、issue の変異は Rust のテストと G-formal-links の両方で赤になる。

### 触らないものと理由

- `SPEC.md`: 検索結果を変えない。プレフィルタの記述も無い。
- `INDEX_CACHE_VERSION`: マスクの導出を変えない。
- `ci.yml`・`package.json`・`docs/build-commands.md`・`docs/development-principles.md`: formal の記述は一般形で、定理の一覧や件数を写していない。
- `formal/CLAUDE.md`: 定理の一覧を持たない（正本は `Snotra.lean` の import）。

## 2. 偽になる・古くなる散文

語（pre-filter・プレフィルタ・事前フィルタ・ビットマスク・bitmask・false-negative・論証の正本・`score_one_entry`・`compute_wave2`）で探した。

**行き先か主張が古くなる（直す）**

- `scoring.rs:480-488`: Prefix / Substring の散文の論証。定理を指す形へ替える（`formal/CLAUDE.md`「論証を散文で写さない」）。488 行の「必ず関数先頭」は性能の不変条件なので残す。
- `PERFORMANCE.md:4061`: 「論証は `score_one_entry` のコメントにある」。正本が移る。
- `docs/architecture.md:305`: 「文字の存在だけを見る（順序に依存しない）ので、どのモードでも原理的に正しい」。Fuzzy ではこの理由は足りない（needle は `norm_query` の全部の字を持たない）。**今の時点で理由づけが偽である**。
- `query.rs:105-112`: 非 ASCII に `u64::MAX` を返す理由が「常に通るから」だけで、**なぜ通さなければならないか**が無い。issue の変異を誘う書き方である。
- `build.rs:161-165`（`compute_wave2` の doc）: 同じ説明の写し。正本を指す形へ寄せる。
- `.claude/rules/snotra-core-search.md:22`: 「`compute_wave2` の doc（false-negative の不変条件）で確かめる」。新しいマッチ種別を足す人を、論証の無い doc へ送る。行き先を定理（を指す Rust の doc）へ替える。

**確かめて、必要なら直す**

- `query.rs:90`: `char_bitmask` の「for a lowercase ASCII string」。`query_plan.rs:87` は非 ASCII の `norm_query` も渡すので、今も不正確である。
- `query_plan.rs:46`（`query_mask` の doc）: `norm_query` 由来であり needle 由来でないことを書いていない。この食い違いが #1591 の原因である。
- `query_plan.rs:158-162`（`matcher_inputs` の doc）: 「`skips_name_match` の論証の前提」。新しい定理も同じ関数を名指すので、指す先が 2 つになる。
- `indexer/columns.rs:181-184`: 「`compute_wave2` と同じ不変条件」。これは導出の順序の話で、`compute_wave2` の該当コメントを残すなら真のまま。
- `scoring.rs:462-464`（`score_one_entry` の doc）: 「bitmask pre-filter を関数先頭に」。切り出した関数の**呼び出し**が先頭という意味になる。真のまま。
- `search.rs:140-146, 393`、`search/tests/ranking.rs:155-157`、`search/tests/migemo.rs:85`、`tests/search_allocations.rs:216`（非 ASCII は必ず照合まで進む）: 真のまま。
- `snotra-core/CLAUDE.md`「`char_bitmask` は `query.rs` に一元化済み」: 真のまま。定理への案内を足すなら 1 行だけ（⚠️ 必須ではない）。

## 3. `formal/` の規則と G-formal-links が課す条件

- [ ] `formal/Snotra.lean` に import を足す。検査はファイルシステムを歩くので、未追跡の `.lean` も対象になる（`lib.mjs:41-42`）。
- [ ] `-- 対応: <パス> <関数> <指紋>` を行頭から書く。指紋は `npm run governance:check` の出力から取り、手で作らない。
- [ ] 名前が `Premises` で終わる `structure` を行頭に置き、外部の性質はすべて field にする。定理の引数に生の仮定を足さない。
- [ ] 各 field の**直前の行**に `-- (X) …` を置き、`検知器: \`premise_…\`` か `契約:` を書く。ラベルは大文字 1 字 + 数字（`LABEL_RE`）。
- [ ] `theorem premises_satisfiable : ∃ …, Premises …` を置く。`example`・`axiom`・`sorry` は使わない。
- [ ] 反例の定理を置く（`needle_sep_necessary` の形）。少なくとも 2 つ: (a) 非 ASCII の名前にも `char_bitmask` を使うと結論が偽になる＝**issue の変異そのもの**、(b) 下の (P) を外すと偽になる。
- [ ] `CheckAxioms.lean` の `canaryTheorems` に主定理を足す。
- [ ] 既存の `SkipName.lean` が名指す関数を変えたら、そちらの指紋も赤になる。モデルを読み直してから直す。
- ⚠️ `lake` は `~/.elan/bin` にあるが、この Bash の PATH に無い。`npm run formal:check` の前に通す。

### ⚠️ モデル化の落とし穴（`SkipName.lean` の形をそのまま写さない）

`SkipName.lean` は `toU32 : List Char → List Char`、`fuzzy : List Char → List Char → …` と置く。実物の照合器は、字の列だけでは決まらない。needle `x` と needle `x` + U+0302 は、どちらも字の列が `['x']` になるが、ASCII の名前 `xyz` に対して前者は当たり、後者は `None` を返した（後者は実測、前者は通常の一致）。`Utf32Str` の Ascii / Unicode の別が効くためである。したがって、実物に当たる `fuzzy : List Char → List Char → …` は存在しない。新しいモデルでは、`Utf32String` を中身の見えない型にし、字を取り出す関数を別に置く形が安全である。既存の `SkipName.lean` も同じ不一致を持つ（結論が偽になるとは言っていない。範囲外なら issue にする）。

## 4. `AGENTS.md`「条件別チェック」で当たるトリガー

| トリガー | 参照先と、ここですること |
|---|---|
| 入力に上限の無い論証を書く／`-- 対応:` が名指す関数を変える | `formal/CLAUDE.md` |
| 関数を新規定義 | LSP の findReferences、`/dry-check` |
| 検査・検証手段を新設する | `docs/development-principles.md`「検証の手段と、見ていないもの」 |
| セーフティネットを変更 | `.claude/rules/safety-nets.md`。`formal/CheckAxioms.lean` と `.claude/rules/**` が `paths` に当たる。**PR 本文の冒頭に「マージは合意してから」が要る**（ルート `CLAUDE.md` 最重要ルール 2） |
| ガバナンス文書を変更 | `npm run governance:check`。`.claude/rules/governance-docs.md`（責務の所在の移設） |
| 文書に事実の写しを増やす | 論証は定理の 1 か所。doc は定理名とラベルだけを指す |
| 測定のための一時的な足場 | 変異は複製に当て、撤去まで決める |
| アーキ・開発原則に影響 | `docs/architecture.md` を触る範囲に含める |
| ⚠️ `.rs` を追加 | テストを新しいファイルに置くときだけ。`snotra-core/CLAUDE.md` のモジュール構成へ足す |
| ⚠️ 永続形式を変更 | 当たらない。ただし `name_char_mask` などの**本体**を変えると当たる（`/persistence-check`） |

検証は `docs/build-commands.md` のカテゴリ A（Rust・`cargo doc` を含む）・ガバナンス文書・G（`formal/**`）。

## 5. 不変条件と見張り手

| 不変条件 | 見張り手 |
|---|---|
| 検索結果が変わらない | 既存の `cargo test`、`tests/match_cost.rs` のダイジェスト（版の A/B） |
| プレフィルタは `entry_view`・UTF-32 変換より前 | ⚠️ 専用のテストは見つからない。doc と計測だけ |
| 全候補を通る経路が遅くならない | `tests/match_cost.rs`（手元・release）を A → B → A → B。`search/tests/performance.rs` の Fuzzy も。CI は見ない。値を `PERFORMANCE.md` へ残すなら日付・機体・規模・版・標本数を添える |
| 候補ごとの確保を増やさない | `tests/search_allocations.rs` |
| `has_path_sep` のときはプレフィルタを通さない | `path.rs` の `path_match_fuzzy_mode_skips_bitmask_prefilter` |
| kana で当たる候補を落とさない | `migemo.rs` の `kana_match_skips_latin_bitmask_prefilter_in_every_mode` |
| マスクは `index.bin` に保存される。導出を変えるなら版を上げる | `colfile` の golden bytes。⚠️ fixture に非 ASCII の名前があるかは確かめていない。新しい指紋が `name_char_mask` の変化を赤にする |

**指紋の外に残る継ぎ目**

- `score_one_entry` が、同じ `i` の `char_masks` / `file_name_char_masks` を正しい順に渡すこと。2 つは同じ `u64` なので、引数の取り違えはコンパイルを通る。見張り手は上の回帰テストの file_name の行（⚠️ name と file_name の両方が非 ASCII だと、どちらも `u64::MAX` で見えない。ASCII の表示名にすること）。
- `query_mask` を `norm_query` から作ること（`query_plan.rs:87`）。下の決定事項 2。
- ⚠️ 読み込んだマスクは再計算しない。v3 の旧版を `LegacyUpgrade::Skip` で読むと（`cache.rs` の `finish_legacy_read`）、マスクは当時の正規化のままで、照合用の名前だけが今の正規化で作られる（`lower: None`）。このとき「マスク = `name_char_mask(名前)`」は成り立たないことがある。v4〜v6 は名前も当時のまま読むので、組としては揃う（ただし (L) と今の正規化は保証されない）。v7〜v9 は同じ理由で読まない、と `cache.rs` のコメントにある。起動の経路（`Write`）は作り直すので、残るのは昇格の保存に失敗した後の走査しない再構築などに限られるはずだが、到達は確かめていない。既存の挙動であり、定理の前提として書くか、別の issue にする。

## 6. 仮定になりそうな性質と測り方

測定は nucleo-matcher 0.3.1・unicode-segmentation 1.13.3・リポジトリの `Cargo.lock` の版。

| 仮定 | 測り方 | 今回の結果と、測っていない範囲 |
|---|---|---|
| **(P)** クエリの英数字が needle から消えるなら、needle に非 ASCII の字が残る | `premise_*`: `chars::graphemes` を、全コードポイント × 英数字 36 字の 2 字の列と、「任意の字 + 先頭字 + 英数字」の 3 字の列に当てる | 2 字: 消えた 972 件（先頭字 27 種 × 36）、破れ 0 件。正規化後も同じ。3 字（先頭字 27 種・英数字は `a` だけ）: 消えた 30,025,701 件、破れ 0 件。⚠️ **長さに上限の無い主張に対して、測ったのは 3 字まで**。4 字以上は書記素の規則（英数字の前で切れないのは Prepend の直後だけ。クラスタの先頭はその Prepend 側）からの論証で、測っていない。なお `debug` で 3 字の全数は重いので、テストは 2 字 + ASCII の前置き程度に絞る |
| **(U)** 変換は元の文字列にある字しか出さない | 契約（`chars::graphemes`）。`SkipName.lean` の (U1) と同じ | — |
| **(Z)** 当たったなら、needle の各字に等しい字が haystack にある | 契約（`Matcher::fuzzy_match`）。`SkipName.lean` の (Z1) と同じ | — |
| **(E)** ASCII の名前の字は、needle の非 ASCII の字と等しくならない | `premise_*`: `chars::to_lower_case` を全コードポイントに当てる | ⚠️ **「等しい」の定義しだいで偽になる。** 両側を畳む定義だと U+017F（→`s`）と U+212A（→`k`）が破る。名前の側だけを畳む定義なら、ASCII の字は ASCII へしか畳まれず（128 字で例外 0 件）、破れない。`exact_match_impl` は実際に両側を畳む。クエリは正規化を通るので 2 字とも残らない（`s`・`k` になる。全コードポイントを 1 字ずつ測って残存 0 件）。両側の定義にするなら「needle は正規化済み」も仮定に入れる |
| **(L)** 照合用の名前に ASCII の大文字が無い | `premise_*`: `normalize_for_match` を全コードポイントに当てる | 破れ 0 件（1 字ずつの範囲）。**要る理由**: `char_bitmask` は `A-Z` を捨てるが、照合器は `ignore_case` で大文字にも当てる。列に大文字の名前が入ると、マスクが一致を落とす。散文にも issue にも無い仮定である |
| **(B)** `char_bitmask` はバイトで数えるが、UTF-8 の複数バイト字のバイトは `0x80` 以上なので英数字と取り違えない | 契約（UTF-8）。または、モデルを字で書き、その旨を注記する | — |
| **(S)** Substring で見つかったなら連続部分列 | 契約（memchr）。定理を 3 モードにするときだけ | — |

別案: nucleo 0.3.1 は、ASCII の haystack と Unicode の needle の組に必ず `None` を返す（`fuzzy_matcher_impl` と `exact_match_impl` の両方。ソースで確認）。これを仮定にすると (P) と (E) は要らず、「ASCII の名前が当たるなら `norm_query` は ASCII」で終わる。⚠️ ただし API の約束ではなく、内部のコメントにあるだけなので、`契約:` ではなく `premise_*` で測ることになる。

## ⚠️ 実装前に決めること

1. **定理の範囲**: Fuzzy だけか、3 モードか。Fuzzy だけにすると、Prefix / Substring の散文の論証が `score_one_entry` に残り、正本が 2 か所になる。3 モードのほうが `match_score_single_cached` の形にも合う。
2. **`query_mask` の導出を指紋に入れるか**: `matcher_inputs` へ移すと指紋で見張れるが、`SkipName.lean` の指紋も変わる。移さないなら、`SkipName.lean:21-23` と同じく「指紋に入れない」と Lean のコメントに書く。
3. **切り出す範囲**: `has_path_sep` のスキップと kana の項を関数の外に置くか。定理が要るのはラテン側だけで、kana は余分に通すだけである。外に置くほうが指紋が狭い。
4. **定理を作るか**: issue は「テストだけで足りるなら定理は作らない」とも書いている。依頼文は定理を含むので、作る前提で導出した。`formal/CLAUDE.md`「使う場所の基準」の 3 条件（入力に上限が無い・黙って結果が変わる・外部ライブラリの変換をまたぐ）には当たる。
5. **`SkipName.lean` と定義を共有するか**: `hits`・(U1)・(Z1)・(S) が重なる。共有すると上のモデル化の不一致も引き継ぐ。
