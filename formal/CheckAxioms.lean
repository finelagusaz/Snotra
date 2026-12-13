import Snotra
import Lean

/-!
`Snotra.*` のモジュールにある**すべての定理**が、標準の公理しか使っていないことを確かめる。
`sorry` は `sorryAx`、`axiom` 宣言はその名前として現れるので、どちらもここで赤になる。

母集団は環境から導く（定理の一覧を手で持たない）。ただし母集団が縮んで空振りしないように、
消えたら困る定理をカナリアとして名指し、それが**実際に検査した定理の中に在る**ことを要求する
（`docs/development-principles.md`「規則を守らせる強さ」の原則 8）。
-/
open Lean Elab Command

/-- 許す公理。Lean の標準の 3 つだけ。 -/
def allowedAxioms : List Name := [``propext, ``Classical.choice, ``Quot.sound]

/-- カナリア。各モジュールの主定理を 1 つずつ名指す。 -/
def canaryTheorems : List Name :=
  [`Snotra.PathKey.fileKey_eq_of_normKey_eq, `Snotra.SkipName.skip_name_sound,
    `Snotra.Prefilter.prefilter_sound, `Snotra.PathBoundary.child_find_eq,
    `Snotra.FuzzyGuard.guard_exact]

elab "#check_formal_axioms" : command => do
  let env ← getEnv
  let mut checked : Array Name := #[]
  let mut bad : Array String := #[]
  for i in [0:env.header.moduleNames.size] do
    let modName := env.header.moduleNames[i]!
    unless (`Snotra).isPrefixOf modName do continue
    for c in env.header.moduleData[i]!.constNames do
      let some (.thmInfo _) := env.find? c | continue
      checked := checked.push c
      let axs ← liftCoreM (collectAxioms c)
      for a in axs do
        unless allowedAxioms.contains a do
          bad := bad.push s!"{c} が {a} に依存する"
  for c in canaryTheorems do
    unless checked.contains c do
      bad := bad.push s!"カナリアの定理 {c} を検査していない（消えたか、Snotra.* の外へ出た）"
  unless bad.isEmpty do
    throwError "formal の公理検査が失敗した:\n{String.intercalate "\n" bad.toList}"
  logInfo s!"formal の公理検査: 定理 {checked.size} 件、すべて標準の公理だけに依存する"

#check_formal_axioms
