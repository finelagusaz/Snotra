/-!
T2: `snotra-core/src/search/scoring.rs` の `skip_name`。

散文の論証: 「区切りを含む needle は、区切りを含まない名前に当たりえない——Fuzzy は部分列、Prefix は接頭辞、
Substring は連続一致を要求する。どれも needle の各文字が名前に現れることを要求するので、name/file_name の
照合は証明として飛ばせる」。区切りを見る needle は、Fuzzy の照合器へ渡す形（`toU32 nq`）である。

Rust の該当部（`match_score_single_cached`）:
- Prefix: `lower_name.starts_with(norm_query)`
- Substring: `Finder::new(norm_query).find(lower_name)`（memchr）
- Fuzzy: `Matcher::fuzzy_match(utf32_haystack(lower_name), Utf32String::from(norm_query))`（nucleo）

外部の関数は変数で置く:
- `find`: memchr の `Finder::find`
- `U`: nucleo の `Utf32Str`。**中身の見えない型として置く**——照合の結果は字の列だけでは決まらない（`x` と
  `x` + U+0302 は字の列が同じだが、ASCII の名前に対する結果が違う）
- `toU32`: nucleo の `Utf32String::from`（＝ `utf32_haystack`。一致は Rust のテストが固定）
- `chars`: `Utf32Str::chars`
- `fuzzy`: nucleo の `fuzzy_match`。`fuzzy_match_score` は照合器の前に部分列の判定を置くが、値は照合器と同じなので
  （`FuzzyGuard.lean` の `guard_exact`）、ここでは写さない
- `eqIC`: nucleo が文字を比べる規則。`matcher_config` が `ignore_case` と `normalize` を切るので、等号である
  （仮定 (E)。大文字小文字は照合の入口の `normalize_for_match` が畳む・#1593）

要る性質は `Premises` に書く（注記の書式は `formal/CLAUDE.md`）。

kana の照合（#1634）は系 `skip_kana_sound` が持つ。Rust の該当部は `kana_substring_score`
（`Finder::new(kana_query).find(kana_lower_name)`）で、仮定は (S) だけを使う。照合器へ渡す kana のクエリは
`to_kana(norm_query)`（wana_kana）なので、`toKana` も中身の見えない変数に置く。kana の名前が区切りを含まない
ことは仮定に置かない——`any_name_has_path_sep` が kana の列も構築時に測る（`names_have_path_sep`）。

呼び出しの形は指紋に入れない——`score_one_entry` が `skips_name_match` の真で name/file_name の照合を、
`skips_kana_match` の真で kana の照合を飛ばす形と、`prepare_query_plan` が `matcher_inputs` へ `norm_query` を、
`kana_matcher_inputs` へ kana のクエリを渡す形である（大きな関数を丸ごと数えると、定理と無関係な変更でも
赤になる）。
-/
-- 対応: snotra-core/src/search/scoring.rs match_score_single_cached 14e7b2aa4d9918ce
-- 対応: snotra-core/src/search/scoring.rs fuzzy_match_score 8657a87aa88b3d25
-- 対応: snotra-core/src/search/scoring.rs matcher_config fd77c4c99346cbcc
-- 対応: snotra-core/src/search/query_plan.rs matcher_inputs 00a39e855940eb8d
-- 対応: snotra-core/src/search/scoring.rs utf32_haystack 9341a188d4c28788
-- 対応: snotra-core/src/search/scoring.rs skips_name_match 69923b85acb0c111
-- 対応: snotra-core/src/search/scoring.rs skips_kana_match 3d1178e43a6d9cfc
-- 対応: snotra-core/src/search/scoring.rs kana_substring_score f7fe6b747dda93d5
-- 対応: snotra-core/src/search/query_plan.rs kana_matcher_inputs f333517adf87a164
-- 対応: snotra-core/src/search.rs names_have_path_sep b7b2e218424075f0
-- 対応: snotra-core/src/query.rs contains_path_sep 4900087808b64d66
-- 対応: snotra-core/src/query.rs is_path_sep a5f8db498ef67c30
namespace Snotra.SkipName

def isSep (c : Char) : Bool := c == '\\' || c == '/' || c == '¥'

/-- `query::contains_path_sep`。 -/
def hasSep (s : List Char) : Prop := ∃ c ∈ s, isSep c = true

inductive Mode | pre | sub | fuz

/-- `match_score_single_cached` の「当たったか」だけを写したもの。`Prefilter.lean` も使うので、このファイルの指紋が
赤になったら両方を読み直す。 -/
def hits {U : Type} (find : List Char → List Char → Option Nat) (toU32 : List Char → U)
    (fuzzy : U → U → Option Nat) (m : Mode) (name nq : List Char) : Bool :=
  match m with
  | .pre => nq.isPrefixOf name
  | .sub => (find nq name).isSome
  | .fuz => (fuzzy (toU32 name) (toU32 nq)).isSome

theorem hasSep_of_subset {l1 l2 : List Char} (h : ∀ c ∈ l1, c ∈ l2) (hs : hasSep l1) :
    hasSep l2 := by
  obtain ⟨c, hc, hsep⟩ := hs
  exact ⟨c, h c hc, hsep⟩

/-- T2 の仮定。外部ライブラリ（memchr・nucleo-matcher）についての性質である。 -/
structure Premises {U : Type} (find : List Char → List Char → Option Nat) (toU32 : List Char → U)
    (chars : U → List Char) (fuzzy : U → U → Option Nat) (eqIC : Char → Char → Bool) : Prop where
  -- (S) 見つかったなら連続部分列である。契約: memchr の `memmem::Finder::find`（needle の最初の出現位置を返す）
  find_infix : ∀ nq name, (find nq name).isSome → nq.IsInfix name
  -- (Z1) 当たったなら、needle（照合器に渡した形）の各文字に等しい文字が haystack にある。契約: nucleo-matcher の `Matcher::fuzzy_match`（部分列の照合）
  fuzzy_chars : ∀ hs nd, (fuzzy hs nd).isSome → ∀ c ∈ chars nd, ∃ d ∈ chars hs, eqIC c d = true
  -- (E) 照合器は文字を等号で比べる（大文字小文字を畳まない）。検知器: `premise_fuzzy_matcher_compares_without_case_folding`（単純ケースフォールディングが字を変える全コードポイントで、畳んだ字どうしが当たらないことを測る）
  eq_exact : ∀ c d, eqIC c d = true → c = d
  -- (U1) haystack と needle の変換は、元の文字列にある文字しか出さない。契約: nucleo-matcher の `chars::graphemes`（各書記素の先頭の文字を返す）
  hay_sub : ∀ s, ∀ d ∈ chars (toU32 s), d ∈ s

/-- **T2 の定理**: 照合器へ渡す needle（`toU32 nq`）の字が区切りを含み、名前が区切りを含まなければ、
どのモードでも当たらない。 -/
theorem skip_name_sound {U : Type}
    (find : List Char → List Char → Option Nat) (toU32 : List Char → U)
    (chars : U → List Char) (fuzzy : U → U → Option Nat) (eqIC : Char → Char → Bool)
    (hp : Premises find toU32 chars fuzzy eqIC)
    (m : Mode) (name nq : List Char) (hq : hasSep (chars (toU32 nq))) (hn : ¬ hasSep name) :
    hits find toU32 fuzzy m name nq = false := by
  have hnq : hasSep nq := hasSep_of_subset (hp.hay_sub nq) hq
  cases m with
  | pre =>
    simp only [hits]
    cases h : nq.isPrefixOf name with
    | false => rfl
    | true =>
      have hpre : nq <+: name := List.isPrefixOf_iff_prefix.mp h
      exact absurd (hasSep_of_subset (fun c hc => hpre.subset hc) hnq) hn
  | sub =>
    simp only [hits]
    cases h : (find nq name).isSome with
    | false => rfl
    | true =>
      have hi := hp.find_infix nq name h
      exact absurd (hasSep_of_subset (fun c hc => hi.subset hc) hnq) hn
  | fuz =>
    simp only [hits]
    cases h : (fuzzy (toU32 name) (toU32 nq)).isSome with
    | false => rfl
    | true =>
      obtain ⟨c, hc, hsep⟩ := hq
      obtain ⟨d, hd, heq⟩ := hp.fuzzy_chars _ _ h c hc
      have hcd := hp.eq_exact c d heq
      subst hcd
      exact absurd ⟨c, hp.hay_sub name c hd, hsep⟩ hn

/-- 仮定が同時に満たせる（定理が空虚に真でない）。 -/
theorem premises_satisfiable : ∃ find toU32 chars fuzzy eqIC,
    Premises (U := List Char) find toU32 chars fuzzy eqIC := by
  refine ⟨fun _ _ => none, id, id, fun _ _ => none, fun c d => c == d, ⟨?_, ?_, ?_, ?_⟩⟩
  · intro _ _ h; simp at h
  · intro _ _ h; simp at h
  · intro c d h; simpa using h
  · intro s d hd; exact hd

/-- **仮定 (E) は外せない**: ほかの仮定を満たしても、区切りを別の字に等しいとみなす照合器では、区切りを含む
needle が区切りを含まない名前に当たる。 -/
theorem eq_exact_necessary :
    ∃ (fuzzy : List Char → List Char → Option Nat) (eqIC : Char → Char → Bool),
      (∀ hs nd, (fuzzy hs nd).isSome → ∀ c ∈ nd, ∃ d ∈ hs, eqIC c d = true) ∧
      hasSep ['/'] ∧ ¬ hasSep ['x'] ∧
      hits (fun _ _ => none) id fuzzy .fuz ['x'] ['/'] = true := by
  refine ⟨fun hs nd => if hs = ['x'] ∧ nd = ['/'] then some 0 else none,
    fun c d => c == d || (c == '/' && d == 'x'), ?_, ⟨'/', by simp, by decide⟩, ?_, by decide⟩
  · intro hs nd h c hc
    dsimp only at h
    split at h
    · rename_i hh
      obtain ⟨h1, h2⟩ := hh
      subst h1 h2
      simp at hc; subst hc
      exact ⟨'x', by simp, by decide⟩
    · simp at h
  · rintro ⟨c, hc, hs⟩
    simp at hc; subst hc
    exact absurd hs (by decide)

/-- **区切りは `nq` ではなく `toU32 nq` で見る**: `nq` で見ると、区切りを落とす変換で結論が偽になる反例がある。
（nucleo の `graphemes` は書記素の先頭の 1 文字だけを残すので、区切りが書記素の先頭でないと落ちる・#1588。） -/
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

/-- **T2 の系（kana・#1634）**: kana の照合器へ渡す kana のクエリ（`toKana nq`）が区切りを含み、kana の名前が
区切りを含まなければ、kana の照合は当たらない。区切りは `nq` ではなく `toKana nq` で見る（`kana_sep_necessary`）。 -/
theorem skip_kana_sound {U : Type}
    (find : List Char → List Char → Option Nat) (toU32 : List Char → U)
    (chars : U → List Char) (fuzzy : U → U → Option Nat) (eqIC : Char → Char → Bool)
    (hp : Premises find toU32 chars fuzzy eqIC)
    (toKana : List Char → List Char) (kanaName nq : List Char)
    (hq : hasSep (toKana nq)) (hn : ¬ hasSep kanaName) :
    (find (toKana nq) kanaName).isSome = false := by
  cases h : (find (toKana nq) kanaName).isSome with
  | false => rfl
  | true =>
    have hi := hp.find_infix (toKana nq) kanaName h
    exact absurd (hasSep_of_subset (fun c hc => hi.subset hc) hq) hn

/-- **kana の区切りは `nq` ではなく `toKana nq` で見る**: `nq` で見ると、区切りを別の字へ写す変換で結論が偽に
なる反例がある（wana_kana は `/` を `・` へ写す。`a/i` → `あ・い`）。 -/
theorem kana_sep_necessary : ¬ ∀ (toKana : List Char → List Char)
    (find : List Char → List Char → Option Nat),
    (∀ nq name, (find nq name).isSome → nq.IsInfix name) →
    ∀ kanaName nq, hasSep nq → ¬ hasSep kanaName → (find (toKana nq) kanaName).isSome = false := by
  intro h
  -- 区切りを別の字へ写す変換と、等しいときだけ当たる照合器（(S) を満たす）。
  let toKana : List Char → List Char := fun s => s.map (fun c => if c = '/' then '・' else c)
  let find : List Char → List Char → Option Nat := fun n hs => if n = hs then some 0 else none
  have h1 : ∀ nq name, (find nq name).isSome → nq.IsInfix name := by
    intro nq name hsome
    simp only [find] at hsome
    split at hsome
    · rename_i he
      subst he
      exact List.infix_refl _
    · simp at hsome
  have hnq : hasSep ['/'] := ⟨'/', by simp, by decide⟩
  have hkn : ¬ hasSep ['・'] := by
    rintro ⟨c, hc, hs⟩
    simp at hc
    subst hc
    exact absurd hs (by decide)
  have := h toKana find h1 ['・'] ['/'] hnq hkn
  revert this
  decide

end Snotra.SkipName

