# 計画: #1591 プレフィルタが Fuzzy の一致を落とさないことを、定理とテストで守る

調査は `workspace/research.md`、試作は `workspace/prefilter.lean.txt`・`workspace/skipname.lean.txt`（どちらも `lake build` が通っている）と `workspace/prefilter_tests.rs.txt`（現行コードで緑）。

## 目的と受け入れ条件

検索結果は変えない。プレフィルタを狭める変更を、黙って通さないようにする。

- `name_char_mask` の `u64::MAX` の分岐を外すと、`cargo test -p snotra-core` が assert で赤になる
- プレフィルタの判定が変わると、G-formal-links の指紋が赤になる
- 「照合で当たる候補をプレフィルタは棄却しない」が、`formal/` の定理 `prefilter_sound` として通る
- 性能が変わらない（切り出しの前後でアセンブリが一致することを測った。`research.md`）

## 変更するファイル

- `formal/Snotra/Search/Prefilter.lean`（新規）— 試作をそのまま置き、`-- 対応:` の 4 行を足す。対象は `scoring.rs` の `latin_mask_passes` と、`query.rs` の `char_bitmask`・`name_char_mask`・`file_char_mask`。指紋は G-formal-links の出力から写す
- `formal/Snotra/Search/SkipName.lean` — 試作（`workspace/skipname.lean.txt`）で置き換える。照合器へ渡す形を中身の見えない型 `U` にし、字の列は `chars` で取り出す。実物の照合の結果は字の列だけでは決まらず（`x` と `x` + U+0302 は字の列が同じで、ASCII の名前に対する結果が違う）、いまのモデルの `fuzzy` では実物を表せないためである。定理の言うことと指紋は変わらない
- `formal/Snotra.lean` — `import Snotra.Search.Prefilter`
- `formal/CheckAxioms.lean` — `canaryTheorems` に `` `Snotra.Prefilter.prefilter_sound ``（セーフティネット）
- `snotra-core/src/search/scoring.rs` — `latin_mask_passes(plan: &QueryPlan, name_mask: u64, fn_mask: u64) -> bool`（`#[inline]`）を切り出し、`score_one_entry` から呼ぶ。`score_one_entry` の冒頭のコメントから論証の散文を消し、定理を指す
- `snotra-core/src/query.rs` — `name_char_mask` の doc に、全ビットにする分岐の理由として定理を指す 1 行。tests は触らない
- `snotra-core/src/search/build.rs` — `compute_wave2` の doc から定理を指す（`.claude/rules/snotra-core-search.md` がこの doc を正本として指すので、doc の位置は変えない）
- `snotra-core/src/search/tests/ranking.rs` — 挙動のテスト 1 本と、仮定 (A)(D) の検知器 2 本
- `docs/architecture.md` — 「ビットマスクは文字の存在だけを見るので、どのモードでも原理的に正しい」の 1 文を、定理を指す形へ直す（Fuzzy では needle から字が消えるので、この理由だけでは足りない）
- `PERFORMANCE.md` — 「論証は `score_one_entry` のコメントにある」の行き先を定理へ直す

新しく導入する用語は無い。`SPEC.md` は変えない（挙動を変えない）。

## 不変条件

- 判定は `score_one_entry` の先頭に置いたままにする
- `name_char_mask` / `file_char_mask` の値を変えない（`index.bin` に載る）
- Rust の doc に論証を写さない（`formal/CLAUDE.md`）

## テスト方針

- `bitmask_filter_keeps_fuzzy_matches_when_needle_drops_alnum`（ranking.rs）: 直後の英数字が needle から消える字を導き、その字を含む名前が Fuzzy で当たることを、name の経路・file_name の経路（`.` を含むクエリ）× 構築の 2 経路（`SearchEngine::new` / `from_material`）で見る。該当する字が 0 件なら落とす
- `premise_prefilter_fold_keeps_normalized_ascii`（ranking.rs・仮定 A）: 正規化した文字列に現れる字のうち、nucleo が畳むと ASCII になる字は、その ASCII の字自身だけである。nucleo は長さが同じとき両側を畳んで比べるので、照合器へ 1 字の needle を当てる形では測れない（試作の初版はこの形で、緑のまま偽の仮定を通した）
- `premise_prefilter_needle_drops_alnum_only_behind_non_ascii`（ranking.rs・仮定 D）: 全コードポイント 1 字 + 英数字（`a` と `0`）。英数字が消えた件数が 0 なら落とす。3 字以上の列と、ほかの英数字は見ないことを doc に書く

委譲先が注入する変異:

1. `name_char_mask` の `u64::MAX` の分岐を外す → 挙動のテストが赤
2. `file_char_mask` だけが `char_bitmask` を返す → 同じテストの file_name の経路の assert が赤
3. `latin_mask_passes` の式を変える → G-formal-links が赤
4. Lean の仮定 (D) を落とす → 証明が通らない
5. `CheckAxioms.lean` のカナリアの定理を消す → 公理検査が赤
6. 挙動のテストの「該当する字を導く関数」が空を返す → 空振り防止の assert が赤
8. `latin_mask_passes` の呼び出しで、name と file_name のマスクを入れ替える → 挙動のテストが赤
7. `prepare_query_plan` の `query_mask` を、正規化前のクエリから作る → どのテストが赤になるかを測る（この作り方は指紋に入れない。赤が無ければ、その事実を報告する）

## 検証コマンド

`docs/build-commands.md`「変更後の検証チェックリスト」の A・E・F・G（`verify:tree`）。C・D は該当なし（ウィンドウ・ホットキー・表示に触れない）。

## 作業項目

### フェーズ 1: テスト（Red を確かめる）

- [x] 挙動のテストと検知器 2 本を足し、現行コードで緑になることを確かめる（Red は変異 1 で確かめる。今の製品に不具合は無いため）

### フェーズ 2: 切り出しと定理

- [x] `latin_mask_passes` を切り出し、`score_one_entry` から呼ぶ
- [x] `SkipName.lean` のモデルを直し、`Prefilter.lean`・`Snotra.lean` の import・`CheckAxioms.lean` のカナリアを足して、指紋を写す
- [x] `npm run formal:check` と `npm run governance:check` が緑

### フェーズ 3: 散文

- [x] `scoring.rs`・`query.rs`・`build.rs` の doc、`docs/architecture.md`、`PERFORMANCE.md` を定理へ向ける

## 検証とレビューの記録

- ラウンド 1（`0a5d934a`）: ツールは緑（A・E・F・G、12 コマンド、警告なし）。指摘は Low 8 件で、7 件を直した（用語の統一は挙動を変えないので直さない）。変異は、指定した 9 種のうち生き残りが 1 つ（`query_mask` を正規化前のクエリから作る形。1 字の列では棄却が緩む向きだけで、一致は落ちない）。実地の確かめは、nucleo の挙動を述べた 3 点と指紋の赤を使い捨てのテストで打ち、どれも記述どおり

- ラウンド 2（`b8b6cc95`）: ツールは緑（A・E・F・G、12 コマンド、警告なし）。指摘は 0 件で、ラウンド 1 の 7 件の解消を同じ手段で確かめた。変異 2 種は生き残りなし（`normalize_for_match` が U+212A を畳まない形・`matcher_config` の `normalize = true`）。実地の確かめは `matcher_config` の指紋の赤
- 軸の違うレビュー（`/code-review high`・`b8b6cc95`。立った条件: 検知器を足した）: 6 件。4 件を直し、1 件は半分を直した（`query_mask` の作り方はテストで固定した。照合側の関数の指紋を `Prefilter.lean` にも写すことは見送った。`hits` の doc が両方を読み直すよう書いてある）。残した 1 件は既存の不具合（Fuzzy で `µ`・`µt` が `µTorrent` に当たらない。nucleo が haystack だけを畳む）で、範囲外

- ラウンド 3（`5e489253`）: ツールは緑（A・E・F・G、12 コマンド、警告なし）。指摘は 0 件。変異は 3 種すべて捕まえた（ラウンド 1 で生き残った `query_mask` の変異を含む）。実地の確かめは、新しく述べた nucleo の畳み方をソースで確かめた

## 未確定（実装前に潰す）

- [x] 判定を切り出すと遅くなるか — 遅くならない。リリースの `snotra-core` のアセンブリが切り出しの前後で一致し、判定の中身を変えた対照では差が出た。`lto = true` の合成計測でも系統差は無い
- [x] テストだけで足りるか — 足りない。`formal/CLAUDE.md`「使う場所の基準」の 3 条件をすべて満たす。定理を試作したときに、needle が大文字だと仮定が偽になることが見つかった（テストだけでは見えなかった）
- [x] 仮定 (D) を、nucleo が `None` を返す規則で置き換えるか — 置き換えない。その規則は nucleo の表現の都合で、(D) は書記素の性質である

- [x] 定理の範囲と、モデルの境界 — 3 モードとも扱う（Prefix / Substring も同じ補題で済む）。`has_path_sep` と kana の条件、`query_mask` の作り方は、モデルの外としてファイルの先頭に書く。`query_mask` を `matcher_inputs` へ移す案は採らない（needle を作る関数の責務が広がり、`SkipName.lean` の指紋も動く）
- [x] `.claude/rules/snotra-core-search.md` を直すか — 直さない。この rule は `compute_wave2` の doc を指し、その doc が定理を指すようになるので、行き先は正しいままである

## 承認

- [x] 自己承認 — 2026-12-05 / 仕様変更: なし — `SPEC.md` を変更ファイルに含まない（検索結果は変わらない） / 戻せない変更: なし — マスクの値も `index.bin` の形式も変えない / 人の裁定: なし

## セルフレビュー

- リスク: 高（セーフティネット `formal/CheckAxioms.lean` と文書に触る）
- plan-review: 独立レビュー1体（Step 2b の独立導出）
- エージェント数: 1（同じ 1 体に差分の追加レビューもさせた。ほかに敵対的調査 1 体）
- 要対処: 2 件（照合器のモデルが実物を表せない。`SkipName.lean` の修正を計画へ足した／差分の追加レビューで、仮定 (A) が実物の nucleo では偽だと分かった。(A) と (N) を 1 つにまとめた）。導出した変更ファイルのうち、計画に漏れていたものは無い
- 未検証: 旧版の `index.bin`（v3）を書き戻さずに読む経路で、マスクが古い正規化のまま残りうること（この変更より前からある。製品で到達するかは確かめていない。対象外）
- check スキル: /dry-check（重複なし）
- 散文の全件列挙: 語 4 / 総件数 81 行 / ★未掲載 13（計画へ足した 0） / ☆行未掲載 0（計画へ足した 0）
