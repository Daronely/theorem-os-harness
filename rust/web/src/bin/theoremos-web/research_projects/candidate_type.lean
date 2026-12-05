run_cmd Lean.Elab.Command.liftTermElabM do
  let parsedType ← match Lean.Parser.runParserCategory (← Lean.getEnv) (Lean.Name.mkSimple "term") "THEOREMOS_TYPE" with
    | .ok stx => pure stx
    | .error message => throwError "{message}"
  let expected ← Lean.Elab.Term.elabType parsedType
  Lean.Elab.Term.synthesizeSyntheticMVarsNoPostponing
  let expected ← Lean.instantiateMVars expected
  if expected.hasMVar || expected.hasFVar then throwError "Candidate expected type must be closed"
  let declaration ← Lean.Meta.mkConstWithFreshMVarLevels ("THEOREMOS_NAME".toName)
  let actual ← Lean.Meta.inferType declaration
  unless (← Lean.Meta.isDefEq actual expected) do
    throwError "Candidate declaration has a different type or additional assumptions"
