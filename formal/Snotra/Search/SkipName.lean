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

要る性質は `Premises` に書く（注記の書式は `formal/CLAUDE.md`）。

呼び出しの形は指紋に入れない——`score_one_entry` が `skips_name_match` の真で name/file_name の照合を
飛ばす形と、`prepare_query_plan` が `matcher_inputs` へ `norm_query` を渡す形である（大きな関数を丸ごと
数えると、定理と無関係な変更でも赤になる）。
-/
-- 対応: snotra-core/src/search/scoring.rs match_score_single_cached 14e7b2aa4d9918ce
-- 対応: snotra-core/src/search/scoring.rs fuzzy_match_score a662a620d27e4f89
-- 対応: snotra-core/src/search/query_plan.rs matcher_inputs 8b7914c2415f42cc
-- 対応: snotra-core/src/search/scoring.rs utf32_haystack 9341a188d4c28788
-- 対応: snotra-core/src/search/scoring.rs skips_name_match 8c7b7462a2a3851f
-- 対応: snotra-core/src/search.rs names_have_path_sep c2766a420c981087
-- 対応: snotra-core/src/query.rs contains_path_sep 4900087808b64d66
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

theorem hasSep_of_subset {l1 l2 : List Char} (h : ∀ c ∈ l1, c ∈ l2) (hs : hasSep l1) :
    hasSep l2 := by
  obtain ⟨c, hc, hsep⟩ := hs
  exact ⟨c, h c hc, hsep⟩

/-- T2 の仮定。外部ライブラリ（memchr・nucleo-matcher）についての性質である。 -/
structure Premises (find : List Char → List Char → Option Nat) (toU32 : List Char → List Char)
    (fuzzy : List Char → List Char → Option Nat) (eqIC : Char → Char → Bool) : Prop where
  -- (S) 見つかったなら連続部分列である。契約: memchr の `memmem::Finder::find`（needle の最初の出現位置を返す）
  find_infix : ∀ nq name, (find nq name).isSome → nq.IsInfix name
  -- (Z1) 当たったなら、needle（照合器に渡した形）の各文字に等しい文字が haystack にある。契約: nucleo-matcher の `Matcher::fuzzy_match`（部分列の照合）
  fuzzy_chars : ∀ hs nd, (fuzzy hs nd).isSome → ∀ c ∈ nd, ∃ d ∈ hs, eqIC c d = true
  -- (Z2) 区切りに等しいとみなす文字は区切りだけ。検知器: `premise_skip_name_case_fold_creates_no_separator`
  eq_sep : ∀ c d, isSep c = true → eqIC c d = true → isSep d = true
  -- (U1) haystack の変換は元の文字列にある文字しか出さない。契約: nucleo-matcher の `chars::graphemes`（各書記素の先頭の文字を返す）
  hay_sub : ∀ s, ∀ d ∈ toU32 s, d ∈ s
  -- (U2) needle の変換は区切りを残す。検知器: `premise_skip_name_needle_keeps_separator`。既知の破れ: #1588
  needle_sep : ∀ s, hasSep s → hasSep (toU32 s)

/-- **T2 の定理**: needle が区切りを含み、名前が区切りを含まなければ、どのモードでも当たらない。
仮定 (U2) は現行の nucleo-matcher で破れている（#1588）。 -/
theorem skip_name_sound
    (find : List Char → List Char → Option Nat) (toU32 : List Char → List Char)
    (fuzzy : List Char → List Char → Option Nat) (eqIC : Char → Char → Bool)
    (hp : Premises find toU32 fuzzy eqIC)
    (m : Mode) (name nq : List Char) (hq : hasSep nq) (hn : ¬ hasSep name) :
    hits find toU32 fuzzy m name nq = false := by
  cases m with
  | pre =>
    simp only [hits]
    cases h : nq.isPrefixOf name with
    | false => rfl
    | true =>
      have hpre : nq <+: name := List.isPrefixOf_iff_prefix.mp h
      exact absurd (hasSep_of_subset (fun c hc => hpre.subset hc) hq) hn
  | sub =>
    simp only [hits]
    cases h : (find nq name).isSome with
    | false => rfl
    | true =>
      have hi := hp.find_infix nq name h
      exact absurd (hasSep_of_subset (fun c hc => hi.subset hc) hq) hn
  | fuz =>
    simp only [hits]
    cases h : (fuzzy (toU32 name) (toU32 nq)).isSome with
    | false => rfl
    | true =>
      obtain ⟨c, hc, hsep⟩ := hp.needle_sep nq hq
      obtain ⟨d, hd, heq⟩ := hp.fuzzy_chars _ _ h c hc
      exact absurd ⟨d, hp.hay_sub name d hd, hp.eq_sep c d hsep heq⟩ hn

/-- 仮定が同時に満たせる（定理が空虚に真でない）。 -/
theorem premises_satisfiable : ∃ find toU32 fuzzy eqIC, Premises find toU32 fuzzy eqIC := by
  refine ⟨fun _ _ => none, id, fun _ _ => none, fun c d => c == d, ⟨?_, ?_, ?_, ?_, ?_⟩⟩
  · intro _ _ h; simp at h
  · intro _ _ h; simp at h
  · intro c d hc h; simp at h; subst h; exact hc
  · intro s d hd; exact hd
  · intro s hs; exact hs

/-- **(U2) は外せない**: 区切りを落とす変換では、定理の結論が偽になる反例がある。
（nucleo の `graphemes` は書記素の先頭の 1 文字だけを残すので、区切りが書記素の先頭でないと落ちる。） -/
theorem needle_sep_necessary : ¬ ∀ (toU32 : List Char → List Char) (fuzzy : List Char → List Char → Option Nat),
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

