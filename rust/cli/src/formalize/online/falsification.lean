def TheoremOSRefutation.checkProbe
    (target proof label nonce index output : String) : Lean.Elab.Command.CommandElabM Unit := do
  let env ← Lean.getEnv
  let some info := env.find? target.toName | throwError "refutation target missing"
  unless info matches .thmInfo _ do throwError "refutation target is not a theorem"
  let goal := Lean.mkNot (info.type.instantiateLevelParams info.levelParams (info.levelParams.map fun _ => Lean.Level.zero))
  let parsed ← match Lean.Parser.runParserCategory env (Lean.Name.mkSimple "term") proof with
    | .ok stx => pure stx
    | .error message => throwError "{message}"
  let value ← Lean.Elab.Command.liftTermElabM do
    let value ← Lean.Elab.Term.elabTermEnsuringType parsed goal
    Lean.Elab.Term.synthesizeSyntheticMVarsNoPostponing
    let value ← Lean.instantiateMVars value
    if value.hasMVar || value.hasFVar || value.hasLooseBVars then throwError "refutation proof is not closed"
    pure value
  let label := label.toName
  Lean.Elab.Command.liftCoreM <| Lean.addDecl (.thmDecl { name := label, levelParams := [], type := goal, value, all := [label] })
  let axioms ← Lean.Elab.Command.liftCoreM <| Lean.collectAxioms label
  let report := Lean.Json.mkObj [("nonce", Lean.toJson nonce), ("index", Lean.toJson index),
    ("axioms", Lean.toJson (axioms.toList.map Lean.Name.toString))]
  Lean.Elab.Command.liftCoreM <| Lean.Core.liftIOCore <| IO.FS.writeFile output report.compress
