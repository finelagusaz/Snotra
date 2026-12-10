# #1634 調査: 名前の照合を飛ばすパスクエリでは、かなの照合と entry_view の名前の読み込みも飛ばす

## issue の要約

#1631（PR #1633）の後に、0 件のパスクエリ（約 7.6 ms）を段階ごとに打ち切って測った（実 `index.bin`・約 171 万件・Substring・PATH マージあり）。その結果、照合に使わないのに全件で走る処理が 2 つあった。

1. かなの照合: `\bin\` で全件約 1.2 ms。
2. `entry_view` の名前の読み込み: 段階の差で約 0.9 ms。ただし、この差には後で使う読み込みも入っている。

## 関連するファイル・シンボル（grep で実在を確認済み）

- `snotra-core/src/search/scoring.rs`
  - `score_one_entry`: `entry_view(i)` は関数の先頭（`skip_name` の判定より前）で呼ばれる。
  - かなの照合は `primary_score.is_none() && kana_available` で走り、`kana_substring_score(self.kana_lower_names.get(i), kq)` を呼ぶ（memchr の `Finder::find`）。
  - `skips_name_match(plan, any_name_has_path_sep)` = `plan.needle_has_path_sep && !any_name_has_path_sep`。
  - `entry_view`: `entries.get(i)` と `lower_names.get(i)`（`None` なら `entries.name_at(i)`）と `lower_file_names` を読む。
  - `EntryView` / `ScoredEntry`: `ScoredEntry.lower_name` は順位の tie-break に使う（`cmp`）。
- `entry_view` の値を後段で使う箇所:
  - `finish` クロージャ（`lower_name: v.lower_name`）。
  - フォルダの展開回数の照合（`v.entry.is_folder()`）。
  - `has_dot` の分岐（`v.entry.file_name_is_lower_name()`・`v.lower_file_name`）。これは `skip_name` のときは `needs_fn_score = false` なので読まない。
- `snotra-core/src/search/query_plan.rs`
  - `prepare_query_plan`: `kana_query = to_kana(norm_query)`。条件は migemo 有効・ASCII・`migemo_min_chars` 以上・変換後に ASCII 英字が残らないこと。
  - `kana_finder` と `kana_query_mask` を持つ。
  - `matcher_inputs`: `needle_has_path_sep` を作る。doc は「3 つを同じ文字列から作ることが `skips_name_match` の論証の前提」と書いている。
- `snotra-core/src/search/build.rs`: `entry_kana(name) = to_kana(&normalize_for_match(name))`。doc に「kana 列の 1 件の導出はここだけ」とあり、呼び出しは 3 か所。
- `snotra-core/src/query.rs`: `to_kana`（wana_kana 5.0.0 の `to_hiragana`）、`contains_path_sep` / `is_path_sep`（`\` `/` `¥`）。
- `formal/Snotra/Search/SkipName.lean`: `skip_name_sound`。前提の `find_infix`（memchr）を含み、指紋の対象は `skips_name_match`・`matcher_inputs` ほか。
- `snotra-core/tests/path_query_cost.rs`: `migemo_enabled` の掃きの doc に、誤った主張「パスクエリは必ず英字を含むので常に `None`」がある。
- `SPEC.md` 177 行: 「名前マッチ・かなマッチ・パスマッチの順で試行し、最初にヒットしたスコアを使用する」。当たりえない照合を飛ばしても、この記述どおりの挙動は変わらない。

## 実測（使い捨ての worktree・`to_kana` の挙動）

- `\bin\` → `\びん\`（`\` は残る）
- `/bin/` → `・びん・`（**`/` は `・` に変わり、区切りが消える**）
- `¥bin¥` → `¥bin¥`（ASCII 英字が残るので `kana_query` は `None`）
- `c:\` → `c：\`（英字が残るので `None`）
- `\zzz-no-such-path\` → 英字が残るので `None`
- wana_kana の `to_kana_node_tree.rs` で、出力が `\` `/` `¥` になる節は見当たらない（`/` の節の出力は `・`）。
- 総当たり（release で 0.23 s）でも、区切りを含まない入力から区切りが出ることは無かった。
  - 区切りでない 1 文字の全コードポイント 1,112,059 字（U+FF9E・U+FF9F を除く）
  - ASCII 3 文字の全組 804,357 通り
- **別件の発見:** `to_kana` は、合成できない半角の濁点・半濁点（U+FF9E `ﾞ`・U+FF9F `ﾟ`）を含む入力で戻らない。
  - 止まる入力: `ﾞ` 単独、`ｱﾞ`、`ｲﾞ`、`aﾞ`、`ｶﾟ`
  - 戻る入力: `ｶﾞ`、`ｳﾞｨ`、`ﾃﾞｰﾀ`、`ﾊﾟｽ`
  - `normalize_for_match` は半角を変えないので、名前の側の `entry_kana` でも止まる。migemo 有効で、そうした名前を持つ索引は、かなの列の構築が戻らないはずである（製品の経路では未確認）。#1634 の範囲外なので、別の issue にする。
  - この件は、下の検知器の入力からこの 2 字を除く理由にもなる。

## 試作の計測（使い捨ての worktree・実 `index.bin`・PATH マージあり）

5 巡の p50 の中央値（µs）。打ち切りの判定は 1 件ごとに 1 回、原子変数を読む。結果は 4 通りとも現状と一致した。

| クエリ | 現状 | entry_view を後回し | かなを飛ばす | 両方 |
|---|---:|---:|---:|---:|
| Substring `\zzz-no-such-path\` | 8156 | 7209 | 8007 | 7247 |
| Substring `\bin\` | 9089 | 8442 | 8028 | 7272 |
| Substring `/bin/` | 8913 | 8194 | 10992 | 10206 |
| Substring `c:\users\` | 15494 | 15237 | 15521 | 15375 |
| Substring `c:\` | 17851 | 17798 | 17911 | 17646 |
| Fuzzy `\zzz-no-such-path\` | 7911 | 7153 | 7945 | 7259 |
| Fuzzy `\bin\` | 9163 | 8353 | 7952 | 7235 |

- `/bin/` で「かなを飛ばす」が約 2 ms 遅くなった。かなのクエリ `・びん・` は区切りを含まないので、飛ばさない（照合は現状どおり走る）。
  - 遅くなったのは、試作が `kana_query` の区切りの判定を 1 件ごとに行っていたためと推定する（未検証）。本実装では判定を `QueryPlan` で 1 度だけ行う。
  - 受け入れ条件として、`/bin/` が退行しないことを測る。

## 技術的な制約

- **かなの照合を飛ばす条件は、needle ではなく `kana_query` で区切りを判定しなければならない。** `/` を含むクエリではかなのクエリから区切りが消えるので、`needle_has_path_sep` を条件にすると、`・びん・` を含む名前へのかなの一致が黙って消える。
- 論証の前提: 「`to_kana` は、入力に無い区切りを出力に出さない」（wana_kana の性質）と、「名前（`normalize_for_match` 後）が区切りを含まない」（`any_name_has_path_sep` が `lower_names` を測っている）。
  - かなの列は `entry_kana` = `to_kana(normalize_for_match(name))` なので、この 2 つから「かなの列は区切りを含まない」が出る。
  - `kana_query` が区切りを含むなら、かなの部分一致（`find_infix`）は当たらない。
- この論証は、`formal/CLAUDE.md`「使う場所の基準」の 3 条件をすべて満たす（入力に上限が無い・破れても黙って結果が変わる・外部ライブラリ wana_kana の変換をまたぐ）。したがって Lean の定理と、wana_kana の前提の検知器が要る。セーフティネットに触れるので、マージは合意してから。
- `entry_view` を後回しにしても、一致した候補では `lower_name` が `ScoredEntry` に要る。飛ばせるのは不一致の候補の読み込みだけである。
- `may_hit` と履歴照合は `v.entry.is_folder()` を読む。`entries.get(i)` を残すか、遅らせるかを決める。

## 未解決の疑問

- wana_kana の前提の検知器を、どの範囲の入力で置くか。総当たりは release で 0.23 s だが、debug のテストではもっと掛かるはずである。
- 前提「`to_kana` は区切りを作らない」は総当たりの範囲でしか測れていない。総当たりの外は、wana_kana の変換表の読み（契約）に頼る。

## 敵対的調査（3b）の所見と採否

出典: `workspace/adversarial-1634.txt`（sonnet 1 体）。

- 争点 1（かなの列は区切りを含まない）: 壊せなかった。採る。
  - 総当たりの範囲が、こちらの範囲より広い（ASCII 4 字の全組・非 ASCII 1 字と ASCII 1 字の両順）。それでも区切りが出たのは 0 件だった。
  - `lower_names` は `normalize_for_match(entry.name)` であり、`any_name_has_path_sep` はそれを覆う。
- 争点 2（判定は `kana_query` で行う）: 壊せなかった。採る。
  - かなのクエリは ASCII のときだけ作られる。そのため、`kana_query` が区切りを含めば needle も含む。新しい条件は `skips_name_match` の部分集合である。
  - 実 config（migemo 有効・最小 2 字・Substring・PATH あり）で、`\bin\` の `kana_query` は `Some` になる。計測が測る分岐と、変更が触る分岐は一致している。
- 争点 3（`entry_view` の後回し）: 壊せなかった。採る。
  - 「一致した候補で `entry_view` を 2 回引かない」は、計画の不変条件に足した。
- 争点 4（`to_kana` が戻らない）: 壊せなかった。機序の所見を採る。
  - 機序は `wana_kana-5.0.0/src/utils/katakana_to_hiragana.rs` の `count += result.1 - 1;` である。根に遷移が無く、`result.1` が 0 になる。
  - debug はオーバーフローでパニックし、release は無限ループする。
  - 別の issue にする（#1634 の範囲外）。
- 争点 5（Lean の定理が要るか）: 部分的に壊せた。
  - 代案: かなの連結バイト列を構築時に舐めて、区切りの有無のフラグを持つ。こうすれば wana_kana への前提が要らない。
  - **（追記）独立導出（`plan-review-1634-derive.md`）を受けて、この代案を採ることにした。** 既存の `any_name_has_path_sep` へ OR すればフィールドは増えず、下の 2 つ目の理由が消えるためである。経緯は `plan.md`「未確定」にある。以下は、当初この代案を採らなかったときの理由で、記録として残す。
    - かなの列が組まれる経路は 1 つではない（`set_kana`・`extend_with_path_entries`・Wave 1・キャッシュから組む分岐）。フラグを持つと、すべての経路で測る必要がある。`snotra-core/CLAUDE.md` が「片方だけだと…」と警告している形である。
    - `SearchEngine` にフィールドを足すことも、同じ CLAUDE.md が避けるよう求めている。
  - 前提 (K) は、総当たりの範囲の外では wana_kana の変換表の読みに頼る。この残余は、定理のファイルに書く。
  - `skip_name_sound` は、そのままでは使えない（かなの needle は `toU32` を通らない）。新しい定理を書き、`.sub` の証明（`find_infix` と `hasSep_of_subset`）の形を流用する。採る。
  - 前提 (K) は wana_kana が約束していないので「契約」ではない。「検知器」として置く。採る。
- ⚠️1（列ファイルの kana は古い wana_kana が作ったもの）: いまの列ファイルの kana は、`Cargo.lock` が固定する wana_kana 5.0.0 で作ったものである。前提 (K) はこの版で総当たりを通った。版を上げると、検知器がその版で走る。ただし、上げた後も旧版で作った kana が読まれ続ける。論証が保たれるのは、旧版と新版の両方が (K) を満たすときである。旧版は検知器を通っている。新版も通ったときだけ版上げは緑になる。したがって対処はしない。
  - （追記）設計 (b)（かなの列も構築時に測る）を採ったので、この論証は要らなくなった。古い版が作ったかなの列も、読み込むたびに測り直す。
- ⚠️2（`/bin/` の約 2 ms の退行の原因が未確認）: 採る。受け入れ条件の計測で、退行しないことを確かめる。
- ⚠️3・⚠️4: 計画の判断を変えない。⚠️4 の `any_name_has_path_sep` が実 index で偽であることは、試作の計測で `entry_view` の後回しが効いたことから、間接に裏づけられる。
