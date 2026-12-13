import Snotra.Search.SkipName
/-!
#1668: `snotra-core/src/search/scoring.rs` の `fuzzy_match_score` が照合器の前に置く判定が、結果を変えないこと。

散文の論証: 「照合器が当たりを返すなら、needle の字は照合器の haystack に順に現れる。照合器の haystack の字は
元の文字列の字の部分列である。ASCII の needle なら、字の列で部分列であることと、元の文字列のバイト列で部分列で
あることは同じである。ゆえに、バイト列の部分列でない候補を照合器へ渡さずに外れとしてよい」。

Rust の該当部（`fuzzy_match_score`）:
- `if let Utf32Str::Ascii(n) = needle && !is_byte_subsequence(n, haystack.as_bytes()) { return None; }`
- その後に `Matcher::fuzzy_match(utf32_haystack(haystack), needle)`（nucleo）

外部の関数は変数で置く（`U`・`toU32`・`chars`・`fuzzy`・`eqIC` は `SkipName.lean` と同じ）:
- `isAsciiU`: needle が `Utf32Str::Ascii` か
- `bsub`: `is_byte_subsequence(n, haystack.as_bytes())`。Rust はバイトを見るので、字の列との関係は仮定 (B) に置く。
  (B) は needle を `Utf32String::from` で組む（`matcher_inputs`）ことに乗る——`Utf32Str::new` は非 ASCII のバイトを
  含む `Ascii` を返すことがあり、そのとき (B) は偽になる

`SkipName.lean` と `Prefilter.lean` のモデルは、照合器（`fuzzy`）だけを写す。この判定はそれと同じ値を返す
（`guard_exact`）ので、あちらのモデルは判定を写さなくてよい。
-/
-- 対応: snotra-core/src/search/scoring.rs fuzzy_match_score 3ab543d1f0a7b9fa
-- 対応: snotra-core/src/search/scoring.rs is_byte_subsequence 05200b0abd5085c8
-- 対応: snotra-core/src/search/scoring.rs utf32_haystack 9341a188d4c28788
-- 対応: snotra-core/src/search/scoring.rs matcher_config fd77c4c99346cbcc
-- 対応: snotra-core/src/search/query_plan.rs matcher_inputs 00a39e855940eb8d
open Snotra.SkipName
namespace Snotra.FuzzyGuard

/-- `a` の字が、`r` で等しいとみなす字として、`l` に順に現れる（連続でなくてよい）。 -/
inductive SubseqBy (r : Char → Char → Bool) : List Char → List Char → Prop
  | nil (l : List Char) : SubseqBy r [] l
  | skip {a l : List Char} (d : Char) : SubseqBy r a l → SubseqBy r a (d :: l)
  | cons {a l : List Char} {c d : Char} : r c d = true → SubseqBy r a l → SubseqBy r (c :: a) (d :: l)

/-- 比べ方が等号なら、`SubseqBy` は部分列である。 -/
theorem sublist_of_subseqBy {r : Char → Char → Bool} (hr : ∀ c d, r c d = true → c = d)
    {a l : List Char} (h : SubseqBy r a l) : a.Sublist l := by
  induction h with
  | nil l => exact List.nil_sublist l
  | skip d _ ih => exact ih.cons d
  | @cons a l c d hcd _ ih =>
    have := hr c d hcd
    subst this
    exact ih.cons_cons c

/-- `fuzzy_match_score` を写したもの。 -/
def guarded {U : Type} (toU32 : List Char → U) (fuzzy : U → U → Option Nat) (isAsciiU : U → Bool)
    (bsub : U → List Char → Bool) (s : List Char) (nd : U) : Option Nat :=
  if isAsciiU nd = true ∧ bsub nd s = false then none else fuzzy (toU32 s) nd

/-- 主定理（`guard_exact`）の仮定。照合器についての仮定 (E) は `SkipName.Premises` から引き継ぐ（証明が使うのは (E) だけで、
残りの (S)(Z1)(U1) は引き継ぐ形のために要求される。どれも (Z2)(U2) より弱い）。 -/
structure Premises {U : Type} (find : List Char → List Char → Option Nat) (toU32 : List Char → U)
    (chars : U → List Char) (fuzzy : U → U → Option Nat) (eqIC : Char → Char → Bool)
    (isAsciiU : U → Bool) (bsub : U → List Char → Bool) : Prop
    extends SkipName.Premises find toU32 chars fuzzy eqIC where
  -- (Z2) 当たったなら、needle の字が順に haystack の字に等しい（(Z1) の順序つき）。契約: nucleo-matcher の `Matcher::fuzzy_match`（部分列の照合。needle の字を haystack の中で順に当てる）
  fuzzy_subseq : ∀ hs nd, (fuzzy hs nd).isSome → SubseqBy eqIC (chars nd) (chars hs)
  -- (U2) haystack の変換は、元の文字列の字の部分列を出す（(U1) の順序つき）。契約: nucleo-matcher の `chars::graphemes`（各書記素の先頭の文字を、書記素の順に返す）
  hay_sublist : ∀ s, (chars (toU32 s)).Sublist s
  -- (B) `Utf32String::from` で組んだ ASCII の needle の字が元の文字列の字の部分列なら、バイト列でも部分列である。検知器: `premise_ascii_needle_char_subsequence_is_byte_subsequence`（`Utf32String::from` で組んだ ASCII の needle と非 ASCII を含む名前で、字の部分列なら `is_byte_subsequence` が真であることを測る）
  bsub_complete : ∀ nd s, isAsciiU nd = true → (chars nd).Sublist s → bsub nd s = true

/-- **この定理**: 照合器の前の判定は、照合器の結果を変えない。 -/
theorem guard_exact {U : Type}
    (find : List Char → List Char → Option Nat) (toU32 : List Char → U)
    (chars : U → List Char) (fuzzy : U → U → Option Nat) (eqIC : Char → Char → Bool)
    (isAsciiU : U → Bool) (bsub : U → List Char → Bool)
    (hp : Premises find toU32 chars fuzzy eqIC isAsciiU bsub) (s : List Char) (nd : U) :
    guarded toU32 fuzzy isAsciiU bsub s nd = fuzzy (toU32 s) nd := by
  unfold guarded
  split
  · rename_i h
    obtain ⟨ha, hb⟩ := h
    cases hf : fuzzy (toU32 s) nd with
    | none => rfl
    | some v =>
      have hs : (fuzzy (toU32 s) nd).isSome := by simp [hf]
      have h1 := sublist_of_subseqBy hp.eq_exact (hp.fuzzy_subseq _ _ hs)
      have h2 := hp.bsub_complete nd s ha (h1.trans (hp.hay_sublist s))
      simp [hb] at h2
  · rfl

/-- 仮定が同時に満たせる（定理が空虚に真でない）。 -/
theorem premises_satisfiable : ∃ find toU32 chars fuzzy eqIC isAsciiU bsub,
    Premises (U := List Char) find toU32 chars fuzzy eqIC isAsciiU bsub := by
  refine ⟨fun _ _ => none, id, id, fun _ _ => none, fun c d => c == d, fun _ => true,
    fun nd s => nd.isSublist s, ⟨⟨?_, ?_, ?_, ?_⟩, ?_, ?_, ?_⟩⟩
  · intro _ _ h; simp at h
  · intro _ _ h; simp at h
  · intro c d h; simpa using h
  · intro s d hd; exact hd
  · intro _ _ h; simp at h
  · intro s; exact List.Sublist.refl s
  · intro nd s _ h; exact List.isSublist_iff_sublist.mpr h

/-- **仮定 (Z2) は (Z1) へ弱められない**: needle の字が haystack に在るだけで当てる（順序を見ない）照合器では、
判定が当たりを落とす。 -/
theorem fuzzy_subseq_necessary :
    ∃ fuzzy : List Char → List Char → Option Nat,
      (∀ hs nd, (fuzzy hs nd).isSome → ∀ c ∈ nd, c ∈ hs) ∧
      guarded id fuzzy (fun _ => true) (fun nd s => nd.isSublist s) ['a', 'b'] ['b', 'a'] ≠
        fuzzy ['a', 'b'] ['b', 'a'] := by
  refine ⟨fun hs nd => if nd.all (fun c => hs.contains c) then some 0 else none, ?_, by decide⟩
  intro hs nd h c hc
  dsimp only at h
  split at h
  · rename_i hall
    have := List.all_eq_true.mp hall c hc
    simpa using this
  · simp at h

/-- **仮定 (U2) は (U1) へ弱められない**: 元の文字列の字しか出さなくても、順序を入れ替える haystack の変換では、
判定が当たりを落とす。 -/
theorem hay_sublist_necessary :
    ∃ fuzzy : List Char → List Char → Option Nat,
      (∀ hs nd, (fuzzy hs nd).isSome → nd.Sublist hs) ∧
      (∀ s : List Char, ∀ d ∈ s.reverse, d ∈ s) ∧
      guarded List.reverse fuzzy (fun _ => true) (fun nd s => nd.isSublist s) ['b', 'a'] ['a', 'b'] ≠
        fuzzy (List.reverse ['b', 'a']) ['a', 'b'] := by
  refine ⟨fun hs nd => if nd.isSublist hs then some 0 else none, ?_, ?_, by decide⟩
  · intro hs nd h
    dsimp only at h
    split at h
    · rename_i hsub; exact List.isSublist_iff_sublist.mp hsub
    · simp at h
  · intro s d hd; exact List.mem_reverse.mp hd

end Snotra.FuzzyGuard
