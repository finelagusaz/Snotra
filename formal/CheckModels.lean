import Snotra

/-!
Lean のモデルが、写した Rust 関数と同じ値を返すことを、`model-cases.txt` の入力で確かめる。

`model-cases.txt` は Rust の実物の入力と出力で、`snotra-core/src/search/scoring/tests.rs` が作り、今の関数と
一致することもそこのテストが見る。見るのは記録した入力だけで、すべての入力での一致は示さない。
-/
open Snotra

/-- 照合する関数。どれか 1 つでも記録に現れなければ赤にする（記録が欠けて空振りするのを防ぐ）。 -/
def modeledFns : List String :=
  ["normalize_entry_key_into", "normalize_file_name_key_into", "char_bitmask", "name_char_mask",
    "file_char_mask", "latin_mask_passes", "is_path_sep", "path_boundary"]

/-- 1 文字についての Rust の `char::is_whitespace` と `char::to_lowercase` の値。 -/
structure CharRow where
  c : Char
  ws : Bool
  lower : List Char

def parseChars (s : String) : Option (List Char) :=
  if s == "-" then some [] else (s.splitOn " ").mapM fun w => w.toNat?.map Char.ofNat

def parseBool : String → Option Bool
  | "0" => some false
  | "1" => some true
  | _ => none

def parseCharRow : List String → Option CharRow
  | ["char", c, ws, lower] => do
    return { c := Char.ofNat (← c.toNat?), ws := ← parseBool ws, lower := ← parseChars lower }
  | _ => none

def ws (find : Char → Option CharRow) (c : Char) : Bool := (find c).any (·.ws)
def lower (find : Char → Option CharRow) (c : Char) : List Char := ((find c).map (·.lower)).getD [c]

/-- パスの入力を読む。`char` の行が無い字を含めば `none`（Rust の値を渡さないまま計算しない）。 -/
def parsePath (find : Char → Option CharRow) (s : String) : Option (List Char) :=
  (parseChars s).filter (·.all fun c => (find c).isSome)

/-- needle を最後の区切りで `h` と `t` に割る（Rust の `rsplit_once`）。 -/
def splitLast (sep : Char) : List Char → Option (List Char × List Char)
  | [] => none
  | c :: r => match splitLast sep r with
    | some (h, t) => some (c :: h, t)
    | none => if c == sep then some ([], r) else none

def parseOpt (s : String) : Option (Option Nat) :=
  if s == "none" then some none else s.toNat?.map some

/-- 1 行をモデルで計算し、記録と一致するかを返す。読めない行は `none`。 -/
def checkRow (find : Char → Option CharRow) : List String → Option Bool
  | ["normalize_entry_key_into", s, out] => do
    return PathKey.normKey (ws find) (lower find) (← parsePath find s) == (← parseChars out)
  | ["normalize_file_name_key_into", s, out] => do
    return PathKey.fileKey (ws find) (lower find) (← parsePath find s) == (← parseChars out)
  | ["char_bitmask", s, out] => do
    return Prefilter.charBitmask (← parseChars s) == (← out.toNat?)
  | ["name_char_mask", s, out] => do
    return Prefilter.nameMask (← parseChars s) == (← out.toNat?)
  | ["file_char_mask", "none", out] => do
    return Prefilter.fileMask none == (← out.toNat?)
  | ["file_char_mask", s, out] => do
    return Prefilter.fileMask (some (← parseChars s)) == (← out.toNat?)
  | ["is_path_sep", seps] => do
    return ((List.range 0x110000).map Char.ofNat).filter SkipName.isSep == (← parseChars seps)
  | ["path_boundary", k, name, ext, n, out] => do
    let k ← parseChars k
    let n ← parseChars n
    let (h, t) ← splitLast (Char.ofNat 92) n
    let s := ((← parseChars name) ++ (← parseChars ext)).map Char.toLower
    let st := PathBoundary.state (Char.ofNat 92) PathBoundary.firstOcc n h k
    return PathBoundary.child st t s == (← parseOpt out)
  | ["latin_mask_passes", dot, qm, nm, fm, out] => do
    return Prefilter.passes (← parseBool dot) (← qm.toNat?) (← nm.toNat?) (← fm.toNat?) == (← parseBool out)
  | _ => none

def checkModels : IO Unit := do
  let rows := (← IO.FS.lines "model-cases.txt").toList.map (·.splitOn "\t")
  let table := rows.filterMap parseCharRow
  let find (c : Char) := table.find? (·.c == c)
  let mut seen : List String := []
  let mut bad : Array String := #[]
  for row in rows do
    if (parseCharRow row).isSome then continue
    match checkRow find row with
    | some true => seen := row.headD "" :: seen
    | some false => bad := bad.push s!"モデルと Rust の値が違う: {row}"
    | none => bad := bad.push s!"読めない行: {row}"
  for f in modeledFns do
    unless seen.contains f do
      bad := bad.push s!"{f} の一致した記録が 1 件も無い"
  unless bad.isEmpty do
    throw <| IO.userError <|
      s!"モデルの照合が失敗した（{bad.size} 件、先頭の 10 件）:\n{String.intercalate "\n" (bad.toList.take 10)}"
  IO.println s!"formal のモデルの照合: {seen.length} 件が Rust の値と一致"

#eval checkModels
