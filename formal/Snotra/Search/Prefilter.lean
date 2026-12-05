import Snotra.Search.SkipName
/-!
T3: `snotra-core/src/search/scoring.rs` のビットマスクのプレフィルタが、name / file_name の照合で当たる候補を棄却しないこと。

クエリのマスクは `norm_query` から作るが、Fuzzy の照合器が見る needle（`toU32`）は、書記素ごとの先頭の 1 文字だけである。
そのため、needle から英数字が消えることがある（#1588・#1591）。それでも棄却しないのは、次の 2 つによる。

- 非 ASCII の名前は、マスクが全ビットなので必ず通る
- ASCII の名前に当たるなら、needle に非 ASCII の字は無い。すると needle から英数字は消えておらず、その字は名前にもある

照合のモデル（`hits`）と照合器の仮定は `SkipName.lean` のものを使う。`norm` は `query::normalize_for_match`。

モデルの外に置くもの:
- `score_one_entry` がこの判定を `has_path_sep` でないときだけ使う形と、kana のマスクでも通す形
- `query_mask` を `prepare_query_plan` が `char_bitmask(norm_query)` で作る形
- 索引のマスクの列が、照合する文字列（`lower_name` / `lower_file_name`）から作られていることと、その文字列が
  `normalize_for_match` の出力であること
-/
-- 対応: snotra-core/src/search/scoring.rs latin_mask_passes cfa9ec8b97ad66ef
-- 対応: snotra-core/src/query.rs char_bitmask 3f8436eccbd3e7d0
-- 対応: snotra-core/src/query.rs name_char_mask d0658674f47bbe53
-- 対応: snotra-core/src/query.rs file_char_mask 66de8bd4d3403f99
open Snotra.SkipName
namespace Snotra.Prefilter

def isAscii (c : Char) : Bool := decide (c.toNat < 128)

/-- `char_bitmask` が 1 文字に立てるビット。（Rust は UTF-8 のバイトを見るが、非 ASCII の字のバイトは
どの範囲にも入らないので、文字で見ても同じである。） -/
def bitIdx (c : Char) : Option Nat :=
  if 97 ≤ c.toNat ∧ c.toNat ≤ 122 then some (c.toNat - 97)
  else if 48 ≤ c.toNat ∧ c.toNat ≤ 57 then some (26 + (c.toNat - 48))
  else none

def step (m : Nat) (c : Char) : Nat :=
  match bitIdx c with
  | some i => m ||| (1 <<< i)
  | none => m

/-- `query::char_bitmask`。 -/
def charBitmask (s : List Char) : Nat := s.foldl step 0

/-- `query::name_char_mask`。 -/
def nameMask (s : List Char) : Nat := if s.all isAscii then charBitmask s else 2 ^ 64 - 1

/-- `query::file_char_mask`。 -/
def fileMask : Option (List Char) → Nat
  | none => 0
  | some f => nameMask f

/-- `latin_mask_passes`。 -/
def passes (dot : Bool) (qm nm fm : Nat) : Bool :=
  (qm &&& nm) == qm || (dot && (qm &&& fm) == qm)

/-- T3 の仮定。照合器についての仮定は `SkipName.Premises` から引き継ぐ。 -/
structure PrefilterPremises {U : Type} (find : List Char → List Char → Option Nat)
    (toU32 : List Char → U) (chars : U → List Char) (fuzzy : U → U → Option Nat)
    (eqIC : Char → Char → Bool) (norm : List Char → List Char) : Prop
    extends SkipName.Premises find toU32 chars fuzzy eqIC where
  -- (A) 正規化した文字列の字どうしでは、ASCII の字に等しいとみなす字はその字自身だけ。検知器: `premise_prefilter_fold_keeps_normalized_ascii`
  eq_ascii : ∀ s t, ∀ c ∈ norm s, ∀ d ∈ norm t, isAscii d = true → eqIC c d = true → c = d
  -- (D) 英数字が needle から消えるなら、needle に非 ASCII の字が残る。検知器: `premise_prefilter_needle_drops_alnum_only_behind_non_ascii`
  needle_drop : ∀ s, (∃ c ∈ s, (bitIdx c).isSome ∧ c ∉ chars (toU32 s)) →
    ∃ e ∈ chars (toU32 s), isAscii e = false

/-! ## マスクの補題 -/

theorem testBit_fold (s : List Char) (m i : Nat) :
    (s.foldl step m).testBit i = (m.testBit i || s.any (fun c => bitIdx c == some i)) := by
  induction s generalizing m with
  | nil => simp
  | cons c r ih =>
    simp only [List.foldl_cons, ih, List.any_cons]
    cases h : bitIdx c with
    | none => simp [step, h]
    | some j =>
      simp only [step, h, Nat.testBit_or, Nat.one_shiftLeft, Nat.testBit_two_pow]
      by_cases hji : j = i
      · simp [hji]
      · have hb : (j == i) = false := by simpa using hji
        simp [hji, hb]

theorem testBit_mask (s : List Char) (i : Nat) :
    (charBitmask s).testBit i = s.any (fun c => bitIdx c == some i) := by
  simp [charBitmask, testBit_fold]

theorem bitIdx_lt {c : Char} {i : Nat} (h : bitIdx c = some i) : i < 64 := by
  unfold bitIdx at h
  split at h
  · simp at h; omega
  · split at h
    · simp at h; omega
    · simp at h

/-- 名前が非 ASCII か、クエリの英数字がすべて名前にあれば、マスクは棄却しない。 -/
theorem mask_le (nq name : List Char)
    (h : name.all isAscii = true → ∀ c ∈ nq, (bitIdx c).isSome → c ∈ name) :
    (charBitmask nq &&& nameMask name) = charBitmask nq := by
  apply Nat.eq_of_testBit_eq
  intro i
  rw [Nat.testBit_and]
  cases hq : (charBitmask nq).testBit i with
  | false => simp
  | true =>
    simp only [Bool.true_and]
    rw [testBit_mask, List.any_eq_true] at hq
    obtain ⟨c, hc, hi⟩ := hq
    have hi : bitIdx c = some i := by simpa using hi
    unfold nameMask
    split
    · rename_i hA
      rw [testBit_mask, List.any_eq_true]
      exact ⟨c, h hA c hc (by simp [hi]), by simp [hi]⟩
    · rw [Nat.testBit_two_pow_sub_one]; simpa using bitIdx_lt hi

/-! ## 定理 -/

theorem hit_mask {U : Type} {find} {toU32 : List Char → U} {chars fuzzy eqIC norm}
    (hp : PrefilterPremises find toU32 chars fuzzy eqIC norm) (m : Mode) (name q : List Char)
    (hit : hits find toU32 fuzzy m (norm name) (norm q) = true) :
    (charBitmask (norm q) &&& nameMask (norm name)) = charBitmask (norm q) := by
  apply mask_le
  intro hA c hc hb
  cases m with
  | pre => exact (List.isPrefixOf_iff_prefix.mp (by simpa [hits] using hit)).subset hc
  | sub => exact (hp.find_infix _ _ (by simpa [hits] using hit)).subset hc
  | fuz =>
    have hf : (fuzzy (toU32 (norm name)) (toU32 (norm q))).isSome := by simpa [hits] using hit
    -- needle に残る字は ASCII で、名前にそのまま現れる
    have key : ∀ e ∈ chars (toU32 (norm q)), e ∈ norm name ∧ isAscii e = true := by
      intro e he
      obtain ⟨d, hd, heq⟩ := hp.fuzzy_chars _ _ hf e he
      have hdn := hp.hay_sub _ d hd
      have hda := List.all_eq_true.mp hA d hdn
      have := hp.eq_ascii _ _ e (hp.hay_sub _ e he) d hdn hda heq
      subst this; exact ⟨hdn, hda⟩
    by_cases hin : c ∈ chars (toU32 (norm q))
    · exact (key c hin).1
    · obtain ⟨e, he, hne⟩ := hp.needle_drop _ ⟨c, hc, hb, hin⟩
      have := (key e he).2
      simp [hne] at this

/-- **T3 の定理**: name か（`.` を含むクエリなら）file_name の照合で当たる候補は、マスクの判定を通る。 -/
theorem prefilter_sound {U : Type} {find} {toU32 : List Char → U} {chars fuzzy eqIC norm}
    (hp : PrefilterPremises find toU32 chars fuzzy eqIC norm) (m : Mode) (dot : Bool)
    (name q : List Char) (file : Option (List Char))
    (hit : hits find toU32 fuzzy m (norm name) (norm q) = true ∨
      (dot = true ∧ ∃ f, file = some f ∧ hits find toU32 fuzzy m (norm f) (norm q) = true)) :
    passes dot (charBitmask (norm q)) (nameMask (norm name)) (fileMask (file.map norm)) = true := by
  rcases hit with h | ⟨hd, f, hf, h⟩
  · simp [passes, hit_mask hp m name q h]
  · simp [passes, hd, hf, fileMask, hit_mask hp m f q h]

/-- 仮定が同時に満たせる（定理が空虚に真でない）。 -/
theorem prefilterPremises_satisfiable :
    ∃ find toU32 chars fuzzy eqIC norm,
      PrefilterPremises (U := List Char) find toU32 chars fuzzy eqIC norm := by
  refine ⟨fun _ _ => none, id, id, fun _ _ => none, fun c d => c == d,
    id, ⟨⟨?_, ?_, ?_, ?_⟩, ?_, ?_⟩⟩
  · intro _ _ h; simp at h
  · intro _ _ h; simp at h
  · intro c d hc h; simp at h; subst h; exact hc
  · intro s d hd; exact hd
  · intro _ _ c _ d _ _ h; simpa using h
  · rintro s ⟨c, hc, _, hn⟩; exact absurd hc hn

/-- 部分列より粗い照合器（needle の字がすべて haystack にあれば当たる）。反例の道具。 -/
def containsAll (hs nd : List Char) : Option Nat :=
  if nd.all (fun c => hs.contains c) then some 0 else none

/-- **仮定 (D) は外せない**: ほかの仮定をすべて満たしても、needle が英数字を落として ASCII の字だけを残すと、
当たる名前を棄却する。 -/
theorem needle_drop_necessary :
    ∃ (toU32 : List Char → List Char) (norm : List Char → List Char),
      Premises (U := List Char) (fun _ _ => none) toU32 id containsAll (fun c d => c == d) ∧
      (∀ s t, ∀ c ∈ norm s, ∀ d ∈ norm t, isAscii d = true → (c == d) = true → c = d) ∧
      hits (fun _ _ => none) toU32 containsAll .fuz (norm ['x']) (norm ['x', 'a']) = true ∧
      passes false (charBitmask (norm ['x', 'a'])) (nameMask (norm ['x'])) 0 = false := by
  refine ⟨fun s => s.filter (fun c => c != 'a'), id, ⟨?_, ?_, ?_, ?_⟩, ?_, by decide, by decide⟩
  · intro _ _ h; simp at h
  · intro hs nd h c hc
    simp only [containsAll] at h
    split at h
    · rename_i hall
      exact ⟨c, by simpa using (List.all_eq_true.mp hall) c hc, by simp⟩
    · simp at h
  · intro c d hc h; simp at h; subst h; exact hc
  · intro s d hd; exact (List.mem_filter.mp hd).1
  · intro _ _ c _ d _ _ h; simpa using h

/-- **仮定 (A) は外せない**: ほかの仮定をすべて満たしても、別の ASCII の字を等しいとみなす照合器では、
当たる名前を棄却する。 -/
theorem eq_ascii_necessary :
    ∃ (fuzzy : List Char → List Char → Option Nat) (eqIC : Char → Char → Bool),
      Premises (U := List Char) (fun _ _ => none) id id fuzzy eqIC ∧
      (∀ s : List Char, (∃ c ∈ s, (bitIdx c).isSome ∧ c ∉ s) → ∃ e ∈ s, isAscii e = false) ∧
      hits (fun _ _ => none) id fuzzy .fuz ['b'] ['a'] = true ∧
      passes false (charBitmask ['a']) (nameMask ['b']) 0 = false := by
  refine ⟨fun hs nd => if hs = ['b'] ∧ nd = ['a'] then some 0 else none,
    fun c d => c == d || (c == 'a' && d == 'b'), ⟨?_, ?_, ?_, ?_⟩, ?_, by decide, by decide⟩
  · intro _ _ h; simp at h
  · intro hs nd h c hc
    split at h
    · rename_i hh
      obtain ⟨h1, h2⟩ := hh
      subst h1 h2
      simp at hc; subst hc
      exact ⟨'b', by simp, by decide⟩
    · simp at h
  · intro c d hc h
    simp at h
    rcases h with h | ⟨h1, _⟩
    · subst h; exact hc
    · subst h1; exact absurd hc (by decide)
  · intro s d hd; exact hd
  · rintro s ⟨c, hc, _, hn⟩; exact absurd hc hn

/-- **非 ASCII の名前のマスクを `charBitmask` で作ってはならない**: 定理の仮定をすべて満たしても、当たる名前を
棄却する（U+0600 の直後の字が needle から消える形・#1591）。 -/
theorem all_bits_necessary : ∃ toU32 : List Char → List Char,
    PrefilterPremises (U := List Char) (fun _ _ => none) toU32 id containsAll (fun c d => c == d) id ∧
    hits (fun _ _ => none) toU32 containsAll .fuz ['\u0600', 'x'] ['\u0600', 'a'] = true ∧
    passes false (charBitmask ['\u0600', 'a']) (charBitmask ['\u0600', 'x']) 0 = false := by
  refine ⟨fun s => if s.contains '\u0600' then ['\u0600'] else s,
    ⟨⟨?_, ?_, ?_, ?_⟩, ?_, ?_⟩, by decide, by decide⟩
  · intro _ _ h; simp at h
  · intro hs nd h c hc
    simp only [containsAll] at h
    split at h
    · rename_i hall
      exact ⟨c, by simpa using (List.all_eq_true.mp hall) c hc, by simp⟩
    · simp at h
  · intro c d hc h; simp at h; subst h; exact hc
  · intro s d hd
    dsimp only [id] at hd
    split at hd
    · rename_i hc; simp at hd; subst hd; simpa using hc
    · exact hd
  · intro _ _ c _ d _ _ h; simpa using h
  · rintro s ⟨c, hc, _, hn⟩
    dsimp only [id] at hn ⊢
    split
    · exact ⟨'\u0600', by simp, by decide⟩
    · rename_i hc'; rw [ite_eq_right hc'] at hn; exact absurd hc hn

end Snotra.Prefilter
