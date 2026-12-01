# plan.md レビュー（#1567・永続化の安全／実行可能性）

範囲は plan.md の裁定どおり（柱 1・2 は争点にしない）。読み取りのみ。cargo は走らせていない。

## 要対処

1. **新バッファの初期化を「ゼロ初期化」と計画に書く（詰め物が運で通る）。**
   線上表現の詰め物（ヘッダ後・各列の前・最後の語の端）は、今は `pad8` が 0 を積む（colfile.rs:196-200）。`Backing::owned_from` も `vec![0u64; ..]` で確保する（columns.rs:71-74）。計画の「確保して直接写す」（plan.md:7-8, 24-27）は初期化に触れない。未初期化で確保すると、詰め物が新しい確保の運でたまたま 0 になり、golden は通ってしまう。確保はゼロ埋めに限る。

2. **直接書きは境界検査つきにし、目次の総量と実際の書き込みの一致を assert する。**
   `&mut [u8]` を 1 回だけ作り、`buf[a..b].copy_from_slice` で写す。生ポインタで書くと、総量の計算が 1 つずれたとき解析エラーではなくバッファ溢れになる。
   plan.md:59-60 は「食い違えば解析の検証が落ちる」としているが、落ちると `expect` で panic する（cache.rs:843、build.rs:752）。起動中の panic である。最後に「書き終えた位置 == 先に求めた総量」を `assert_eq!` で確かめる。
   大きさを求める経路と写す経路が別々の式だと乖離しうる。列の記述（`[&[u8];2]` と所有の小片）を 1 本の配列にして両方で使う。

3. **「線上表現が 1 バイトも変わらない」を golden 2 つだけで保証できない。**
   - golden の fixture は 4 件で、`new_with_cached_masks` の出口から書く（v11.rs:309-315、tests.rs:102-142）。列は全部「本体が空で末尾だけ」の形になる。built_at は 1_700_000_000（varint 5 バイト、詰め物 3）の 1 通りだけである。
   - 覆わないもの:
     - 本体が非空の列の書き出し。
     - 本体と末尾が両方非空の列の連結。`cat` の `[a, b]` の a 側（colfile.rs:116-118）。
     - `Bits::to_words` の `base_len > 0` の経路（str_arena.rs:146-159）。
     - 件数 64 超のビット列（present・same_as_lower の複数語）。
     - 他の built_at。0 と 1234 は fixpoint のテストにしか出ない。ヘッダ後の詰め物が 0 バイトになる varint 8 バイト（2^49 以上）は、どこにも出ない。
   - colfile/tests.rs の fixpoint と往復（:52-96）は、新しい `write` 同士の比較である。旧版との同一性は示さない。
   - `rejects_*`（:181 以降）は `parse` のテストである。`write` が列を自己整合に誤配置しても通る。`write` の配置を守るのは golden だけである。
   - 対処: 変更前の `write` で、colfile/tests.rs の fixture（6144 件×migemo の有無・空・解析し直した本体形）と built_at の数通り（0・1234・2^49 以上）のバイト列を scratch へ書き出す。変更後に全部一致することを確かめる。一時の足場として、撤去を新設の時点で決める（development-principles.md「一時的な足場」）。恒久の golden を増やす必要は無い。

4. **ピークの受け入れ条件を、再現できる測り方にする。**
   - 変更前の数値（research.md「裏付け」）の計数アロケータは未コミットである。worktree にも無い（git status は `?? workspace/` のみ）。同じ harness を作り直して、変更前（origin/main）と変更後を同じ環境で測り直す。表の数値をそのまま「前」に使わない。
   - 実 `index.bin` は v10 で、次の起動で v11 に昇格し、corpus（784,020 件）の出所が変わる。測る前にコピーを取る。
   - 測る量を決める。計数アロケータは要求バイトを数え、mmap のページは数えない。区間の境界は `colfile::write` の前後の `reset_peak` 位置である。マップできるボリュームで測る（FAT 等では `Backing::open` が `fs::read` の写しを作る・columns.rs:63-67。ピークの形が変わる）。
   - 数値で書く。plan.md:15-18 の「頂が索引 + バイト列程度」は、「write 区間の頂（入力からの増分）が +140.9 から +25 前後（索引 77 + 正確な確保 77.19 − 入力 131）へ。全体のピークが `derive_columns` の頂 +60.5 になる」とする。
   - 確保は `capacity == len` の正確な大きさにする。倍々だと、research の「終わりの live +63.7」のとおり余剰が出る。

5. **`cache.rs` の doc で偽になる箇所を計画に足す。**
   - cache.rs:801 と :822 は「書こうとしたバイト列を所有バッファへ写して解析する」と書く。変更後は写さないので偽になる。plan.md の doc 訂正は `derived` の 2 か所だけである。
   - あわせて直す: colfile.rs:133 の `write` の doc（戻り値）と、PERFORMANCE.md:4223。PERFORMANCE.md は計画に載っている。

## 軽微

- **呼び手の数え直し（`git grep` の結果）。** `colfile::write` の呼び手は 6 件で、計画が挙げた 6 件と一致する。cache.rs:832、build.rs:750、cache/tests.rs:580・:664、v11.rs:314、colfile/tests.rs:41（`write_engine`）である。
  - tests.rs:664 は `bytes(&returned) == bytes(&loaded)` で `Vec` を比べている。`.bytes()` へ直す。tests.rs:580 の `save_bytes(&bytes)` と、colfile/tests.rs の `write_engine` が `&mut` で書き換える箇所（:160 `replace_meta`・:153 `set_toc`）は `.bytes().to_vec()` で足りる。
  - `byte_rows`（breakdown.rs:266）は `write` の呼び手ではない。`&[u8]` をファイルから読む。影響なし。breakdown 側の変更は不要。
- **`Backing` の口は足さなくてもよい。** `Backing::Owned { words, len }` の変種のフィールドは `pub(crate)` の enum 越しに作れる（columns.rs:31）。口を足すなら、`words.len()*8 >= len` の不変条件を持たせる値にする。足さないほうが小さい。
- **`owned_from` の本番の呼び手は残る**（columns.rs:53・:67）。`dead_code` にはならない。
- **save 失敗の経路の検査が弱い。** tests.rs:1909-1917 は `material.len() == 4` しか見ない。計画が「同じ `Backing` を解析する」へ変える経路なので、保存できなかった場合の索引が、保存できた場合と同じ列バイト列になることを 1 本足すと安い。
  - 「保存はできたが、マップした解析が落ちる」分岐（cache.rs:839-843）は、どのテストも通らない。変更前から無い穴で、変更後も同じである。
- **kana 検査の fixture が短いと余剰が 0 になりうる。** 3 件（make_entries）の `to_kana` 出力で `String` の倍々が偶然 `len` に一致すると、`shrink_to_fit` を外しても赤にならない。計画の変異で確かめる手順（plan.md:47-48）で拾える。赤にならなければ件数を増やす。

## 未検証

- **kana の検査案（`SearchEngine::new_from_tree`）はコードでは成立している。**
  - `new_from_tree`（search/build.rs:474-488）は `wave1_from_tree`→`compute_wave1` を通り、kana を `NameArena::with_capacity(n, 0)` に逐次 `push` で組む（:139-153）。`assemble` で `kana_lower_names.shrink_to_fit()`（:358）を通る。`into_column_file_form` は呼ばない。
  - `new_with_migemo`（:417-431）と `from_material` の Tree 経路（:443-448）は `into_column_file_form` を通る。現行の `grown`（tests/build.rs:678）は `new_with_migemo` なので、本体を指す列になり余剰が常に 0 になる。研究の「空虚」の説明と整合する。
  - 未実行: 「kana の `shrink_to_fit` を外す変異で赤」。計画の手順で確かめること。`NameArena::excess_capacity_bytes` は `#[cfg(test)]` で、blob と offsets の末尾の余剰を見る（index_tree.rs:271）。
- **旧版との同一性はまだ測っていない**（要対処 3 の一時比較）。
- **ピークの予測値**（write 区間 +25 前後・全体 +60.5）は、research の表からの外挿である。測っていない。
- **変異注入**（列の位置・詰め物・目次と本体の順）が golden か往復で赤になるかは、委譲先の実施待ちである。ただし要対処 3 のとおり、覆わない形（本体非空・複数語のビット列）は、これらの変異でも赤にならない可能性がある。
