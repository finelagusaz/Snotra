# 計画レビュー（QA・検知器・formal のレンズ）— issue #1593

対象: `workspace/plan.md`・`workspace/research.md`。リポジトリのファイルは書き換えていない。
測った範囲: nucleo-matcher 0.3.1 のソース（`chars.rs`・`config.rs`）、`scoring.rs`、`SkipName.lean`、`Prefilter.lean`、`CheckModels.lean`、`scoring/tests.rs`、`G-formal-links.mjs`、`query.rs` の検知器、`path.rs`・`ranking.rs` の該当箇所。調査の表（ignore_case × 畳み込みの 4 行）は調査の実測を信用した。自分では再測していない。

## 要約

1. **A1 は、計画の変異注入の想定を満たさない。** 調査の表の行 2・3 から、A1 が赤にするのは「畳み込み無し・ignore_case=true」（現状）だけである。「ignore_case=true へ戻す」「畳み込みを外す」「片側だけ畳む」の 3 つの変異は A1 を赤にしない。
2. **ignore_case=true へ戻す変異を赤にする検知器が計画に無い。** 畳み込みがあれば出力が同じになるので（行 3）、A1・A2 も A5 も赤にしない。守れるのは `matcher_config` の指紋だけで、指紋は書き換えれば緑になる。
3. **既存の検知器のうち、`premise_skip_name_case_fold_creates_no_separator` と `premise_prefilter_fold_keeps_normalized_ascii` は、ignore_case=false の後に空虚に通る。** nucleo が使わなくなった関数（`to_lower_case`）を測るだけになる。残してはいけない。
4. **`fold_char_below_1d00_is_pinned` は畳み込みと正面衝突する**（計画に書かれていない）。`query.rs` の `non_ascii` の検査が、畳み込みの出力（`µ`→`μ` など）をそのまま落とす。

## 要対処

### R1. A1 の検知器は、3 つの変異のどれでも赤にならない

A1 は「Substring で当たれば Fuzzy でも当たる」という**モード間の整合**の命題である（調査の表の「Substring だけ当たる字」の数）。モード間で食い違わなければ緑になるので、両方とも当たらない状態でも緑になる。

| 変異 | 調査の表の行 | A1 | A2（μ→µtorrent、ος→νομος） | 他に赤になる検知器（計画の中） |
|---|---|---|---|---|
| ignore_case=true へ戻す（畳み込みは有る） | 行 3: 0 / 0・両方○ | 緑 | 緑 | `matcher_config` の指紋（G-formal-links）だけ。**振る舞いの検知器は 0 件** |
| 畳み込みを外す（ignore_case=false のまま） | 行 2: 0 / 0 | 緑 | 赤（μ→µtorrent が両方×）。ただし A2 の例は数件のみで、192 種のうち数件しか守らない | なし |
| 畳み込みを名前の側だけに当てる | 同じ字が両モードで同じく当たらない | 緑 | 赤になるのは「µ をクエリに打って µTorrent を引く」型の例だけ。名前に `μ`・クエリに `µ` の逆向きの例が無いと、方向によって素通しになる | なし |
| 畳み込みをクエリの側だけに当てる | 同上 | 緑 | 同上 | なし |
| 現状（畳み込み無し・ignore_case=true） | 行 1 | **赤（192 種）** | 赤 | — |

提案:
- A1 は「現状が赤になること」を確かめる Red 用の検知器として残す。ただし、それだけでは畳み込み自体を守れない。
- **畳み込みを守る検知器を別に置く**。全コードポイント c について、独立なオラクルで別形 d を作る。オラクルは製品の `fold_char` を通さない。候補は、Rust 標準の `to_uppercase`→`to_lowercase` の往復（`µ`→`Μ`→`μ`、`ς`→`Σ`→`σ` が出る）と、`nucleo_matcher::chars::to_lower_case`（単純ケースフォールディングの表そのもの）である。名前を「d + zz」、クエリを「c」にして、Prefix・Substring・Fuzzy のすべてで当たることと、逆向き（名前 c、クエリ d）でも当たることを見る。これで、畳み込みを外す変異と片側だけの変異が、192 種すべてについて赤になる。
- **経路**は製品の `SearchEngine::search`（プレフィルタ・`prepare_query_plan`・`needle_u32` を通る）にする。ただし 1 コードポイントごとに `SearchEngine::new` を作ると、母集団が 110 万なので現実的でない。次の二段にする。(1) 全コードポイントは `normalize_for_match`＋`fuzzy_match_score`＋`str::contains`/`starts_with` で測る（フォルダ展開の `matches_filter` と同じ関数列）。(2) エンジンを通す検査は、(1) の結果から「畳み込みが効く字（192 種）」を導いて、その全件で行う（`ranking.rs` の `hiding` の形）。母集団は人が数え上げず、(1) の出力から導く。
- 照合器を直に呼ぶだけの検査は、`prepare_query_plan` の `query_mask`・`needle_u32`・`skip_name` の配線の誤り（畳み込み前の生クエリからマスクを作るなど）を見逃す。`query_mask_is_taken_from_normalized_query` は `CAFÉ` 1 件だけで、畳み込みで ASCII に落ちる字（例えば `ſ`→`s` のようなもの。落ちるかは未測定）を含まない。(2) のエンジン経由の検査へ、ASCII に畳まれる字を入れる。

### R2. ignore_case=true へ戻す変異を赤にする検知器を置く

ignore_case=false は「照合器が文字を `==` で比べる」ことに依存して、Lean のモデル（後述）を成り立たせる。ところが畳み込みがあれば、ignore_case=true に戻しても出力は同じなので、振る舞いの検知器は赤にならない。守るのは `matcher_config` の指紋だけで、`formal/CLAUDE.md`「指紋が赤になったら」は、定理を読み直したうえで指紋を書き換えることを許している。一方で、次のテストは**製品の `fuzzy_match_score`**（`MATCHER` と `matcher_config` を通る）に当てるので、flag を戻すと赤になる。

- 全コードポイント d について、`to_lower_case(d) != d` なら、haystack=d・needle=`to_lower_case(d)` の `fuzzy_match_score` が `None`（nucleo は ignore_case=true だと haystack の側だけ畳むので、d=`A`・needle=`a` が当たる）。ASCII の 26 字と非 ASCII の全件を含む。
- `Utf32Str::Ascii` と `Unicode` の両方を通す（`utf32_haystack` が ASCII を借用するので、経路が 2 つある）。

名前は `premise_` で始め、Lean の仮定の `検知器:` から名指す（後述）。`Matcher::new(Config::DEFAULT)` を別に作って測ると、変異が当たらない。**必ず `fuzzy_match_score` を通す**。

### R3. 既存の検知器の仕分け（ignore_case=false の後）

| 検知器 | 場所 | 判定 | 提案 |
|---|---|---|---|
| `premise_skip_name_case_fold_creates_no_separator`（前半: `to_lower_case(d)` が区切りになる d を探す） | `path.rs:1050` | **(b) 空虚に通る**。nucleo が `to_lower_case` を呼ばなくなるので、測っているのは使われない関数。緑のまま意味を失う | 本体を R2 の検査へ**書き換える**（名前と Lean の `検知器:` 名指しは対で変える）。残して緑のままにしない |
| 同 後半（`to_lower_case(sep) != sep` の区切りを探す） | `path.rs:1060` | (b) 空虚 | 上と同じ検査に吸収する。区切りは `c == d` でしか当たらないので、(Z2) は仮定でなくなる |
| `premise_prefilter_fold_keeps_normalized_ascii`（仮定 (A)） | `ranking.rs:251` | **(b) 空虚に通る**。(A) は eqIC が ASCII へ畳む場合の仮定で、eqIC が `==` なら自明 | 消す。Lean の (A) の field と、`eq_ascii_necessary` の反例の定理も同じ変更で消す（G-formal-links は、名指す先の無い `検知器:` と、名指されない `premise_` の両方向を赤にする）。代わりに R4 の「正規化の出力は `to_lower_case` の不動点」を置く |
| `premise_prefilter_needle_drops_alnum_only_behind_non_ascii`（仮定 (D)） | `ranking.rs:274` | **(c) そのまま有効**。生の `{c}{x}` を `Utf32String::from` へ通す測定で、ignore_case にも畳み込みにも依らない | 触らない。ただし (D) の母集団（`c`+`a`/`0` の 2 字）が、畳み込みで新しく ASCII 化する字の列を含むかは未検証 |
| `premise_path_key_char_properties` | `path_env/tests.rs:375` | (c) | 触らない（パスキーの小文字化で、照合の正規化とは別） |
| `fuzzy_name_match_does_not_depend_on_unrelated_names` | `path.rs:1076` | (c) | 触らない。U+0600 の needle 変換の検知器で、ignore_case に依らない |
| `query_mask_is_taken_from_normalized_query` | `ranking.rs:241` | (c) だが弱い | R1 のとおり、畳み込みで ASCII になる字を足す |
| `fold_char_below_1d00_is_pinned` | `query.rs:894` | **(a) 偽になる**（畳み込みを `fold_char` に足した場合） | 下の R5 |
| `fold_char_agrees_with_0_3_1_where_both_fold` | `query.rs:854` | (c)。ただし `decomposed_base` がある字（ASCII へ畳まれる字）だけを比べるので、`µ`・`ς` の畳み込みは測らない | 触らない。畳み込みの検知器は R1 で別に置く |
| `normalize_for_match_agrees_with_the_owned_reference_on_every_codepoint` | `query.rs:686` | (c)。ただし**参照実装が `fold_char` と同じ合成を写している**（`reference_fold_once`、`query.rs:649` 付近）。畳み込みを `fold_char` か `fold_latin` の中へ入れると、参照実装が `fold_latin` を共有するので、自動で一致して**畳み込みの値は測られない**。`fold_char` に足す場合は参照実装が古い（赤になる）ので、足し直す必要がある | 参照実装は、独立な表（`to_lower_case`・R1 のオラクル）から畳み込みを組み直す。A4 の「既存の検知器が通る」は、借用と所有の一致・冪等性しか言わず、畳み込みの値の正しさの証拠にならない |
| `normalize_for_match_is_idempotent_on_every_codepoint` / `..._on_composing_pairs` | `query.rs:702`・`796` | (c) | 計画どおり。`ẛ`・チェロキーはここで赤になる |
| `utf32_haystack_matches_utf32_string_from` | `basic.rs` | (c) | 触らない |
| `formal/experiment/lean_premises.rs` | — | cargo が組まない。関数名が `experiment_premise_*` で G-formal-links の対象外 | 触らない（計画のとおり）。`formal/experiment/README.md` の記述が偽にならないかだけ確認する |

### R4. 畳み込みが ignore_case を恒等にする条件の検知器（A5 の前提）

ignore_case=false が「出力を変えない」のは、正規化の出力のすべての字が `to_lower_case` の不動点（かつ nucleo の `is_upper_case` が偽）のときだけである。そうでないと、Upper 級の字が名前に残り、camelCase の加点と畳み込みの扱いが変わる。計画の未確定 4 がこれを「全コードポイントで測る」としているが、**検知器として恒久化する計画が無い**。

提案: `∀ cp, normalize_for_match の出力の各字 c について to_lower_case(c) == c && !is_upper_case(c)` を、全コードポイント（`all_codepoint_inputs`）で測るテストにする。これは (A) の置き換えである。赤になるなら、畳み込みの位置か表が違う。

⚠️ チェロキー文字: nucleo の表（`CASE_FOLDING_SIMPLE`）は小文字（AB70 など）を大文字（13A0 など）へ写す。畳み込みを最後に置くと出力は大文字になり、`to_lowercase` とは逆向きになる。R4 の検知器と冪等性の検知器が両方通る位置を、実装前に測って決める必要がある。計画の未確定 1 のとおり。

### R5. `fold_char_below_1d00_is_pinned` の `non_ascii` の検査が畳み込みと衝突する

`query.rs:899-905` は「字を変える出力がすべて ASCII であること」を assert する（`out != lower && !out.is_ascii()` を失敗とする）。`µ`→`μ`・`ς`→`σ` などは U+1D00 未満で、出力が非 ASCII の畳み込みなので、この assert は落ちる。ハッシュの固定値 `PINNED` も変わる。落ちたものを緩めると、「`fold_latin` の出力が ASCII でなければならない」という元の検知器の意味が薄まる。

提案: 畳み込みを `fold_latin`（ラテン文字の折りたたみ）とは別の関数として分け、固定のハッシュと `non_ascii` の検査は `fold_latin` の部分だけに当てる。畳み込みの部分は、字の対応そのものを別のハッシュ（または 192 種の字の一覧）で固定する。ハッシュを更新するときは、テストの doc が要求する「`index.bin` の版を上げてから」の順序を守る（計画の P4 と同時に行う）。

### R6. Lean の書き換え方

現状: `SkipName.Premises` は `eqIC : Char → Char → Bool` を持ち、(Z1) `fuzzy_chars` が「needle の各字に `eqIC` で等しい字が haystack にある」、(Z2) `eq_sep` が「区切りに `eqIC` で等しい字は区切り」を言う。`Prefilter.PrefilterPremises` は `SkipName.Premises` を拡張し、(A) `eq_ascii` を足す。

推奨の最小変更:
- `eqIC` は残し、**1 つの仮定 `eq_exact : ∀ c d, eqIC c d = true → c = d`** を足す。(Z2) と (A) はここから導ける補題へ下げる（`hit_mask` の `hp.eq_ascii _ _ e … heq` は `hp.eq_exact _ _ heq` に、`skip_name_sound` の `hp.eq_sep c d hsep heq` は `heq` の `c = d` による書き換えに変える）。これで定理の骨格（`prefilter_sound`・`skip_name_sound`）はほぼそのまま通る。
- `eq_exact` のラベルは **`検知器:`**（R2 の `premise_*`）にする。`契約:` にしない。理由は 2 つある。(1) 「`ignore_case=false` かつ `normalize=false` のとき、nucleo は字を `==` で比べる」は、`matcher_config` という**この repo の設定**に依る性質で、ライブラリの約束だけではない。(2) `契約:` は測っていないので（`formal/CLAUDE.md`「受容する残余」）、ignore_case=true へ戻す変異（R2）が、指紋の書き換えだけで素通りする。測れるものを `契約:` にしない。測定の限界は、ラベルの説明に書く（母集団は「畳み込みの表で結ばれる字の対」と ASCII の大小で、`∀` ではない）。
- `eq_sep`・`eq_ascii` の field を消すと、`premises_satisfiable`・`prefilterPremises_satisfiable`・`needle_drop_necessary`・`all_bits_necessary` の構成子が変わる（`⟨?_, ?_, ?_, ?_⟩` の個数）。具体例の `eqIC := fun c d => c == d` は `eq_exact` を満たすので、満たせることは保たれる。
- **`eq_ascii_necessary` の定理は消す**。この反例は eqIC が `a`≈`b` を結ぶ構成なので、`eq_exact` と矛盾する（仮定が増えるので、構成できない）。「(A) は外せない」の主張自体が、eqIC=`==` では成立しない。`formal/CLAUDE.md`「自明でない仮定には反例を置く」は、新しい仮定 `eq_exact` の必要性の反例（`eq_exact` を外すと結論が偽になる eqIC: 例えば `a`≈`b` を結ぶもの）で置き換えて満たす。`needle_sep_necessary` の hypothesis はすでに `c = d` で書かれている。
- `SkipName.lean` の冒頭の doc（`eqIC: … 両側を chars::to_lower_case で畳んで等しいことである`）は偽になるので、書き換える。
- `-- 対応:` の指紋: 変わるのは `scoring.rs matcher_config` だけのはず（本体に `config.ignore_case = false;` が入る）。`fuzzy_match_score`・`match_score_single_cached`・`utf32_haystack`・`skips_name_match` は、本体を変えない限り変わらない（本体のコメントだけを変えても、指紋はコメントを数えない）。`query.rs` の `char_bitmask`・`name_char_mask`・`file_char_mask`・`contains_path_sep`・`is_path_sep` と、`query_plan.rs matcher_inputs` も、畳み込みを `fold_char` に足すだけなら変わらない（`normalize_for_match` と `fold_char` は `-- 対応:` に入っていない。モデルの `norm` は変数）。指紋が赤になった行だけを、定理を読み直してから書き換える。
- **`CheckModels.lean` と `model-cases.txt`**: `render_cases`（`scoring/tests.rs`）は `normalize_entry_key_into`・`normalize_file_name_key_into`・`char_bitmask`・`name_char_mask`・`file_char_mask`・`is_path_sep`・`latin_mask_passes` の出力しか記録せず、`normalize_for_match` も `fuzzy_match_score` も呼ばない（`prepare_query_plan` は `plan` の入れ物としてだけ使う）。したがって**出力は変わらないはず**で、`model-cases.txt` の書き直しは要らない見込み。`formal_model_cases_match_current_functions`（カテゴリ A）が緑のままであることを確かめる。計画 P6 の「出力が変わるなら」は、変わらない側に倒れる。
- **G-formal-links が見るもの**（`G-formal-links.mjs` 冒頭）: (1) `.lean` が import されている、(2) `-- 対応:` の指紋が今のコードと一致する、(3) `Premises` の各 field の直前にラベルがあり、`検知器:`/`契約:` を持ち、`<名前>_satisfiable` の定理がある、(4) `検知器:` が名指す Rust の関数が在る、(5) `premise_` の関数がどれかのラベルから名指される。検知器の本体が空虚かどうかは**見ない**。名前の対応しか見ないので、R3 の「空虚に通る」を残したままでも G-formal-links は緑になる。**ここが計画の穴**で、空虚なテストの除去は人が行うしかない。

## 軽微

- **A5 の「ASCII だけ」は、非 ASCII の順位を言わない。** 畳み込み後の非 ASCII の名前では、Upper 級の字の有無で加点が変わりうる（R4 の不動点の検査が通れば 0）。A5 の文言に「非 ASCII は順位が変わりうる」と書くか、R4 を条件に入れる。
- **A5 の検証方法が具体的でない。** 「既存の順位のテストが通る」は少数の例だけを見る。具体案: テスト内に**旧設定（ignore_case=true）の `Matcher` を局所的に持ち**、ASCII の小文字・数字・区切り（`.`・`_`・`-`・空白・`\`）の全 3 字列を haystack と needle にして、`fuzzy_match_score` との**スコアの一致**を比べる微分テスト（旧設定の `Matcher` はテストの中だけにあり、製品に旧経路を残さない）。これなら ignore_case を切ったことでスコアが 1 点でも動けば赤になる。
- **速さの基準は `PERFORMANCE.md` に数値の受け入れ基準が無い。** 「計測と受け入れ基準」は作法（同日・別 worktree・別 `CARGO_TARGET_DIR`・順逆を混ぜる・数 % の差は揺れを疑う）を持つが、検索の遅延の合否の数字は持たない。計画の「`PERFORMANCE.md` の受け入れ基準」は、そのままでは指す先が無い。測るもの: (1) `tests/match_cost.rs` を release で、畳み込み前後を同日の A/B（Fuzzy・Substring・Prefix）。(2) `tests/search_allocations.rs`（確保回数は決定的なので、変わらないことが合否になる）。(3) **索引の構築と `filter_sorted`**: 畳み込みは非 ASCII の全字に表の二分探索を足す。`folders.rs` の `matches_filter` は打鍵ごとに全結果名へ `normalize_for_match` を通すので、日本語の名前が多いフォルダで費用が出る。検索本体は ASCII の速い経路（`folds_to_itself` の ASCII 近道）が変わらないので動かないはず。A5 の「検索の速さ」は、非 ASCII の名前を含む索引でも測る。
- **A6・A7 の検知器の要件が計画に無い。**
  - A6: v11 の**凍結バイト列**（`µ` を含む名前で、旧正規化の出力を持つもの）を `load_cache_in` へ渡し、cache-miss（または書き戻し）になることと、作り直した後の `index.bin` が新しい正規化の出力を持つことを見る。版を上げ忘れる変異（`INDEX_CACHE_VERSION` が 11 のまま）で赤になるのは、この凍結バイト列の検査だけである。`try_deserialize_with_header` の直呼びでは分岐選択を通らない（`snotra-core/CLAUDE.md` の「IndexCache バージョン変更チェックリスト」8）。
  - 計画の「変更するファイル」に、チェックリスト 8・9 の対象（`indexer/cache/tests/v11.rs` の `v11_on_disk_format_is_stable`・`load_cache_in_reports_the_version_it_actually_read`・`cache_byte_breakdown_in` のチェーン）が無い。版を上げる以上、触る。永続化のレビューの範囲だが、検知器の側から抜けとして挙げる。
  - A7: `history.rs` に先例がある（`migrate_normalize_keys_merges_query_keys_recorded_by_the_old_normalizer`、`history.rs:875`）。`µ` と `μ` の 2 キーを入れ、1 キーに統合されて回数が加算されることを見る。冪等性（`migrate_normalize_keys_is_idempotent`）にも `µ`/`ς` を足す。
- **A3（フォルダ展開）の検知器は、`matches_filter` が `normalize_for_match` と `fuzzy_match_score` を通すので、A1 の (1) と同じ関数列で書ける。** 3 モードすべてで、`filter_sorted` を通す（`matches_filter` の直呼びでなく）。ignore_case=true へ戻す変異は、ここでも緑のまま（R2 の検知器が守る）。
- **A2 に「名前側が `μ`、クエリが `µ`」と「クエリが `µ`、名前が `Μ`（大文字）」の向きを足す。** 片側だけ畳む変異は、方向によって A2 を素通りする。
- **ASCII に畳まれる非 ASCII の字**（計画の未確定 2）: 畳み込みでマスクの意味が変わる字があれば、`premise_prefilter_needle_drops_alnum_only_behind_non_ascii`（生の `{c}{x}`）は新しい正規化の出力を見ないので、それに対する検知器を足す必要があるかを、未確定 2 の測定の後で決める。

## 未検証

- ⚠️ 調査の表（ignore_case × 畳み込みの 4 行）は、調査の実測を信用した。R1・R2 の「緑のまま」の主張はそこに依る。実装の候補（`fold_char` へ入れる形）で、同じ表が再現するかは、実装の後に変異注入で確かめる（計画は「委譲先が変異注入で確かめる」としているが、**期待値は上の表で、A1 は「畳み込みを外す」「ignore_case を戻す」で赤にならない**）。
- ⚠️ 「`fuzzy_match_score` に haystack=`A`・needle=`a` を渡すと、ignore_case=true では当たり、false では当たらない」は、nucleo のソース（`chars.rs:71-80`・`lib.rs:706-755`）の読みからの推定で、実行して確かめていない。R2 のテストを書くときに、先に両方の flag で実測すること。
- ⚠️ `ß`・`ẞ`・`ſ` などで、畳み込み後に ASCII（`s`）が出るか、出る場合にマスクと needle の変換（`graphemes`）がどう動くかは測っていない。
- ⚠️ 非 ASCII のスコア（Upper 級の字が残る場合の加点）の変化量は測っていない。R4 が通れば 0 になる見込み。
- ⚠️ `formal/experiment/README.md` の記述が ignore_case=false の後も正しいかは読んでいない。
- 計画の「P6: formal の定理・指紋・記録」の作業量: `Premises` の field を変えるので、`CheckAxioms.lean` の `canaryTheorems` の名前は変わらないが、`lake build`（カテゴリ G）の通過を実行して確かめる必要がある。Lean を走らせていない。
