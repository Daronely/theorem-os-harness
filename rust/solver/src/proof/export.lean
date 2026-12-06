module

public import LeanExport.Basic
public meta import LeanExport.Basic
public meta import Lean.Elab.Frontend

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

public unsafe def main (args : List String) : IO Unit := do
  let elaborate := args.head? == some "--elaborate"
  let args := if elaborate then args.drop 1 else args
  let signatures := args.head? == some "--signatures"
  let args := if signatures then args.drop 1 else args
  let (modules, separatorAndNames) := args.span (· != "--")
  let "--" :: names := separatorAndNames | throw <| IO.userError "Missing target argument separator"
  initSearchPath (← findSysroot)
  let baseModules : Array Import := #[{module := `Init}] ++ (modules.map fun m => {module := m.toName}).toArray
  let submission ← if elaborate then do
    enableInitializersExecution
    let source ← IO.FS.readFile "Submission.lean"
    let options := ({} : Options).setBool `Elab.async false
    let some env ← IO.withStdout (← IO.getStderr) do
      Lean.Elab.runFrontend source options "Submission.lean" `Submission
      | throw <| IO.userError "Submission.lean did not elaborate"
    pure env
  else importModules #[{module := `Submission}] {}
  let submissionIdx := submission.getModuleIdx? `Submission
  if !elaborate && submissionIdx.isNone then
    throw <| IO.userError "Missing submission module"
  let submissionImports := submissionIdx.map (fun i => submission.header.moduleData[i]!.imports)
    |>.getD submission.imports
  -- Both loads use Lean's private import level, so matching roots give the same
  -- transitive module closure regardless of import modifiers.
  let mut shared : NameHashSet := {}
  if elaborate || (submissionImports.all (fun imp => baseModules.any (·.module == imp.module)) &&
      baseModules.all (fun imp => submissionImports.any (·.module == imp.module))) then
    for i in [:submission.header.moduleData.size] do
      if some (i : ModuleIdx) != submissionIdx then
        for name in submission.header.moduleData[i]!.constNames do
          shared := shared.insert name
  else
    let base ← importModules baseModules {}
    for (name, _) in base.constants do
      shared := shared.insert name
  let libraryPaths := match names with
    | "--all-local" :: paths => some paths
    | _ => none
  if let some paths := libraryPaths then
    unless paths.isEmpty do
      writeLibraryReferences submission paths
  if signatures then
    let ctx : Core.Context := {
      fileName := "Submission.lean", fileMap := default,
      options := ({} : Options).setBool `pp.deepTerms true
    }
    let rendered ← names.mapM fun name => do
      let signature ← ((PrettyPrinter.ppSignature name.toName).run' : CoreM _).toIO'
        ctx {env := submission}
      pure signature.fmt.pretty
    IO.println ("signatures:" ++ (toJson rendered).compress)
  let dump : LeanExport.M Unit := do
    LeanExport.initState submission
    LeanExport.dumpMetadata
    let selected := if libraryPaths.isSome then
      submission.constants.toList.filterMap fun (name, info) =>
        if shared.contains name || info.isUnsafe || info.isPartial then none else some name
    else names.map String.toName
    for name in selected do
      modify fun state => {state with noMDataExprs := {}}
      LeanExport.dumpConstant name
  -- Target exports are typically small. Let the maps grow as needed instead of
  -- starting with the full-environment exporter's ten-million-expression capacity.
  let initial : LeanExport.State := {
    visitedNames := ({} : Std.HashMap Name Nat).insert .anonymous 0
    visitedLevels := ({} : Std.HashMap Level Nat).insert .zero 0
    visitedExprs := {}
    visitedConstants := shared
    noMDataExprs := {}
  }
  StateT.run' (s := initial) <| ReaderT.run (r := {env := submission}) dump
