# #1591 直したモデルの差分レビュー

対象: `workspace/plan.md`・`skipname.lean.txt`・`prefilter.lean.txt`・`prefilter_tests.rs.txt`（基準 `ab348638`）。実験は scratchpad の複製で行い、作業ツリーに書いたのはこのファイルだけ。

結論: 要対処 1 件・軽微 4 件・未検証 3 件。ほかに、範囲外の既存の不具合を 1 件見つけた（末尾）。

## 要対処

### 1. `PrefilterPremises` の仮定は、実物の nucleo では同時に成り立たない（(Z1) と (A) が矛盾する）

nucleo は、needle と haystack の長さが同じとき（`exact_match_impl`）、**両側**を畳んで比べる。実測:

| haystack | 字の列 | needle | 結果 |
|---|---|---|---|
| `k` + U+0302 | `['k']` | U+212A | `Some(36)` |
| `s` + U+0302 | `['s']` | U+017F | `Some(36)` |
| `kあ` | `['k','あ']` | U+212A + `あ` | `Some(62)` |

1 行目はどちらも 1 字なので、(Z1) は `eqIC U+212A 'k' = true` を強制する。(A) は、`'k'` が ASCII の小文字で、U+212A が `isUpper`（ASCII の A〜Z だけ）でないので、`U+212A = 'k'` を要求する。よって、両方を満たす `eqIC` は無い。定理は証明できるが、実物には当てはまらない。大文字の needle を除いたのと同じ種類の穴が、2 字分残っている。

製品に不具合は無い。`normalize_for_match` が U+212A を `k`、U+017F を `s` に写すので、needle にこの 2 字は現れない。仮定がそのことを使っていないのが問題である。

**検知器 (A) はこれを見つけない**（試作は現行コードで緑）。非 ASCII の needle を長い haystack に当てるので、長さが同じときの経路を通らないためである。

**直し方（`lake build` と公理検査が通ることを確認済み）**: (A) と (N) を、正規化した文字列の字だけについての仮定 1 つにまとめる。

```lean
  eq_ascii : ∀ s t, ∀ c ∈ norm s, ∀ d ∈ norm t, isAscii d = true → eqIC c d = true → c = d
```

- 証明の変更は `key` の 1 か所: `hp.eq_ascii _ _ e (hp.hay_sub _ e he) d hdn hda heq`
- `norm_no_upper` は要らなくなる。`prefilterPremises_satisfiable` の `norm` は `id` でよい。`isUpper` も使われなくなる
- 実物での `eqIC` は「両側を `to_lower_case` で畳んで等しい」。この定義で、仮定を次のとおり測った
  - (Z1): 乱数の組 600 万件のうち当たり 2,496,059 件で、破れ 0 件（needle に ASCII の大文字を含めない）
  - (Z2): 全コードポイントで破れ 0 件
  - 新しい (A): 正規化した文字列に現れる字 1,109,035 種で、ASCII へ畳まれる非 ASCII の字は 0 件、畳むと変わる ASCII の字も 0 件
- 検知器: 全コードポイントを正規化して出てくる字を集め、「畳むと ASCII になるのに、その ASCII の字自身でない」ものが 0 件であることを見る（`chars::to_lower_case` を使う。(Z2) の検知器と同じ形）。正規化の最後の段は 1 字ずつの写像（`fold_once`）なので、1 字ずつの全数で出力の字を尽くせる
- 長さが同じときの経路は、`"{d}あ"` と `"{c}あ"` のように長さを揃えれば、照合器そのものでも測れる

## 軽微

1. **(Z2) の検知器は haystack の側しか畳まない。** 上のとおり nucleo は両側を畳む。両側でも破れは 0 件だったので、結論は変わらない。検知器の doc の「haystack の文字を畳んでから比べる」は、長さが同じときには正しくない。
2. **`Prefilter.lean` の `-- 対応:` が 4 行だと、照合の側の変化で読み直しが促されない。** `match_score_single_cached` などが変わると `SkipName.lean` だけが赤になり、`Prefilter.lean` を読み直す合図が無い。`formal/CLAUDE.md` は「モデルが写した関数をすべて挙げる」としている。行を重ねて書くか、`SkipName.lean` に「`hits` は `Prefilter.lean` も使う」と 1 行書く。
3. **「モデルの外に置くもの」に 1 つ足りない。** 定理は、照合する名前が今の `normalize_for_match` の出力であることを使う（`norm name`）。いまの 3 項目は、マスクがその文字列から作られることだけを言う。旧版の `index.bin`（v4〜v6）を書き戻さずに読む経路では、名前も古い正規化のままである。
4. **(D) の検知器は英数字を `a` と `0` の 2 字しか試さない。** 計画は「3 字以上の列は見ない」と書くとしているが、この点は書いていない。36 字すべてでは、前回の測定で破れ 0 件だった。(N) の検知器の範囲も計画に記述が無いが、上の直し方なら (N) は無くなる。

## 未検証

1. (Z1) の乱数の検査は 24 字のアルファベットで、長い入力（3,000 字以上）は 100 件だけ。全称の証明ではない。
2. (D) の 4 字以上の列（前回と同じ）。
3. 計画の変異 3〜7 は試していない。

## 聞かれた 4 点への答え

1. **`x` と `x` + U+0302 の不一致は消えた。** `U` が別の値になるので、実物の `fuzzy` を代入できる。`SkipName.Premises` は、`eqIC` を「両側を畳んで等しい」とすれば、測った範囲ですべて成り立つ。**`PrefilterPremises` は成り立たない**（要対処 1）。なお、needle に ASCII の大文字を含めると、nucleo は組によって panic した（`should have been caught by prefilter`）。nucleo の doc は needle の正規化を呼び出し側に求めており、製品の needle に大文字は無いので、製品では起きない。(Z1) の `契約:` に「needle は正規化済み」と添えると正確になる。
2. **`skip_name_sound` は弱くなっていない。** `U := List Char`、`chars := id` とすると、置き換え前の定理に戻る。`hasSep (chars (toU32 nq))` は、Rust の `needle_u32.slice(..).chars().any(is_path_sep)` と同じ形である。
3. **`prefilter_sound` は言うべきことを言っている。** 製品が棄却するのは、`has_path_sep` が偽で、ラテン側も kana 側も通らないときだけである。定理は、name か（`.` を含むとき）file_name が当たるならラテン側が通ることを言うので、当たる候補は棄却されない。`skip_name` は当たりを減らす向きにしか働かない。`dot` は任意の値で成り立つので、`has_dot` の作り方にも頼らない。
4. **(A) の検知器は、仮定の文より狭い範囲しか測っていない**（要対処 1）。(D) は 2 字の列で、計画に残余が書かれている（軽微 4）。

挙動のテストは、変異 1（`name_char_mask` の分岐を外す）で name の assert が、変異 2（`file_char_mask` だけ `char_bitmask`）で file の assert が赤になった。現行コードでは試作の 4 本とも緑。計画どおりの Lean は `lake build` と公理検査が通った（通ることは、仮定が実物で成り立つことを意味しない）。

## 範囲外: 既存の不具合（#1591 とは別）

**Fuzzy で `µ` と打っても `µTorrent` が出ない。** 現行コードの `SearchEngine::search` の件数:

| クエリ | 名前 | Prefix | Substring | Fuzzy |
|---|---|---|---|---|
| `µ` | `µTorrent` | 1 | 1 | **0** |
| `µt` | `µTorrent` | 1 | 1 | **0** |
| `µtorrent` | `µTorrent` | 1 | 1 | 1 |
| `ος` | `νομος` | 0 | 1 | **0** |

原因はプレフィルタではない（非 ASCII の名前は必ず通る）。nucleo は haystack だけを畳む（`µ` U+00B5 → `μ` U+03BC、`ς` → `σ`）が、`normalize_for_match` はこの字を畳まないので、needle と食い違う。長さが同じときだけ両側を畳むので、全部打つと当たる。`normalize_for_match` の後に残り、nucleo がさらに畳む字は、1 字ずつの測定で 192 種あった。別の issue にするのがよい（issue は作っていない。簡単な検索では既存の issue は見つからなかった）。
