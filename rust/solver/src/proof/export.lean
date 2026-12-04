import LeanExport.Basic

open Lean LeanExport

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
  LeanExport.M.run submission do
    LeanExport.initState submission
    modify fun state => {state with visitedConstants := shared}
    LeanExport.dumpMetadata
    let selected := if names == ["--all-local"] then
      submission.constants.toList.filterMap fun (name, info) =>
        if shared.contains name || info.isUnsafe || info.isPartial then none else some name
    else names.map String.toName
    for name in selected do
      modify fun state => {state with noMDataExprs := {}}
      LeanExport.dumpConstant name
