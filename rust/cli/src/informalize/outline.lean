import Lean
import TheoremOSRootMarker

namespace TheoremOSInformalization_fedefedefedefedefedefedefedefede
open Lean Elab Command Meta

def tosUnitCandidate (env : Environment) (n : Name) : ConstantInfo → Bool
  | .thmInfo _ | .defnInfo _ | .inductInfo _ | .opaqueInfo _ | .axiomInfo _ =>
    !(privateToUserName n).isInternal && !isReservedName env n && !isAuxRecursor env n && !isNoConfusion env n &&
      !isMatcherCore env n && !env.isProjectionFn n
  | _ => false

def tosCitable (env : Environment) (n : Name) : ConstantInfo → Bool
  | .thmInfo _ | .defnInfo _ | .inductInfo _ | .ctorInfo _ | .opaqueInfo _ | .axiomInfo _ =>
    !isPrivateName n && !n.isInternal && !isReservedName env n && !isAuxRecursor env n && !isNoConfusion env n &&
      !isMatcherCore env n && !isInstanceCore env n
  | _ => false

def tosKind (env : Environment) (n : Name) : ConstantInfo → String
  | .thmInfo _ => if isInstanceCore env n then "instance" else "theorem"
  | .defnInfo _ => if isInstanceCore env n then "instance" else "definition"
  | .opaqueInfo _ => "opaque"
  | .axiomInfo _ => "axiom"
  | .inductInfo _ => if isClass env n then "class" else if isStructure env n then "structure" else "inductive"
  | .ctorInfo _ => "constructor"
  | _ => "other"

def tosStatementConstants (env : Environment) : ConstantInfo → Array Name
  | info@(.inductInfo v) => v.ctors.foldl (init := info.type.getUsedConstants) fun acc ctor =>
      match env.find? ctor with
      | some ctorInfo => acc ++ ctorInfo.type.getUsedConstants
      | none => acc
  | info => info.type.getUsedConstants

def tosValueConstants (info : ConstantInfo) : Array Name :=
  match info.value? (allowOpaque := true) with
  | some value => value.getUsedConstants
  | none => #[]

def tosContains (outer inner : DeclarationRange) : Bool :=
  (outer.pos.line < inner.pos.line || outer.pos.line == inner.pos.line && outer.pos.column ≤ inner.pos.column) &&
    (inner.endPos.line < outer.endPos.line || inner.endPos.line == outer.endPos.line && inner.endPos.column ≤ outer.endPos.column)

def tosPrefixIn (set : NameSet) (n : Name) : Option Name := Id.run do
  let mut current := n.getPrefix
  while !current.isAnonymous do
    if set.contains current then return some current
    current := current.getPrefix
  return none

/-- Owned units used by `start`, expanding compiler auxiliaries inline, and the external constants. -/
def tosExpand (env : Environment) (owned : Name → Bool) (units candidates : NameSet) (owner : Name → Option Name)
    (self : Name) (start : Array Name) : NameSet × NameSet := Id.run do
  let mut stack := start
  let mut seen : NameSet := {}
  let mut deps : NameSet := {}
  let mut external : NameSet := {}
  while !stack.isEmpty do
    let c := stack.back!
    stack := stack.pop
    if seen.contains c || c == self then continue
    seen := seen.insert c
    if !owned c then
      external := external.insert c
    else if units.contains c then
      deps := deps.insert c
    else
      let attributed := if candidates.contains c then owner c else none
      if let some unit := attributed then
        if unit != self then
          deps := deps.insert unit
          continue
      if let some info := env.find? c then stack := stack ++ info.type.getUsedConstants ++ tosValueConstants info
  return (deps, external)

def tosNames (set : NameSet) : Array String :=
  (set.foldl (init := #[]) fun acc n => acc.push n.toString).qsort (· < ·)

def tosTruncate (text : String) (limit : Nat) : String :=
  if text.length ≤ limit then text else (text.take limit).toString ++ " …"

def tosSignature (n : Name) (limit : Nat) : CommandElabM String := do
  try
    let signature ← liftTermElabM <| PrettyPrinter.ppSignature n
    return tosTruncate (signature.fmt.pretty 100) limit
  catch _ => return n.toString

set_option maxHeartbeats 0 in
run_cmd do
  let env ← getEnv
  let target := "TheoremOSTargetMarker".toName
  let modules : Array Name := #["TheoremOSRootMarker".toName, "TheoremOSModulesMarker".toName]
  let mut ownedModules : Std.HashSet Nat := {}
  let mut ranges : NameMap DeclarationRange := {}
  let mut candidates : NameSet := {}
  for module in modules do
    let some index := env.getModuleIdx? module | throwError "informalization module {module} is not imported"
    ownedModules := ownedModules.insert index.toNat
    for n in env.header.moduleData[index.toNat]!.constNames do
      let some info := env.find? n | continue
      unless tosUnitCandidate env n info do continue
      let some range ← findDeclarationRanges? n | continue
      ranges := ranges.insert n range.range
      candidates := candidates.insert n
  let owned := fun (n : Name) => match env.getModuleIdxFor? n with
    | some index => ownedModules.contains index.toNat
    | none => false
  let units := candidates.foldl (init := ({} : NameSet)) fun acc n =>
    match tosPrefixIn candidates n with
    | some parent => if tosContains (ranges.get! parent) (ranges.get! n) then acc else acc.insert n
    | none => acc.insert n
  let owner := tosPrefixIn units
  let some targetInfo := env.find? target | throwError "informalization target is missing"
  unless targetInfo matches .thmInfo _ do throwError "informalization target is not a theorem"
  unless units.contains target do throwError "informalization target is not a declaration of the proof modules"
  let mut queue := #[target]
  let mut done : NameSet := {}
  let mut records : Array Json := #[]
  let mut library : NameSet := {}
  while !queue.isEmpty do
    let unit := queue.back!
    queue := queue.pop
    if done.contains unit then continue
    done := done.insert unit
    if done.size > 2000 then throwError "informalization closure exceeds 2000 declarations"
    let info := (env.find? unit).get!
    let (statementDeps, statementExternal) := tosExpand env owned units candidates owner unit (tosStatementConstants env info)
    let (proofDeps, proofExternal) := tosExpand env owned units candidates owner unit (tosValueConstants info)
    let external := (statementExternal.foldl (init := proofExternal) fun acc n => acc.insert n).foldl
      (init := ({} : NameSet)) fun acc n => match env.find? n with
        | some externalInfo => if tosCitable env n externalInfo then acc.insert n else acc
        | none => acc
    let externalNames := tosNames external
    for n in external do library := library.insert n
    for n in statementDeps do queue := queue.push n
    for n in proofDeps do queue := queue.push n
    let range := ranges.get! unit
    let module := (env.getModuleIdxFor? unit).map fun index => env.header.moduleNames[index.toNat]!
    let signature ← tosSignature unit 16000
    records := records.push <| Json.mkObj [
      ("name", toJson unit.toString), ("displayName", toJson (privateToUserName unit).toString),
      ("kind", toJson (tosKind env unit info)), ("module", toJson (module.map Name.toString)),
      ("range", Json.mkObj [("line", toJson range.pos.line), ("column", toJson range.pos.column),
        ("endLine", toJson range.endPos.line), ("endColumn", toJson range.endPos.column)]),
      ("signature", toJson signature),
      ("statementDependencies", toJson (tosNames statementDeps)), ("proofDependencies", toJson (tosNames proofDeps)),
      ("external", toJson (externalNames.extract 0 4000)),
      ("externalTruncated", toJson (decide (externalNames.size > 4000)))]
  let libraryNames := (library.foldl (init := #[]) fun acc n => acc.push n).qsort (·.toString < ·.toString)
  let mut libraryRecords : Array Json := #[]
  for n in libraryNames.extract 0 2000 do
    let some info := env.find? n | continue
    let module := (env.getModuleIdxFor? n).map fun index => env.header.moduleNames[index.toNat]!
    let signature ← tosSignature n 800
    libraryRecords := libraryRecords.push <| Json.mkObj [("name", toJson n.toString), ("kind", toJson (tosKind env n info)),
      ("module", toJson (module.map Name.toString)), ("signature", toJson signature)]
  let axioms ← liftCoreM <| collectAxioms target
  let report := Json.mkObj [("nonce", toJson "fedefedefedefedefedefedefedefede"), ("target", toJson target.toString),
    ("axioms", toJson ((axioms.map Name.toString).qsort (· < ·))), ("units", Json.arr records),
    ("library", Json.arr libraryRecords), ("libraryTruncated", toJson (decide (libraryNames.size > 2000)))]
  liftCoreM <| Core.liftIOCore <| IO.FS.writeFile ".lake/informalization-fedefedefedefedefedefedefedefede.json" report.compress

end TheoremOSInformalization_fedefedefedefedefedefedefedefede
