import Lean
import Lean.Replay

open Lean

/-- Load the local closure without importing the dependency environment a second time. -/
private def localConstants (base : Environment) (roots : Array Import)
    (build : System.FilePath) : IO (Option (Std.HashMap Name ConstantInfo)) := do
  -- Leave shadowing and duplicate declaration resolution to the full importer.
  let mut seenPackages : NameHashSet := {}
  for name in base.header.moduleNames do
    let root := name.getRoot
    unless seenPackages.contains root do
      if (← SearchPath.findWithExt [build] "olean" root).isSome then
        return none
      seenPackages := seenPackages.insert root
  let mut pending := roots.toList
  let mut seenModules : NameHashSet := {}
  let mut seenConstants : NameHashSet := {}
  let mut additions : Std.HashMap Name ConstantInfo := {}
  while let imp :: rest := pending do
    pending := rest
    unless seenModules.contains imp.module || (base.getModuleIdx? imp.module).isSome do
      seenModules := seenModules.insert imp.module
      let file := modToFilePath build imp.module "olean"
      unless ← file.pathExists do
        return none
      let (exported, _) ← readModuleData file
      let data ← if exported.isModule then
        -- The private part includes declarations hidden by the module system.
        let parts ← readModuleDataParts
          #[file, OLeanLevel.server.adjustFileName file, OLeanLevel.private.adjustFileName file]
        let some (data, _) := parts.back? | throw <| IO.userError "Missing private module data"
        pure data
      else pure exported
      pending := data.imports.toList ++ pending
      for name in data.constNames, info in data.constants do
        if (base.find? name).isSome || seenConstants.contains name then
          return none
        seenConstants := seenConstants.insert name
        unless info.isUnsafe || info.isPartial do
          additions := additions.insert name info
  return some additions

def main (args : List String) : IO Unit := do
  let [candidatePaths] := args | throw <| IO.userError "Missing Lake paths"
  let compiler ← searchPathRef.get
  let paths := (candidatePaths.splitOn ":").map System.FilePath.mk
  let packages := paths.filter (·.toString.startsWith "/workspace/.lake/packages/")
  searchPathRef.set (packages ++ compiler)
  -- This verifier runs once per process, so the dependency environment can live until exit.
  let base ← importModules THEOREMOS_EXTERNAL {} (loadExts := false) (leakEnv := true)
  let build : System.FilePath := "/workspace/.lake/build/lib/lean"
  let modules : Array Import := THEOREMOS_MODULES
  let additions ← if let some additions ← localConstants base modules build then
    pure additions
  else
    searchPathRef.set (build :: packages ++ compiler)
    let candidate ← importModules modules {} (loadExts := false)
    let mut additions : Std.HashMap Name ConstantInfo := {}
    for (name, info) in candidate.constants.toList do
      unless (base.find? name).isSome || info.isUnsafe || info.isPartial do
        additions := additions.insert name info
    pure additions
  let verified := Environment.ofKernelEnv (← base.toKernelEnv.replay additions)
  let ctx : Core.Context := {fileName := "", fileMap := default, options := {}}
  let mut rows : Array Json := #[]
  let targets : Array String := THEOREMOS_TARGETS
  for text in targets do
    let name := text.toName
    let some info := verified.toKernelEnv.find? name | throw <| IO.userError s!"Missing public declaration {name}"
    unless additions.contains name do
      throw <| IO.userError s!"Submission does not define {name}"
    let axioms ← (collectAxioms name : CoreM _).toIO' ctx {env := verified}
    let signature := reprStr info.type
    rows := rows.push <| Json.mkObj [
      ("name", toJson text), ("type", toJson signature), ("axioms", toJson (axioms.map Name.toString))]
  IO.println <| (toJson rows).compress
