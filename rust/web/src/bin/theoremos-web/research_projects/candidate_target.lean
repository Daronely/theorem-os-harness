run_cmd do
  let target := "THEOREMOS_NAME".toName
  let some info := (← Lean.getEnv).find? target | throwError "Candidate target is missing"
  unless info.value? (allowOpaque := true) |>.isSome do throwError "Candidate target has no proof value"
  let axioms ← Lean.Elab.Command.liftCoreM <| Lean.collectAxioms target
  let permitted : List String := ["propext", "Classical.choice", "Quot.sound"]
  for dependency in axioms do
    unless permitted.contains dependency.toString do
      throwError "Candidate target depends on an unproved declaration or unsupported axiom: {dependency}"
  Lean.logInfo "THEOREMOS_MARKER"
