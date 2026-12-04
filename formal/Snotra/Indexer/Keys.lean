/-!
T1: `snotra-core/src/indexer/keys.rs` の `normalize_file_name_key_into` が偽陰性を出さないこと。

Rust の該当部:
- `normalize_entry_key_into`: `trim` → ASCII なら（`/`→`\` の後に `make_ascii_lowercase`）、
  そうでなければ 1 文字ずつ（`/` なら `\`、他は `to_lowercase`）。
- `normalize_file_name_key_into`: `trim` → `rfind(['\\', '/'])` の後ろ → `normalize_entry_key_into`。

外部の関数（`char::is_whitespace` = `ws`、`char::to_lowercase` = `lower`）は変数で置き、
要る性質は定理の仮定に書く。
-/
namespace Snotra.PathKey

/-- `str::trim`。 -/
def trim (ws : Char → Bool) (s : List Char) : List Char :=
  ((s.dropWhile ws).reverse.dropWhile ws).reverse

def isRawSep (c : Char) : Bool := c == '\\' || c == '/'

/-- `rfind(['\\', '/'])` より後ろ（区切りが無ければ全体）。 -/
def seg (s : List Char) : List Char :=
  (s.reverse.takeWhile (fun c => !isRawSep c)).reverse

/-- `u8::to_ascii_lowercase`。 -/
def asciiLower (c : Char) : Char :=
  if 'A' ≤ c ∧ c ≤ 'Z' then Char.ofNat (c.toNat + 32) else c

/-- 1 文字ずつの経路。 -/
def f (lower : Char → List Char) (c : Char) : List Char :=
  if c = '/' then ['\\'] else lower c

/-- ASCII 高速路。 -/
def fast (t : List Char) : List Char :=
  t.map (fun c => asciiLower (if c = '/' then '\\' else c))

def normKey (ws : Char → Bool) (lower : Char → List Char) (s : List Char) : List Char :=
  let t := trim ws s
  if t.all (fun c => decide (c.toNat < 128)) then fast t else t.flatMap (f lower)

def fileKey (ws : Char → Bool) (lower : Char → List Char) (s : List Char) : List Char :=
  normKey ws lower (seg (trim ws s))

/-- キー側の末尾セグメント（キーの区切りは `\` だけ）。証明の道具。 -/
def segBs (s : List Char) : List Char :=
  (s.reverse.takeWhile (fun c => c != '\\')).reverse

/-! ## 一般の補題 -/

theorem reverse_flatMap {α β} (g : α → List β) (l : List α) :
    (l.flatMap g).reverse = l.reverse.flatMap (fun x => (g x).reverse) := by
  induction l with
  | nil => simp
  | cons x r ih => simp [List.flatMap_cons, List.reverse_append, ih, List.flatMap_append]

/-- 各文字の像が「空白なら全部空白、非空白なら空でなく全部非空白」なら、
`dropWhile` は像の外へ出せる。 -/
theorem dropWhile_flatMap (p : Char → Bool) (g : Char → List Char)
    (hP : ∀ c, p c = true → ∀ d ∈ g c, p d = true)
    (hN : ∀ c, p c = false → g c ≠ [] ∧ ∀ d ∈ g c, p d = false) (y : List Char) :
    (y.flatMap g).dropWhile p = (y.dropWhile p).flatMap g := by
  induction y with
  | nil => simp
  | cons c r ih =>
    cases hc : p c with
    | true =>
      have hall : ∀ d ∈ g c, p d = true := hP c hc
      have key : ∀ (l1 l2 : List Char), (∀ d ∈ l1, p d = true) →
          (l1 ++ l2).dropWhile p = l2.dropWhile p := by
        intro l1 l2 h1
        induction l1 with
        | nil => simp
        | cons d t iht =>
          simp [h1 d (by simp), iht (fun e he => h1 e (by simp [he]))]
      simp [List.flatMap_cons, hc, key _ _ hall, ih]
    | false =>
      obtain ⟨hne, hall⟩ := hN c hc
      obtain ⟨d, t, hdt⟩ : ∃ d t, g c = d :: t := by
        cases h : g c with
        | nil => exact absurd h hne
        | cons d t => exact ⟨d, t, rfl⟩
      have hd : p d = false := hall d (by simp [hdt])
      simp [List.flatMap_cons, hc, hdt, hd]

theorem trim_flatMap (ws : Char → Bool) (g : Char → List Char)
    (hP : ∀ c, ws c = true → ∀ d ∈ g c, ws d = true)
    (hN : ∀ c, ws c = false → g c ≠ [] ∧ ∀ d ∈ g c, ws d = false) (y : List Char) :
    trim ws (y.flatMap g) = (trim ws y).flatMap g := by
  have hP' : ∀ c, ws c = true → ∀ d ∈ (g c).reverse, ws d = true := by
    intro c hc d hd; exact hP c hc d (List.mem_reverse.mp hd)
  have hN' : ∀ c, ws c = false → (g c).reverse ≠ [] ∧ ∀ d ∈ (g c).reverse, ws d = false := by
    intro c hc
    obtain ⟨h1, h2⟩ := hN c hc
    exact ⟨by simpa using h1, fun d hd => h2 d (List.mem_reverse.mp hd)⟩
  unfold trim
  rw [dropWhile_flatMap ws g hP hN, reverse_flatMap,
    dropWhile_flatMap ws (fun x => (g x).reverse) hP' hN', reverse_flatMap]
  simp

/-- 像が `\` を含むのは区切りの文字だけで、区切りの像は `['\\']` なら、
キーの末尾セグメントは元の末尾セグメントの像である。 -/
theorem takeWhile_flatMap (g : Char → List Char)
    (hSep : ∀ c, isRawSep c = true → g c = ['\\'])
    (hNo : ∀ c, isRawSep c = false → '\\' ∉ g c) (z : List Char) :
    (z.flatMap g).takeWhile (fun c => c != '\\') =
      (z.takeWhile (fun c => !isRawSep c)).flatMap g := by
  induction z with
  | nil => simp
  | cons c r ih =>
    cases hc : isRawSep c with
    | true => simp [List.flatMap_cons, hc, hSep c hc]
    | false =>
      have key : ∀ (l1 l2 : List Char), '\\' ∉ l1 →
          (l1 ++ l2).takeWhile (fun c => c != '\\') = l1 ++ l2.takeWhile (fun c => c != '\\') := by
        intro l1 l2 h1
        induction l1 with
        | nil => simp
        | cons d t iht =>
          have hd : d ≠ '\\' := fun h => h1 (by simp [h])
          have ht : '\\' ∉ t := fun h => h1 (by simp [h])
          simp [hd, iht ht]
      simp [List.flatMap_cons, hc, key _ _ (hNo c hc), ih]

theorem segBs_flatMap (g : Char → List Char)
    (hSep : ∀ c, isRawSep c = true → g c = ['\\'])
    (hNo : ∀ c, isRawSep c = false → '\\' ∉ g c) (x : List Char) :
    segBs (x.flatMap g) = (seg x).flatMap g := by
  have hSep' : ∀ c, isRawSep c = true → (g c).reverse = ['\\'] := by
    intro c hc; simp [hSep c hc]
  have hNo' : ∀ c, isRawSep c = false → '\\' ∉ (g c).reverse := by
    intro c hc h; exact hNo c hc (List.mem_reverse.mp h)
  unfold segBs seg
  rw [reverse_flatMap, takeWhile_flatMap (fun x => (g x).reverse) hSep' hNo', reverse_flatMap]
  simp

/-! ## 本体 -/

theorem asciiLower_bs : asciiLower '\\' = '\\' := by decide

/-- ASCII 高速路は、1 文字ずつの経路と同じ値を返す（仮定 `hAscii` の下で）。 -/
theorem fast_eq_flatMap (lower : Char → List Char)
    (hAscii : ∀ c, c.toNat < 128 → c ≠ '/' → lower c = [asciiLower c]) (t : List Char)
    (ht : ∀ c ∈ t, c.toNat < 128) : fast t = t.flatMap (f lower) := by
  induction t with
  | nil => simp [fast]
  | cons c r ih =>
    have hr : ∀ d ∈ r, d.toNat < 128 := fun d hd => ht d (by simp [hd])
    have ih' := ih hr
    simp only [fast, List.map_cons, List.flatMap_cons] at ih' ⊢
    rw [ih']
    by_cases hc : c = '/'
    · subst hc; simp [f, asciiLower_bs]
    · simp [f, hc, hAscii c (ht c (by simp)) hc]

theorem normKey_eq_flatMap (ws : Char → Bool) (lower : Char → List Char)
    (hAscii : ∀ c, c.toNat < 128 → c ≠ '/' → lower c = [asciiLower c]) (s : List Char) :
    normKey ws lower s = (trim ws s).flatMap (f lower) := by
  unfold normKey
  dsimp only
  split
  · rename_i hall
    apply fast_eq_flatMap lower hAscii
    intro c hc
    simpa using (List.all_eq_true.mp hall) c hc
  · rfl

/-- **T1 の定理**: 正規化キーが一致すれば、末尾セグメントのキーも一致する（偽陰性を出さない）。
仮定はすべて Rust の標準ライブラリ（`to_lowercase`・`is_whitespace`）についての性質である。 -/
theorem fileKey_eq_of_normKey_eq (ws : Char → Bool) (lower : Char → List Char)
    -- (A) ASCII では `to_lowercase` と `to_ascii_lowercase` が一致する（散文の前提 1）
    (hAscii : ∀ c, c.toNat < 128 → c ≠ '/' → lower c = [asciiLower c])
    -- (B) `\` は小文字化で `\` のまま
    (hBs : lower '\\' = ['\\'])
    -- (C) 区切りでない文字の小文字化は `\` を生まない（散文の本文「新たな `\` を生まない」）
    (hNoBs : ∀ c, c ≠ '/' → c ≠ '\\' → '\\' ∉ lower c)
    -- (D) 空白の小文字化は空白だけ（散文の前提 2「空白を作らず消さない」の片側）
    (hWs : ∀ c, ws c = true → ∀ d ∈ lower c, ws d = true)
    -- (E) 非空白の小文字化は空でなく、空白を含まない（散文の前提 2 のもう片側）
    (hNws : ∀ c, ws c = false → lower c ≠ [] ∧ ∀ d ∈ lower c, ws d = false)
    -- (F) 区切りは空白ではない
    (hSepWs : ws '\\' = false ∧ ws '/' = false)
    (a b : List Char) (h : normKey ws lower a = normKey ws lower b) :
    fileKey ws lower a = fileKey ws lower b := by
  -- 1 文字の像 `f lower` が trim・区切りの補題の条件を満たすこと
  have gP : ∀ c, ws c = true → ∀ d ∈ f lower c, ws d = true := by
    intro c hc d hd
    by_cases h1 : c = '/'
    · subst h1; rw [hSepWs.2] at hc; contradiction
    · simp [f, h1] at hd; exact hWs c hc d hd
  have gN : ∀ c, ws c = false → f lower c ≠ [] ∧ ∀ d ∈ f lower c, ws d = false := by
    intro c hc
    by_cases h1 : c = '/'
    · subst h1; simp [f, hSepWs.1]
    · simp only [f, h1, ite_false]; exact hNws c hc
  have gSep : ∀ c, isRawSep c = true → f lower c = ['\\'] := by
    intro c hc
    simp [isRawSep] at hc
    rcases hc with h1 | h1 <;> subst h1 <;> simp [f, hBs]
  have gNo : ∀ c, isRawSep c = false → '\\' ∉ f lower c := by
    intro c hc
    simp [isRawSep] at hc
    simp only [f, hc.2, ite_false]
    exact hNoBs c hc.2 hc.1
  -- fileKey は normKey だけから決まる: fileKey s = trim (segBs (normKey s))
  have hfk : ∀ s, fileKey ws lower s = trim ws (segBs (normKey ws lower s)) := by
    intro s
    unfold fileKey
    rw [normKey_eq_flatMap ws lower hAscii, normKey_eq_flatMap ws lower hAscii,
      segBs_flatMap (f lower) gSep gNo, trim_flatMap ws (f lower) gP gN]
  rw [hfk a, hfk b, h]

end Snotra.PathKey

