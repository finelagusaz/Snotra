/-!
T2: `snotra-core/src/search/scoring.rs` の `skip_name`。

散文の論証: 「区切りを含む needle は、区切りを含まない名前に当たりえない——どのモードでも needle は
`norm_query` で、Fuzzy は部分列、Prefix は接頭辞、Substring は連続一致を要求する。どれも needle の各文字が
名前に現れることを要求するので、name/file_name の照合は証明として飛ばせる」。

Rust の該当部（`match_score_single_cached`）:
- Prefix: `lower_name.starts_with(norm_query)`
- Substring: `Finder::new(norm_query).find(lower_name)`（memchr）
- Fuzzy: `Matcher::fuzzy_match(utf32_haystack(lower_name), Utf32String::from(norm_query))`（nucleo）

外部の関数は変数で置く:
- `find`: memchr の `Finder::find`
- `toU32`: nucleo の `Utf32String::from`（＝ `utf32_haystack`。一致は Rust のテストが固定）
- `fuzzy`: nucleo の `fuzzy_match`
- `eqIC`: nucleo が `ignore_case` で文字を比べる規則
-/
namespace Snotra.SkipName

def isSep (c : Char) : Bool := c == '\\' || c == '/' || c == '¥'

/-- `query::contains_path_sep`。 -/
def hasSep (s : List Char) : Prop := ∃ c ∈ s, isSep c = true

inductive Mode | pre | sub | fuz

/-- `match_score_single_cached` の「当たったか」だけを写したもの。 -/
def hits (find : List Char → List Char → Option Nat) (toU32 : List Char → List Char)
    (fuzzy : List Char → List Char → Option Nat) (m : Mode) (name nq : List Char) : Bool :=
  match m with
  | .pre => nq.isPrefixOf name
  | .sub => (find nq name).isSome
  | .fuz => (fuzzy (toU32 name) (toU32 nq)).isSome

theorem not_hasSep_of_sublist {l1 l2 : List Char} (h : ∀ c ∈ l1, c ∈ l2) (hs : hasSep l1) :
    hasSep l2 := by
  obtain ⟨c, hc, hsep⟩ := hs
  exact ⟨c, h c hc, hsep⟩

/-- **T2 の定理**: needle が区切りを含み、名前が区切りを含まなければ、どのモードでも当たらない。 -/
theorem skip_name_sound
    (find : List Char → List Char → Option Nat) (toU32 : List Char → List Char)
    (fuzzy : List Char → List Char → Option Nat) (eqIC : Char → Char → Bool)
    -- (S) memchr: 見つかったなら連続部分列である
    (hFind : ∀ nq name, (find nq name).isSome → nq.IsInfix name)
    -- (Z1) nucleo: 当たったなら、needle（照合器に渡した形）の各文字に等しい文字が haystack にある
    (hFuzzy : ∀ hs nd, (fuzzy hs nd).isSome → ∀ c ∈ nd, ∃ d ∈ hs, eqIC c d = true)
    -- (Z2) nucleo: 区切りに「等しい」とみなす文字は区切りだけ（ignore_case の小文字化が区切りを作らない）
    (hEq : ∀ c d, isSep c = true → eqIC c d = true → isSep d = true)
    -- (U1) haystack の変換は元の文字列にある文字しか出さない
    (hHay : ∀ s, ∀ d ∈ toU32 s, d ∈ s)
    -- (U2) needle の変換は区切りを残す ← 散文に無い
    (hNeedle : ∀ s, hasSep s → hasSep (toU32 s))
    (m : Mode) (name nq : List Char) (hq : hasSep nq) (hn : ¬ hasSep name) :
    hits find toU32 fuzzy m name nq = false := by
  cases m with
  | pre =>
    simp only [hits]
    cases h : nq.isPrefixOf name with
    | false => rfl
    | true =>
      have hp : nq <+: name := List.isPrefixOf_iff_prefix.mp h
      exact absurd (not_hasSep_of_sublist (fun c hc => hp.subset hc) hq) hn
  | sub =>
    simp only [hits]
    cases h : (find nq name).isSome with
    | false => rfl
    | true =>
      have hi := hFind nq name h
      exact absurd (not_hasSep_of_sublist (fun c hc => hi.subset hc) hq) hn
  | fuz =>
    simp only [hits]
    cases h : (fuzzy (toU32 name) (toU32 nq)).isSome with
    | false => rfl
    | true =>
      obtain ⟨c, hc, hsep⟩ := hNeedle nq hq
      obtain ⟨d, hd, heq⟩ := hFuzzy _ _ h c hc
      exact absurd ⟨d, hHay name d hd, hEq c d hsep heq⟩ hn

/-- **(U2) は外せない**: 区切りを落とす変換では、定理の結論が偽になる反例がある。
（nucleo の `graphemes` は書記素の先頭の 1 文字だけを残すので、区切りが書記素の先頭でないと落ちる。） -/
example : ¬ ∀ (toU32 : List Char → List Char) (fuzzy : List Char → List Char → Option Nat),
    (∀ hs nd, (fuzzy hs nd).isSome → ∀ c ∈ nd, ∃ d ∈ hs, c = d) →
    (∀ s, ∀ d ∈ toU32 s, d ∈ s) →
    hits (fun _ _ => none) toU32 fuzzy .fuz ['x'] ['x', '/'] = false := by
  intro h
  -- needle の変換が区切りを落とす（"x/" → "x"）。照合器は部分列で照合する。
  let toU32 : List Char → List Char := fun s => s.filter (fun c => !isSep c)
  let fuzzy : List Char → List Char → Option Nat :=
    fun hs nd => if nd.all (fun c => hs.contains c) then some 0 else none
  have h1 : ∀ hs nd, (fuzzy hs nd).isSome → ∀ c ∈ nd, ∃ d ∈ hs, c = d := by
    intro hs nd hsome c hc
    simp only [fuzzy] at hsome
    split at hsome
    · rename_i hall
      have := (List.all_eq_true.mp hall) c hc
      exact ⟨c, by simpa using this, rfl⟩
    · simp at hsome
  have h2 : ∀ s, ∀ d ∈ toU32 s, d ∈ s := by
    intro s d hd; exact (List.mem_filter.mp hd).1
  have := h toU32 fuzzy h1 h2
  revert this
  decide

end Snotra.SkipName

