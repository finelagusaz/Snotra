/-!
#1631: `snotra-core/src/search/scoring.rs` の `parent_match_state` と `child_match`。

散文の論証: 「needle を最後の区切りで `h \ t` に割る。親のキー `K` に、区切りを含まない 1 段 `s` を
`push_separator` の規則で継いだキーでの `find` は、`K` での `find` と、境界の照合（needle の最後の区切りを、
親と子の間の区切りに重ねること）だけで決まる。親が needle を含めば子は同じ位置で一致し、含まなければ、
境界の手前が `h` で終わり、`s` が `t` で始まるときだけ、境界に重ねた位置で一致する」。

Rust の該当部:
- `push_separator`: 直前が区切りで終わっていなければ区切りを足す（`join`）
- `parent_match_state`: 親のキーの `find` の結果と、境界の手前（`key[..b]`・`front`）が `h` で終わるか
- `child_match`: 1 段が `t` で始まるか

製品は `parent_match_state` を通らない。状態を照合オートマトン（`search/path_store.rs` の `PathAutomaton`）から
縮めて得る（#1635）。`parent_match_state` はテストの参照実装として残り、製品の経路との一致は
`search/tests/path.rs` の `path_boundary_automaton_matches_reference_exhaustively` が全数の照合で守る。

外部の関数は変数で置く:
- `find`: memchr の `Finder::find`。要る性質（最初の出現を返す）は `Premises` に書く

`child_match` は 1 段を名前と拡張子に分けて受け取り、ASCII の大文字小文字を畳んで比べる。ここでは、継いで
小文字化した後の 1 段（正規化キーに書かれるバイト列）として置く。分け方と大文字は、`search/tests/path.rs` の
`path_boundary_matches_find_exhaustively` が実物の `find` と全数で照合する。
-/
-- 対応: snotra-core/src/search/scoring.rs parent_match_state 7b625c4996787ab5
-- 対応: snotra-core/src/search/scoring.rs child_match 216ca990eb710b31
-- 対応: snotra-core/src/index_tree.rs push_separator bdc1ea1c049b3e2d
namespace Snotra.PathBoundary

variable {α : Type} [DecidableEq α]

/-- `n` が `hay` の位置 `p` に現れる。 -/
def Occ (n hay : List α) (p : Nat) : Prop := ∃ pre post, hay = pre ++ n ++ post ∧ pre.length = p

/-- `index_tree::push_separator` で 1 段を継ぐ。 -/
def join (sep : α) (k s : List α) : List α :=
  if k.getLast? = some sep then k ++ s else k ++ sep :: s

/-- 境界の区切りの手前（Rust の `key[..b]`）。 -/
def front (sep : α) (k : List α) : List α :=
  if k.getLast? = some sep then k.dropLast else k

/-- `scoring::ParentMatch`。 -/
inductive State | found (p : Nat) | boundary (p : Nat) | miss

/-- `scoring::parent_match_state`。 -/
def state (sep : α) (find : List α → List α → Option Nat) (n h k : List α) : State :=
  match find n k with
  | some p => .found p
  | none => if h.isSuffixOf (front sep k) then .boundary ((front sep k).length - h.length) else .miss

/-- `scoring::child_match`。 -/
def child (st : State) (t s : List α) : Option Nat :=
  match st with
  | .found p => some p
  | .boundary p => if t.isPrefixOf s then some p else none
  | .miss => none

/-- 定理の仮定。外部ライブラリ（memchr）についての性質である。 -/
structure Premises (find : List α → List α → Option Nat) : Prop where
  -- (F1) 返した位置は最初の出現である。契約: memchr の `memmem::Finder::find`（needle の最初の出現位置を返す）
  find_some : ∀ n hay p, find n hay = some p → Occ n hay p ∧ ∀ q < p, ¬ Occ n hay q
  -- (F2) 出現が無いときだけ `None` を返す。契約: memchr の `memmem::Finder::find`（needle が現れなければ `None` を返す）
  find_none : ∀ n hay, find n hay = none → ∀ q, ¬ Occ n hay q

theorem front_cases (sep : α) (k : List α) : k = front sep k ∨ k = front sep k ++ [sep] := by
  unfold front
  split
  · rename_i h
    obtain ⟨ys, hys⟩ := List.getLast?_eq_some_iff.mp h
    subst hys
    right
    simp
  · exact Or.inl rfl

theorem join_eq (sep : α) (k s : List α) : join sep k s = front sep k ++ sep :: s := by
  unfold join front
  split
  · rename_i h
    obtain ⟨ys, hys⟩ := List.getLast?_eq_some_iff.mp h
    subst hys
    simp
  · rfl

omit [DecidableEq α] in
theorem occ_append {n k : List α} {q : Nat} (r : List α) (h : Occ n k q) : Occ n (k ++ r) q := by
  obtain ⟨pre, post, heq, hl⟩ := h
  exact ⟨pre, post ++ r, by simp [heq, List.append_assoc], hl⟩

omit [DecidableEq α] in
theorem occ_len {n hay : List α} {p : Nat} (h : Occ n hay p) : p + n.length ≤ hay.length := by
  obtain ⟨pre, post, heq, hl⟩ := h
  subst heq hl
  simp only [List.length_append]
  omega

/-- 親のキーでの出現は、`k`（`front` に区切りを 1 つ足したものかもしれない）での出現でもある。 -/
theorem occ_of_front (sep : α) {n k : List α} {q : Nat} (h : Occ n (front sep k) q) : Occ n k q := by
  rcases front_cases sep k with hk | hk
  · rw [hk]; exact h
  · rw [hk]; exact occ_append [sep] h

omit [DecidableEq α] in
/-- 継いだキーでの出現は、親のキーに収まるか、境界に重なる。 -/
theorem occ_split (sep : α) {F s h t : List α} {q : Nat} (hs : sep ∉ s) (ht : sep ∉ t)
    (ho : Occ (h ++ sep :: t) (F ++ sep :: s) q) :
    Occ (h ++ sep :: t) F q ∨ (h <:+ F ∧ t <+: s ∧ q = F.length - h.length) := by
  obtain ⟨pre, post, heq, hl⟩ := ho
  have heq' : F ++ sep :: s = (pre ++ h) ++ sep :: (t ++ post) := by
    simp [heq, List.append_assoc]
  rcases List.append_eq_append_iff.mp heq' with ⟨a', hc, hb⟩ | ⟨c', ha, hd⟩
  · cases a' with
    | nil =>
      simp only [List.append_nil, List.nil_append, List.cons.injEq, true_and] at hc hb
      right
      refine ⟨⟨pre, hc⟩, ⟨post, hb.symm⟩, ?_⟩
      rw [← hc, List.length_append]
      omega
    | cons x a'' =>
      simp only [List.cons_append, List.cons.injEq] at hb
      exact absurd (by rw [hb.2]; simp) hs
  · cases c' with
    | nil =>
      simp only [List.append_nil, List.nil_append, List.cons.injEq, true_and] at ha hd
      right
      refine ⟨⟨pre, ha.symm⟩, ⟨post, hd⟩, ?_⟩
      rw [ha, List.length_append]
      omega
    | cons x c'' =>
      simp only [List.cons_append, List.cons.injEq] at hd
      obtain ⟨hx, hd2⟩ := hd
      subst hx
      left
      rcases List.append_eq_append_iff.mp hd2 with ⟨a2, hc2, _⟩ | ⟨c2, ha2, hd3⟩
      · exact ⟨pre, a2, by simp [ha, hc2, List.append_assoc], hl⟩
      · cases c2 with
        | nil =>
          simp only [List.append_nil] at ha2
          exact ⟨pre, [], by simp [ha, ha2, List.append_assoc], hl⟩
        | cons y c3 =>
          simp only [List.cons_append, List.cons.injEq] at hd3
          exact absurd (by rw [ha2, ← hd3.1]; simp) ht

omit [DecidableEq α] in
/-- 境界に重なる出現。 -/
theorem occ_cross (sep : α) {F s h t : List α} (hh : h <:+ F) (htp : t <+: s) :
    Occ (h ++ sep :: t) (F ++ sep :: s) (F.length - h.length) := by
  obtain ⟨x, hx⟩ := hh
  obtain ⟨y, hy⟩ := htp
  subst hx hy
  exact ⟨x, y, by simp [List.append_assoc], by simp⟩

/-- 境界に重なる出現は、`k` に収まるか、`k` の末尾より先で終わる。 -/
theorem cross_in_k_or_past (sep : α) {k s h t : List α} (hh : h <:+ front sep k) (htp : t <+: s) :
    Occ (h ++ sep :: t) k ((front sep k).length - h.length) ∨
      k.length < (front sep k).length - h.length + (h ++ sep :: t).length := by
  have hle := hh.length_le
  rcases front_cases sep k with hk | hk
  · right
    conv => lhs; rw [hk]
    simp
    omega
  · cases t with
    | nil =>
      left
      obtain ⟨x, hx⟩ := hh
      refine ⟨x, [], ?_, ?_⟩
      · rw [hk, ← hx]; simp
      · rw [← hx]; simp
    | cons _ _ =>
      right
      conv => lhs; rw [hk]
      simp
      omega

/-- 親のキーは継いだキーの接頭辞である。 -/
theorem k_prefix (sep : α) (k s : List α) : ∃ r, front sep k ++ sep :: s = k ++ r := by
  rcases front_cases sep k with hk | hk
  · exact ⟨sep :: s, by rw [← hk]⟩
  · exact ⟨s, by conv => rhs; rw [hk]
                 simp⟩

/-- **主定理**: 子の 1 段と needle の最後の区切りより後が区切りを含まなければ、親の照合状態から求めた子の
一致の位置は、継いだキーでの `find` と等しい。 -/
theorem child_find_eq (find : List α → List α → Option Nat) (hp : Premises find) (sep : α)
    (k s h t : List α) (hs : sep ∉ s) (ht : sep ∉ t) :
    child (state sep find (h ++ sep :: t) h k) t s = find (h ++ sep :: t) (join sep k s) := by
  rw [join_eq]
  obtain ⟨r, hr⟩ := k_prefix sep k s
  -- 継いだキーでの出現は、`k` での出現か、境界に重なる出現である。
  have split' : ∀ q, Occ (h ++ sep :: t) (front sep k ++ sep :: s) q →
      Occ (h ++ sep :: t) k q ∨ (h <:+ front sep k ∧ t <+: s ∧ q = (front sep k).length - h.length) :=
    fun q ho => (occ_split sep hs ht ho).imp_left (occ_of_front sep)
  unfold state
  cases hf : find (h ++ sep :: t) k with
  | some p =>
    obtain ⟨hocc, hmin⟩ := hp.find_some _ _ _ hf
    simp only [child]
    have hoccK : Occ (h ++ sep :: t) (front sep k ++ sep :: s) p := by rw [hr]; exact occ_append r hocc
    cases hf' : find (h ++ sep :: t) (front sep k ++ sep :: s) with
    | none => exact absurd hoccK (hp.find_none _ _ hf' p)
    | some p' =>
      obtain ⟨hocc', hmin'⟩ := hp.find_some _ _ _ hf'
      congr 1
      rcases Nat.lt_trichotomy p p' with hlt | heq | hgt
      · exact absurd hoccK (hmin' p hlt)
      · exact heq
      · rcases split' p' hocc' with hk' | ⟨hh, htp, hq⟩
        · exact absurd hk' (hmin p' hgt)
        · have := occ_len hocc
          rcases cross_in_k_or_past sep hh htp with hk' | hpast
          · rw [← hq] at hk'; exact absurd hk' (hmin p' hgt)
          · rw [← hq] at hpast; omega
  | none =>
    have hnk := hp.find_none _ _ hf
    have cross : ∀ q, Occ (h ++ sep :: t) (front sep k ++ sep :: s) q →
        h <:+ front sep k ∧ t <+: s ∧ q = (front sep k).length - h.length := by
      intro q ho
      rcases split' q ho with hk' | hc
      · exact absurd hk' (hnk q)
      · exact hc
    simp only
    by_cases hsuf : h.isSuffixOf (front sep k) = true
    · simp only [hsuf, ite_true, child]
      by_cases hpre : t.isPrefixOf s = true
      · simp only [hpre, ite_true]
        have hh := List.isSuffixOf_iff_suffix.mp hsuf
        have htp := List.isPrefixOf_iff_prefix.mp hpre
        cases hf' : find (h ++ sep :: t) (front sep k ++ sep :: s) with
        | none => exact absurd (occ_cross sep hh htp) (hp.find_none _ _ hf' _)
        | some p' => exact congrArg some (cross p' (hp.find_some _ _ _ hf').1).2.2.symm
      · simp only [hpre]
        cases hf' : find (h ++ sep :: t) (front sep k ++ sep :: s) with
        | none => rfl
        | some p' =>
          have := (cross p' (hp.find_some _ _ _ hf').1).2.1
          exact absurd (List.isPrefixOf_iff_prefix.mpr this) hpre
    · simp only [hsuf, child]
      cases hf' : find (h ++ sep :: t) (front sep k ++ sep :: s) with
      | none => rfl
      | some p' =>
        have := (cross p' (hp.find_some _ _ _ hf').1).1
        exact absurd (List.isSuffixOf_iff_suffix.mpr this) hsuf

/-- 最初の出現を返す `find` の実装（仮定が同時に満たせることを示すためだけに使う）。 -/
def firstOcc (n : List α) : List α → Option Nat
  | [] => if n.isPrefixOf [] then some 0 else none
  | x :: r => if n.isPrefixOf (x :: r) then some 0 else (firstOcc n r).map (· + 1)

omit [DecidableEq α] in
theorem occ_zero {n hay : List α} : Occ n hay 0 ↔ n <+: hay := by
  constructor
  · rintro ⟨pre, post, heq, hl⟩
    rw [List.length_eq_zero_iff] at hl
    subst hl
    exact ⟨post, by simp [heq]⟩
  · rintro ⟨post, hpost⟩
    exact ⟨[], post, by simp [hpost], rfl⟩

omit [DecidableEq α] in
theorem occ_succ {n : List α} {x : α} {r : List α} {q : Nat} :
    Occ n (x :: r) (q + 1) ↔ Occ n r q := by
  constructor
  · rintro ⟨pre, post, heq, hl⟩
    cases pre with
    | nil => simp at hl
    | cons y pre' =>
      simp only [List.cons_append, List.cons.injEq] at heq
      exact ⟨pre', post, heq.2, by simpa using hl⟩
  · rintro ⟨pre, post, heq, hl⟩
    exact ⟨x :: pre, post, by simp [heq], by simp [hl]⟩

theorem firstOcc_spec (n : List α) : ∀ hay,
    (∀ p, firstOcc n hay = some p → Occ n hay p ∧ ∀ q < p, ¬ Occ n hay q) ∧
      (firstOcc n hay = none → ∀ q, ¬ Occ n hay q)
  | [] => by
    unfold firstOcc
    by_cases hn : n.isPrefixOf [] = true
    · simp only [hn, ite_true]
      refine ⟨fun p hp => ?_, fun h => by simp at h⟩
      cases hp
      exact ⟨occ_zero.mpr (List.isPrefixOf_iff_prefix.mp hn), fun q hq => absurd hq (Nat.not_lt_zero _)⟩
    · simp only [Bool.not_eq_true] at hn
      simp only [hn, Bool.false_eq_true, ite_false]
      refine ⟨fun p hp => by simp at hp, fun _ q ho => ?_⟩
      have hlen : n.length = 0 := by
        have := occ_len ho
        simp only [List.length_nil] at this
        omega
      have hn0 : n = [] := List.eq_nil_of_length_eq_zero hlen
      subst hn0
      simp at hn
  | x :: r => by
    have ih := firstOcc_spec n r
    unfold firstOcc
    by_cases hn : n.isPrefixOf (x :: r) = true
    · simp only [hn, ite_true]
      refine ⟨fun p hp => ?_, fun h => by simp at h⟩
      cases hp
      exact ⟨occ_zero.mpr (List.isPrefixOf_iff_prefix.mp hn), fun q hq => absurd hq (Nat.not_lt_zero _)⟩
    · simp only [Bool.not_eq_true] at hn
      simp only [hn, Bool.false_eq_true, ite_false]
      have not0 : ¬ Occ n (x :: r) 0 := fun h => by simp [List.isPrefixOf_iff_prefix.mpr (occ_zero.mp h)] at hn
      refine ⟨fun p hp => ?_, fun h q => ?_⟩
      · cases hr : firstOcc n r with
        | none => simp [hr] at hp
        | some p' =>
          simp only [hr, Option.map_some, Option.some.injEq] at hp
          subst hp
          obtain ⟨ho, hmin⟩ := ih.1 p' hr
          refine ⟨occ_succ.mpr ho, fun q hq => ?_⟩
          cases q with
          | zero => exact not0
          | succ q' => exact fun h => hmin q' (by omega) (occ_succ.mp h)
      · cases hr : firstOcc n r with
        | some _ => simp [hr] at h
        | none =>
          cases q with
          | zero => exact not0
          | succ q' => exact fun ho => ih.2 hr q' (occ_succ.mp ho)

/-- 仮定が同時に満たせる（定理が空虚に真でない）。 -/
theorem premises_satisfiable : Premises (α := α) (fun n hay => firstOcc n hay) :=
  ⟨fun n hay p h => (firstOcc_spec n hay).1 p h, fun n hay h => (firstOcc_spec n hay).2 h⟩

/-- **1 段が区切りを含まない前提は外せない**: 1 段に区切りがあれば、親の照合状態は子の一致を見落とす。 -/
theorem sep_free_segment_necessary (find : List Char → List Char → Option Nat) (hp : Premises find) :
    child (state '\\' find ('\\' :: ['b']) [] ['a']) ['b'] ['\\', 'b'] ≠
      find ('\\' :: ['b']) (join '\\' ['a'] ['\\', 'b']) := by
  have hk : find ['\\', 'b'] ['a'] = none := by
    cases hf : find ['\\', 'b'] ['a'] with
    | none => rfl
    | some p => have := occ_len (hp.find_some _ _ _ hf).1; simp at this
  have hocc : Occ ['\\', 'b'] (join '\\' ['a'] ['\\', 'b']) 2 :=
    ⟨['a', '\\'], [], by decide, rfl⟩
  have hfound : find ['\\', 'b'] (join '\\' ['a'] ['\\', 'b']) ≠ none :=
    fun h => hp.find_none _ _ h 2 hocc
  intro heq
  apply hfound
  rw [← heq]
  simp [state, hk, child, front]

end Snotra.PathBoundary
