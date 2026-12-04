# 調査: #1588 skip_name が Fuzzy で照合器の needle から区切りが消える入力を飛ばす

## issue の要約

パスクエリで name の照合を飛ばす最適化の条件が、照合器へ渡す needle ではなく文字列 `norm_query` の区切りを見ている。nucleo-matcher 0.3.1 の `Utf32String::from` は、非 ASCII の文字列を書記素ごとの先頭の 1 文字へ縮める。前置文字（U+0600 など）の直後の区切りは needle から消えるので、飛ばしてはならない照合を飛ばす。結果が、無関係なエントリの名前に区切りがあるか（`any_name_has_path_sep`）で変わる。

## 事実

1. **再現した**（一時テスト・測定後に戻した）。クエリ `"\u{600}/"`・Fuzzy・エントリ名 `"\u{600}abc"`（パス `D:\x\y.exe`）: 名前 `p\q` のエントリが無いと 0 件、あると 1 件。照合器を直に呼ぶと `Some(32)`。
2. **飛ばさない結果が基準である。** `skips_name_match`（`snotra-core/src/search/scoring.rs`）の doc は、飛ばすことを結果を変えない最適化として書いている。`SPEC.md`「4.1 検索方式」は、Fuzzy を「`nucleo-matcher` 相当」とし、パスクエリでは「エントリ名に加えて」フルパスも照合すると定める。よって照合器が当てる名前を落とす今の挙動はバグで、`SPEC.md` は変えない。
3. 条件を作るのは `matcher_inputs`（`search/query_plan.rs`）で、読むのは `skips_name_match` だけである。フィールドは `QueryPlan::norm_query_has_path_sep`。
4. **needle（`needle_u32`）の区切りを見れば、3 モードとも論証が成り立つ。** needle の文字はすべて `norm_query` の文字なので（`chars::graphemes` は元の文字を返す）、needle に区切りがあれば `norm_query` にもある。モードの分岐は要らない。Lean で試し、仮定 (U2) を外し、前提を `hasSep (toU32 nq)` へ替えた `skip_name_sound` が通った（`SkipName.lean` の複製で実測）。
5. 飛ばせなくなるのは、`norm_query` の区切りがすべて needle から消えるクエリだけである。ふつうのパスクエリでは、条件の値は変わらない。
6. **隣の pre-filter に同じ破れは無い。** `query_mask` も `norm_query` から作るので、needle から消えた英数字を要求しうる。しかし `name_char_mask` は非 ASCII の名前に `u64::MAX` を返すので棄却しない。ASCII の名前は、needle に残る非 ASCII の前置文字に当たらないので、棄却しても結果は変わらない。クエリ `"\u{600}a"`・名前 `"\u{600}b"` で、照合器の結果と製品の結果が一致した（どちらも当たる）。パスクエリでは pre-filter を通らない。
7. `folder.rs` の絞り込みには、照合を飛ばす最適化が無い。needle の作り方（`Utf32String::from`）は、haystack（`utf32_haystack`）と `folder.rs` と同じ規則でなければならない（#1276）。
8. 直したあとは、`has_path_sep`（生クエリ）と needle の区切りが、今の nucleo で実際にずれる（`"\u{600}/"`）。`caches_candidates` と `skips_name_match` の doc の「外延的に一致する」「検知器を置けない」は偽になる。検知器を置ける。

## 関連するファイル・シンボル

- `snotra-core/src/search/query_plan.rs`: `QueryPlan::norm_query_has_path_sep`・`matcher_inputs`・`prepare_query_plan`
- `snotra-core/src/search/scoring.rs`: `skips_name_match`
- `snotra-core/src/query.rs`: `contains_path_sep`
- `snotra-core/src/search.rs`: `any_name_has_path_sep`・`IncrementalCache::caches_candidates` の doc
- `snotra-core/src/search/tests/path.rs`: `is_path_sep`・`path_seps`・`premise_skip_name_case_fold_creates_no_separator`・`premise_skip_name_needle_keeps_separator`
- `formal/Snotra/Search/SkipName.lean`・`formal/CLAUDE.md`
- `PERFORMANCE.md`（#1057 と #1526 の節）

## 再利用できる既存のパターン

- テストの `is_path_sep`（`contains_path_sep` を 1 文字に当てる）。確保なしで needle の各文字を同じ述語で見られる。製品側へ移す
- `name_match_survives_when_display_name_contains_path_separator_in_every_mode` の組み方（パスが当たらないエントリで、名前の照合だけを見る）

## 技術的な制約

- 区切りの判定は `contains_path_sep` を通す（一覧を写さない）
- `search_allocations.rs` が検索の確保を見ているので、`needle_u32.to_string()` で判定しない
- `matcher_inputs`・`skips_name_match` を変えると G-formal-links の指紋が赤になる。モデルを直してから指紋を書き換える
- `premise_` で始まるテストは、Lean の注記から名指されていなければならない。仮定 (U2) を消すなら、その検知器も消す
- `formal/CheckAxioms.lean` はセーフティネット。定理名 `skip_name_sound` を変えなければ触らずに済む
- `lake` は PATH に無いが `~/.elan/bin` にある。PATH に足せば `npm run formal:check` は変更前の版で緑（定理 38 件）

## 却下した案

- **needle の作り方を変える**（書記素に縮めない）: Fuzzy の照合そのものが変わり、haystack と `folder.rs` も揃えて変えることになる。仕様変更になるうえ、飛ばす条件の誤りを直すのに要らない
- **Fuzzy だけ needle、他は `norm_query` を見る**: 事実 4 により分岐が不要

## 未解決の疑問

- なし

## 敵対的調査（3b）の所見と採否

全文は `workspace/adversarial-1588.txt`。5 つの争点（バグ修正である・モード分岐は不要・無関係な名前に左右されなくなる・pre-filter に同型の破れは無い・散文の追従先）は、どれも壊れなかった。旧条件と新条件を差し替えた 14,400 クエリの差分テストで、基準との差は旧 48 件・新 0 件。

壊せた項目（書き漏れと表現）:

- 実 config を読んでいない → **採用**。実機は `normal_mode = "substring"`、実索引に前置文字を含むエントリは 0 件で、この機体での実害は無い。既定は Fuzzy なので直す理由は残る
- Prefix / Substring でも、前置文字の直後に区切りを置くクエリでは飛ばさなくなる → **採用**（計画の不変条件に書いた）。結果は変わらず、まれなので分岐は足さない
- `needle_sep_necessary` とテスト 2 本の doc が一覧に無い、改名を決めていない → **採用**（計画に書いた。改名する）
- 「飛ばさない結果が基準」は選択であり、人に確認してよい → **一部採用**。理由を計画に足した。`SPEC.md` から一方に決まるので（反対側は仕様に反する）、人の裁定にはしない
- 検知器 `premise_skip_name_case_fold_creates_no_separator` が nucleo の normalize を通らない → **不採用**。`matcher_config` が `normalize = false` にしているので、照合でも通らない
