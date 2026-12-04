# formal — 散文の論証を Lean の定理にする実験

**位置づけ: 実験の記録であり、まだ採用していない。** CI はこのディレクトリを組まない。採るかどうか、採るならどう管理するかは未決である。

## 何をしたか（2026-12-04）

`snotra-core` の doc に散文で書いた論証を 2 つ選び、Lean 4（core のみ・Mathlib なし）の定理にした。判定の基準は、結果を見る前に `experiment/PREREGISTRATION.md` へ書いた。

- **モデル化の規則:** 対象の関数の外にある関数（`char::to_lowercase`・`char::is_whitespace`・memchr の `Finder`・nucleo の照合と `Utf32String::from`）は、中身を見せない変数として置く。要る性質は、すべて定理の仮定として書く。`axiom` と `sorry` は使わない。
- **測り方:** 定理が要求した仮定を、Rust の実物で測った（`experiment/lean_premises.rs`。文字を扱う仮定は全コードポイントで測った）。

| 対象 | 定理 | 要求された仮定 | Rust で測った結果 |
|---|---|---|---|
| `indexer/keys.rs` の `normalize_file_name_key_into`（偽陰性を出さない） | `Snotra.PathKey.fileKey_eq_of_normKey_eq` | 6 つ。散文が名指していた前提（ASCII の一致・空白）と本文の「新たな `\` を生まない」で 4 つ。残り 2 つは自明（`\` は小文字化で変わらない・区切りは空白でない） | すべて成り立つ |
| `search/scoring.rs` の `skip_name`（区切りを含む needle は、区切りを含まない名前に当たりえない） | `Snotra.SkipName.skip_name_sound` | 5 つ。**散文に無い仮定 (U2)**「needle の変換は区切りを残す」を含む。(U2) を外すと結論が偽になることも、Lean の `example` で示した | **(U2) は偽。** nucleo の `graphemes` は書記素の先頭の 1 文字しか残さないので、前置文字（U+0600 など 27 種）の直後の区切りが needle から消える（81 通り）。製品の検索で再現した: クエリ `"\u{600}/"` の Fuzzy は、区切りを含む名前が索引に 1 件も無いと何も返さず、1 件あると `"\u{600}abc"` を返す |

## 組み方

```
cd formal
lake build
lake env lean CheckAxioms.lean   # 出力の公理が propext・Quot.sound（・Classical.choice）だけであること
```

toolchain は `lean-toolchain` が決める（elan があれば自動で取る）。
