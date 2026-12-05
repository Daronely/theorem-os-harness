import Lean
import Submission

run_cmd Lean.Elab.Command.liftTermElabM do
  let parsedType ← match Lean.Parser.runParserCategory (← Lean.getEnv) (Lean.Name.mkSimple "term") "THEOREMOS_EXPECTED_GOAL" with
    | .ok stx => pure stx
    | .error message => throwError "{message}"
  let expected ← Lean.Elab.Term.elabType parsedType
  Lean.Elab.Term.synthesizeSyntheticMVarsNoPostponing
  let expected ← Lean.instantiateMVars expected
  if expected.hasMVar || expected.hasFVar then throwError "Candidate expected type must be closed"
  let declaration ← Lean.Meta.mkConstWithFreshMVarLevels ("solution".toName)
  let actual ← Lean.Meta.inferType declaration
  unless (← Lean.Meta.isDefEq actual expected) do throwError "Candidate declaration has a different type or additional assumptions"

run_cmd do
  let target := "solution".toName
  let some info := (← Lean.getEnv).find? target | throwError "Candidate target is missing"
  unless info.value? (allowOpaque := true) |>.isSome do throwError "Candidate target has no proof value"
  let axioms ← Lean.Elab.Command.liftCoreM <| Lean.collectAxioms target
  let permitted : List String := ["propext", "Classical.choice", "Quot.sound"]
  for dependency in axioms do
    unless permitted.contains dependency.toString do throwError "Candidate target depends on an unproved declaration or unsupported axiom: {dependency}"
  Lean.logInfo "THEOREMOS_CHECK_MARKER"
