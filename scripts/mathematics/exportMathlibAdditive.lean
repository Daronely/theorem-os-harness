import Mathlib

open Lean

set_option maxHeartbeats 0 in
run_cmd Lean.Elab.Command.liftTermElabM do
  let env ← getEnv
  let declarations := env.constants.fold (init := #[]) fun rows name info =>
    match info with
    | .thmInfo _ => rows.push name
    | _ => rows
  let mut rows : Array Json := #[]
  for name in declarations do
    if isPrivateName name || name.isInternal then continue
    let some translation := Mathlib.Tactic.ToAdditive.translations.find? env name | continue
    let target := translation.translation
    if target == name || isPrivateName target || target.isInternal then continue
    let some sourceModule := env.getModuleIdxFor? name | continue
    if env.getModuleIdxFor? target != some sourceModule then continue
    let some (.thmInfo info) := env.find? target | continue
    let type := (← Meta.ppExpr info.type).pretty 1000
    if type.contains '⋯' || type.contains '…' then continue
    let moduleName := env.header.moduleNames[sourceModule.toNat]!.toString
    rows := rows.push (toJson #[moduleName, name.toString, target.toString, type])
  Lean.Core.liftIOCore <| IO.FS.writeFile "mathlib-additive-types.json" (toJson rows).compress
