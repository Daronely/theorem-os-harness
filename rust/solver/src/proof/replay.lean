module

public import Lean
public import Lean.Replay
public import LeanExport.Parse
public meta import Lean
public meta import Lean.Replay
public meta import LeanExport.Parse

open Lean

/-- Load kernel data without importing either submission module or running its initializers. -/
private def readExport (file : String) := IO.FS.withFile file .read fun h =>
  LeanExport.parseStream (.ofHandle h)

private def replayKernel (base : Environment) (constants : Std.HashMap Name ConstantInfo) :
    IO Environment := do
  return Environment.ofKernelEnv (← base.toKernelEnv.replay constants)

private def sameTargetKind : ConstantInfo → ConstantInfo → Bool
  | .thmInfo _, .thmInfo _ | .defnInfo _, .defnInfo _ | .opaqueInfo _, .opaqueInfo _ => true
  | _, _ => false

private def libraryReferencePaths : IO (Option (Std.HashMap String String)) := do
  let file : System.FilePath := "library-references.json"
  unless ← file.pathExists do return none
  let source ← IO.FS.readFile file
  if source.utf8ByteSize > 8 * 1024 * 1024 then return none
  let .ok rows := (Json.parse source).bind (fromJson? (α := Array (String × String))) | return none
  if rows.size > 200000 then return none
  let mut paths : Std.HashMap String String := {}
  for (name, path) in rows do
    if paths.contains name then return none
    paths := paths.insert name path
  return some paths

/-- Follow type and value dependencies only through verified local declarations. -/
private def libraryReferences (env : Environment) (localNames : NameHashSet)
    (paths : Std.HashMap String String) (expression : Expr) : Option (Array Json) := do
  let mut pending := expression.getUsedConstants.toList
  let mut visited : NameHashSet := {}
  let mut references : Array (String × String) := #[]
  let mut steps := 0
  while let name :: rest := pending do
    pending := rest
    unless visited.contains name do
      if steps == 200000 then return ← none
      steps := steps + 1
      visited := visited.insert name
      if localNames.contains name then
        if let some path := paths[name.toString]? then
          if references.size == 256 then return ← none
          references := references.push (name.toString, path)
        if let some info := env.toKernelEnv.find? name then
          pending := info.type.getUsedConstants.toList ++ pending
          if let some value := info.value? (allowOpaque := true) then
            pending := value.getUsedConstants.toList ++ pending
  let sorted := references.qsort fun a b => a.2 < b.2 || (a.2 == b.2 && a.1 < b.1)
  return sorted.map fun (name, file) => Json.mkObj [("name", toJson name), ("file", toJson file)]

private def targetReferences (env : Environment) (localNames : NameHashSet)
    (paths : Std.HashMap String String) (target : ConstantInfo) : Option (Json × Json) := do
  let statement ← libraryReferences env localNames paths target.type
  let value ← target.value? (allowOpaque := true)
  let proof ← libraryReferences env localNames paths value
  let result := Json.mkObj [("statement", toJson statement), ("proof", toJson proof)]
  if result.compress.utf8ByteSize > 8000 then return ← none
  let direct := (value.getUsedConstants.toList.filterMap fun name =>
    (paths[name.toString]?).map fun file => (name.toString, file)).toArray
  let sorted := direct.qsort fun a b => a.2 < b.2 || (a.2 == b.2 && a.1 < b.1)
  return (result, toJson <| sorted.map fun (name, file) =>
    Json.mkObj [("name", toJson name), ("file", toJson file)])

public unsafe def main (args : List String) : IO Unit := do
  let (modules, separatorAndNames) := args.span (· != "--")
  let "--" :: names := separatorAndNames | throw <| IO.userError "Missing target argument separator"
  let targets := names.map String.toName
  initSearchPath (← findSysroot)
  let original ← readExport "original.ndjson"
  let candidate ← readExport "candidate.ndjson"
  let base ← importModules (#[{module := `Init}] ++ (modules.map fun m => {module := m.toName}).toArray) {}
  let (base, referencePaths, libraryNames) ← if ← System.FilePath.pathExists "library.ndjson" then do
    let library ← readExport "library.ndjson"
    let potentialPaths ← libraryReferencePaths
    let mut constants := {}
    let mut referencePaths : Std.HashMap String String := {}
    let mut libraryNames : NameHashSet := {}
    for (name, info) in library.constMap.toList do
      unless (base.toKernelEnv.find? name).isSome do
        if info.isUnsafe || info.isPartial then
          throw <| IO.userError s!"Unsupported library declaration: {name}"
        constants := constants.insert name info
        libraryNames := libraryNames.insert name
        if let some path := potentialPaths.bind (fun paths => paths[name.toString]?) then
          referencePaths := referencePaths.insert name.toString path
    pure (← replayKernel base constants,
      potentialPaths.map (fun _ => referencePaths), libraryNames)
  else pure (base, none, {})
  let mut frozen := {}
  for (name, info) in original.constMap.toList do
    unless (base.toKernelEnv.find? name).isSome do
      if info.isUnsafe || info.isPartial then
        throw <| IO.userError s!"Unsupported original declaration: {name}"
      frozen := frozen.insert name info
  let goals ← replayKernel base frozen
  let mut additions := {}
  for (name, info) in candidate.constMap.toList do
    unless (base.toKernelEnv.find? name).isSome do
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
  let verified ← replayKernel base additions
  let mut localNames := libraryNames
  let mut paths := referencePaths.getD {}
  for (name, _) in additions.toList do
    localNames := localNames.insert name
    paths := paths.insert name.toString "Submission.lean"
  let ctx : Core.Context := {fileName := "", fileMap := default, options := ({} : Options).setBool `pp.deepTerms true}
  let mut results : Array Json := #[]
  for (text, name) in names.zip targets do
    let some expected := goals.toKernelEnv.find? name | throw <| IO.userError s!"Missing frozen target: {name}"
    let some actual := verified.toKernelEnv.find? name | throw <| IO.userError s!"Missing verified target: {name}"
    unless additions.contains name && sameTargetKind expected actual &&
        expected.levelParams == actual.levelParams && expected.type == actual.type do
      throw <| IO.userError s!"The kernel declaration differs from the original target: {name}"
    let axioms ← (collectAxioms name : CoreM _).toIO' ctx {env := verified}
    let signature ← if (goals.find? name).isSome then
        pure (← ((PrettyPrinter.ppSignature name).run' : CoreM _).toIO' ctx {env := goals}).fmt
      else
        ((PrettyPrinter.ppExpr expected.type).run' : CoreM _).toIO' ctx {env := goals}
    let fields := [("name", toJson text), ("type", toJson signature.pretty),
      ("axioms", toJson (axioms.map Name.toString))]
    let fields := match targetReferences verified localNames paths actual with
      | some (references, direct) =>
        fields ++ [("declarationReferences", references), ("directProofReferences", direct)]
      | none => fields
    results := results.push <| Json.mkObj fields
  IO.println <| (toJson results).compress
