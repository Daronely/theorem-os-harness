import Lean
import Lean.Replay
import LeanExport.Parse

open Lean

/-- Load kernel data without importing either submission module or running its initializers. -/
private def readExport (file : String) := IO.FS.withFile file .read fun h =>
  LeanExport.parseStream (.ofHandle h)

private def sameTargetKind : ConstantInfo → ConstantInfo → Bool
  | .thmInfo _, .thmInfo _ | .defnInfo _, .defnInfo _ | .opaqueInfo _, .opaqueInfo _ => true
  | _, _ => false

unsafe def main (args : List String) : IO Unit := do
  let (modules, separatorAndNames) := args.span (· != "--")
  let "--" :: names := separatorAndNames | throw <| IO.userError "Missing target argument separator"
  let targets := names.map String.toName
  initSearchPath (← findSysroot)
  let original ← readExport "original.ndjson"
  let candidate ← readExport "candidate.ndjson"
  let base ← importModules (#[{module := `Init}] ++ (modules.map fun m => {module := m.toName}).toArray) {}
  let base ← if ← System.FilePath.pathExists "library.ndjson" then do
    let library ← readExport "library.ndjson"
    let mut constants := {}
    for (name, info) in library.constMap.toList do
      unless (base.find? name).isSome do
        if info.isUnsafe || info.isPartial then
          throw <| IO.userError s!"Unsupported library declaration: {name}"
        constants := constants.insert name info
    pure <| Environment.ofKernelEnv (← base.toKernelEnv.replay constants)
  else pure base
  let mut frozen := {}
  for (name, info) in original.constMap.toList do
    unless (base.find? name).isSome do
      if info.isUnsafe || info.isPartial then
        throw <| IO.userError s!"Unsupported original declaration: {name}"
      frozen := frozen.insert name info
  let goals := Environment.ofKernelEnv (← base.toKernelEnv.replay frozen)
  let mut additions := {}
  for (name, info) in candidate.constMap.toList do
    unless (base.find? name).isSome do
      if info.isUnsafe || info.isPartial then
        throw <| IO.userError s!"Unsupported candidate declaration: {name}"
      let mut selected := info
      if let some expected := frozen[name]? then
        unless expected.levelParams == info.levelParams && expected.type == info.type do
          throw <| IO.userError s!"The kernel type differs from the original: {name}"
        -- Replay definitions outside the target list using their original values.
        -- The candidate must supply its own value for each construction target.
        if !expected.isTheorem && !targets.contains name then selected := expected
      additions := additions.insert name selected
  let verified := Environment.ofKernelEnv (← base.toKernelEnv.replay additions)
  let ctx : Core.Context := {fileName := "", fileMap := default, options := ({} : Options).setBool `pp.deepTerms true}
  let mut results : Array Json := #[]
  for (text, name) in names.zip targets do
    let some expected := goals.find? name | throw <| IO.userError s!"Missing frozen target: {name}"
    let some actual := verified.find? name | throw <| IO.userError s!"Missing verified target: {name}"
    unless additions.contains name && sameTargetKind expected actual &&
        expected.levelParams == actual.levelParams && expected.type == actual.type do
      throw <| IO.userError s!"The kernel declaration differs from the original target: {name}"
    let axioms ← (collectAxioms name : CoreM _).toIO' ctx {env := verified}
    let signature ← ((PrettyPrinter.ppSignature name).run' : CoreM _).toIO' ctx {env := goals}
    results := results.push <| Json.mkObj [("name", toJson text), ("type", toJson signature.fmt.pretty),
      ("axioms", toJson (axioms.map Name.toString))]
  IO.println <| (toJson results).compress
