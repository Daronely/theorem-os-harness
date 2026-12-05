import LeanExport.Basic

open Lean LeanExport

/-- Only modules named by the host's frozen source closure receive provenance. -/
private def writeLibraryReferences (env : Environment) (paths : List String) : IO Unit := do
  let mut modules : NameMap String := {}
  for path in paths do
    let moduleName := (path.dropEnd ".lean".length).toString.replace "/" "."
    modules := modules.insert moduleName.toName path
  let mut references : Array (String × String) := #[]
  for (name, info) in env.constants do
    unless info.isUnsafe || info.isPartial do
      if let some index := env.getModuleIdxFor? name then
        if let some moduleName := env.header.moduleNames[index.toNat]? then
          if let some path := modules.find? moduleName then
            if references.size == 200000 then return
            references := references.push (name.toString, path)
  let encoded := (toJson references).compress
  if encoded.utf8ByteSize <= 8 * 1024 * 1024 then
    IO.FS.writeFile ".lake/library-references.json" encoded

unsafe def main (args : List String) : IO Unit := do
  let (modules, separatorAndNames) := args.span (· != "--")
  let "--" :: names := separatorAndNames | throw <| IO.userError "Missing target argument separator"
  initSearchPath (← findSysroot)
  let base ← importModules (#[{module := `Init}] ++ (modules.map fun m => {module := m.toName}).toArray) {}
  let submission ← importModules #[{module := `Submission}] {}
  -- The verifier imports this same pinned base directly. Exporting its constants
  -- again would expand standard-library types into large graphs of definitions.
  let mut shared : NameHashSet := {}
  for (name, _) in base.constants do
    shared := shared.insert name
  let libraryPaths := match names with
    | "--all-local" :: paths => some paths
    | _ => none
  if let some paths := libraryPaths then
    unless paths.isEmpty do
      writeLibraryReferences submission paths
  LeanExport.M.run submission do
    LeanExport.initState submission
    modify fun state => {state with visitedConstants := shared}
    LeanExport.dumpMetadata
    let selected := if libraryPaths.isSome then
      submission.constants.toList.filterMap fun (name, info) =>
        if shared.contains name || info.isUnsafe || info.isPartial then none else some name
    else names.map String.toName
    for name in selected do
      modify fun state => {state with noMDataExprs := {}}
      LeanExport.dumpConstant name
