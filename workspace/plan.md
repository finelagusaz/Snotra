# 計画: #1588 name の照合を飛ばす条件を、照合器が見る needle で判定する

## 目的と受け入れ条件

パスクエリで name の照合を飛ばすかを、`norm_query` ではなく照合器へ渡す needle（`needle_u32`）の区切りで決める。

- 同じクエリの検索結果が、無関係なエントリの名前に区切りがあるかどうかで変わらない。Fuzzy の `"\u{600}/"`（区切り 3 種とも）は、名前 `p\q` のエントリの有無によらず `"\u{600}abc"` を返す
- needle に区切りが残るふつうのパスクエリでは、今までどおり飛ばす
- `skip_name_sound` が破れた仮定 (U2) なしで成り立ち、「既知の破れ」の注記が消える

バグ修正である。`SPEC.md`「4.1 検索方式」はパスクエリでも「エントリ名に加えて」フルパスを照合すると定め、飛ばすことは結果を変えない最適化だからである。`SPEC.md` の記述は変えない。

## 変更するファイル

- `snotra-core/src/query.rs` — `is_path_sep(c: char) -> bool` を `pub(crate)` で新設（`contains_path_sep` を 1 文字に当てる。テストの同名ヘルパを移す）。`contains_path_sep` の doc から #1588 の破れの記述を消す
- `snotra-core/src/search/query_plan.rs` — `matcher_inputs` の 3 つ目の値を `needle_u32.slice(..).chars().any(is_path_sep)` にする。`QueryPlan::norm_query_has_path_sep` を `needle_has_path_sep` へ改名し、フィールドと `matcher_inputs` の doc を直す
- `snotra-core/src/search/scoring.rs` — `skips_name_match` が `needle_has_path_sep` を読む。doc を直す（破れ・「外延的に一致」・「検知器を置けない」・「検知器はこれだけ」を、今の事実へ）
- `snotra-core/src/search.rs` — `any_name_has_path_sep` の doc（破れの記述・フィールド名）と `IncrementalCache::caches_candidates` の doc（「外延的に一致するため緑のまま通る」は偽になる。下の検知器を指す）
- `snotra-core/src/search/tests/path.rs` — 下のテスト方針。`is_path_sep` は `crate::query` のものを使う。`premise_skip_name_needle_keeps_separator` を消す。`name_match_survives_when_display_name_contains_path_separator_in_every_mode` の doc の「唯一の検知器」が指す範囲を確かめる
- `formal/Snotra/Search/SkipName.lean` — 下の「Lean のモデル」
- `PERFORMANCE.md` — #1057 の節の「ガードは `QueryPlan::norm_query_has_path_sep` を見る」「検知器は…だけである」と、#1526 の節の「Fuzzy では…論証が成り立たなかった」に、#1588 で needle の判定へ直したことを足す。計測値は変えない

## Lean のモデル

- `Premises` から `needle_sep`（U2）とその注記を消す。(U1) `hay_sub` の注記を、haystack と needle の両方に使うことが分かる文にする（名前は変えない）
- `skip_name_sound` の前提を `hq : hasSep (toU32 nq)` へ替える。Prefix / Substring は (U1) から `hasSep nq` を導く（複製で試し、通った）。定理の名前は変えない（`formal/CheckAxioms.lean` を触らずに済む）
- `premises_satisfiable` の組を 4 つに直す
- `needle_sep_necessary` は残し（`formal/CLAUDE.md` が形の例として名指す）、doc を「判定を `nq` の区切りで行うと結論が偽になる」へ直す
- 冒頭の散文のうち、needle を `norm_query` と同じとみなす部分を直す。`-- 対応:` に `query.rs is_path_sep` を足し、モデルを読み直したうえで `matcher_inputs`・`skips_name_match` の指紋を書き換える

## 不変条件と異常系

- 区切りの判定は `contains_path_sep` だけが持つ（`is_path_sep` はそれを呼ぶ）
- needle に区切りがある → `norm_query` に区切りがある（書記素の先頭の文字は元の文字）。よってモード分岐は要らない。前置文字の直後に区切りを置いたクエリでは Prefix / Substring も飛ばさなくなるが、結果は変わらない（増えるのは照合の時間だけ）
- **条件の値が変わって初めて走る行**（`AGENTS.md`「条件別チェック」の「どの分岐が選ばれるかを決める値の出所」）: `has_path_sep` が真・`any_name_has_path_sep` が偽・needle に区切り無しのとき、`score_one_entry` の `match_score_single_cached`（name と、`has_dot` なら file_name）が走る。どちらも区切りを含む名前がある索引で既に走っている経路である
- パスクエリでは incremental cache を使わない（`caches_candidates` は `has_path_sep` のまま）
- 検索ごとの確保を増やさない（`needle_u32.to_string()` を使わない）

## テスト方針と検証コマンド

Red → Green。どちらも先に書く。

- `search/tests/path.rs` `fuzzy_name_match_does_not_depend_on_unrelated_names`: `path_seps()` の各区切りで、クエリ `"\u{600}<区切り>"`・名前 `"\u{600}abc"`（パスは当たらない）を、名前 `p\q` のエントリが無い索引と有る索引で引き、3 モードとも結果が同じで、Fuzzy は 1 件であること。前提として「`norm_query` に区切りがあり needle に無い」も assert する（nucleo が変わると空振りするため）。**変更前は Fuzzy で赤になる**。`needle_has_path_sep` を `norm_query` の判定や `has_path_sep` へ戻す変異で落ちる
- `search/tests/path.rs` `path_query_whose_needle_has_no_separator_does_not_reuse_candidates`: 名前 `"\u{600}abc"` と、パスにだけ `\u{600}\` を含むエントリで、`"\u{600}"` → `"\u{600}\\"` と打った結果が新品の engine と一致すること。変更前の版でも緑（`caches_candidates` の述語を `needle_has_path_sep` へ取り違える変異で落ちる）

検証: `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A（snotra-core）・G（定理）と、文書を変えたときの governance の検査。`formal:check` は `~/.elan/bin` を PATH に足して打つ。

## 作業項目

### フェーズ 1: Rust

- [x] 2 本のテストを足し、1 本目が Fuzzy で赤になることを確かめる
- [x] `is_path_sep` を移し、`matcher_inputs`・`QueryPlan`・`skips_name_match` を needle の判定へ直す（改名を含む）
- [x] `premise_skip_name_needle_keeps_separator` を消し、Rust の doc を直す

### フェーズ 2: 定理と文書

- [x] `SkipName.lean` のモデルと証明を直し、指紋を書き換える
- [x] `PERFORMANCE.md` の 2 節を直す
- [x] 旧名 `norm_query_has_path_sep` と #1588 の出現を `git grep` で数え、現在形で偽になるものが無いことを確かめる（`formal/experiment/` は凍結した記録なので残す）
- [x] 検証コマンドをすべて通す
- [x] ラウンド 1（53cc048f）: ツール green（A・E・F・G）。指摘 6（High 1・Low 5。挙動を変えるものは 0）。High（訳語「前置文字」）を直し、Low は直さない。変異 6 つのうち生き残り 1（最適化を常に切る変異。変更前からの性質で、結果は変わらない）。実地の確かめ: `formal:check` を書いてあるとおり打って exit 0、ほかは該当なし（手順を述べない）
- [x] ラウンド 2（aa349716）: ツール green（A・E・F・G）。指摘 0。変異注入・実地の確かめは該当なし（前の sha との差分は doc コメント 2 か所とこの記録だけ）

## 未確定（実装前に潰す）

- [x] どちらの結果へ揃えるか — 飛ばさない側。`SPEC.md`「4.1 検索方式」の「エントリ名に加えて」に合う。常に飛ばす側へ揃えると、区切りを含む表示名への一致を落とし、仕様に反する。needle の作り方を変える案は Fuzzy の照合そのものを変えるので却下
- [x] モード分岐が要るか — 要らない。Lean の複製で証明が通り、反証役の差分テスト（14,400 クエリ）でも差は 0 件だった
- [x] 隣の bitmask pre-filter に同じ破れがあるか — 無い（`research.md` の事実 6）

## 承認

- [x] 自己承認 — 2026-12-05 / 仕様変更: なし — `SPEC.md` の記述に合わせるバグ修正で、変更ファイルに含まない / 戻せない変更: なし — 永続形式・識別子・キー形式に触れない / 人の裁定: なし

## セルフレビュー

- リスク: 通常（永続形式・並行性・公開 API・ガバナンス文書に触れない。変わるのは `search` の子モジュールの中だけで読むフィールド 1 つ）
- plan-review: 該当なし（通常リスク）
- エージェント数: 0（調査の反証役 1 体は別）
- 要対処: 0 件
- 未検証: 前置文字の直後に区切りを置いたクエリで Prefix / Substring の照合が増える時間（まれなので測らない）
- check スキル: /dry-check（新設する `is_path_sep` と重複する手書きの 1 文字判定は、移す元のテストのヘルパだけだった）
- 散文の全件列挙: 語 8 / 総件数 56 行 / ★未掲載 2（計画へ足した 0。どちらも凍結した記録 `formal/experiment/`） / ☆行未掲載 0（計画へ足した 0）
