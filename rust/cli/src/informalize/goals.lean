import Lean

namespace TheoremOSInformalizationGoals_fedefedefedefedefedefedefedefede
open Lean Elab Meta

def tosClip (text : String) (limit : Nat) : String :=
  if text.length ≤ limit then text else (text.take limit).toString ++ " …"

def tosGoals (ci : ContextInfo) (mctx : MetavarContext) (goals : List MVarId) : IO (Array String) := do
  let ci := { ci with mctx }
  let mut out := #[]
  for goal in goals.take 4 do
    let text ← try ci.runMetaM {} (do return (← ppGoal goal).pretty 100) catch _ => pure "<unprintable goal>"
    out := out.push (tosClip text 3000)
  return out

def tosWrappers : List Name := [`null, `Lean.Parser.Term.byTactic, `Lean.Parser.Tactic.tacticSeq, `Lean.Parser.Tactic.tacticSeq1Indented, `Lean.Parser.Tactic.tacticSeqBracketed, `Lean.cdot, `Lean.cdotTk, `Lean.Parser.Tactic.case, `Lean.calcSteps]

def tosTactics (trees : Array InfoTree) : Array (ContextInfo × TacticInfo) :=
  trees.foldl (init := #[]) fun acc tree => tree.foldInfo (init := acc) fun ci info acc =>
    match info with
    | .ofTacticInfo ti => if ti.stx.isAtom || tosWrappers.contains ti.stx.getKind then acc else acc.push (ci, ti)
    | _ => acc

def tosRun (nonce module file output : String) : IO Unit := do
  let base := [("nonce", toJson nonce), ("module", toJson module)]
  try
    let input ← IO.FS.readFile file
    let inputCtx := Parser.mkInputContext input file
    let (header, parserState, messages) ← Parser.parseHeader inputCtx
    unsafe enableInitializersExecution
    let (env, messages) ← processHeader header {} messages inputCtx (trustLevel := 1024) (mainModule := module.toName)
    let commandState := { Command.mkState env messages {} with infoState := { enabled := true } }
    let state ← IO.processCommands inputCtx parserState commandState
    let messages := state.commandState.messages
    if messages.hasErrors then
      let text ← match messages.toList.find? (fun message => message.severity == .error) with
        | some message => message.toString
        | none => pure ""
      throw <| IO.userError s!"the proof did not elaborate again: {text}"
    let mut records : Array Json := #[]
    let mut size := 0
    let mut truncated := false
    for (ci, ti) in tosTactics state.commandState.infoState.trees.toArray do
      let some start := ti.stx.getPos? (canonicalOnly := true) | continue
      let some stop := ti.stx.getTailPos? (canonicalOnly := true) | continue
      if records.size ≥ 20000 || size > 16000000 then
        truncated := true
        break
      let before ← tosGoals ci ti.mctxBefore ti.goalsBefore
      let after ← tosGoals ci ti.mctxAfter ti.goalsAfter
      size := size + before.foldl (· + ·.length) 0 + after.foldl (· + ·.length) 0
      let p := inputCtx.fileMap.toPosition start
      let q := inputCtx.fileMap.toPosition stop
      records := records.push <| Json.mkObj [
        ("range", Json.mkObj [("line", toJson p.line), ("column", toJson p.column),
          ("endLine", toJson q.line), ("endColumn", toJson q.column)]),
        ("before", toJson before), ("beforeCount", toJson ti.goalsBefore.length),
        ("after", toJson after), ("afterCount", toJson ti.goalsAfter.length)]
    IO.FS.writeFile output (Json.mkObj (base ++ [("truncated", toJson truncated), ("tactics", Json.arr records)])).compress
  catch error =>
    IO.FS.writeFile output (Json.mkObj (base ++ [("error", toJson (tosClip (toString error) 4000))])).compress
  IO.Process.exit 0

set_option maxHeartbeats 0 in
#eval tosRun "fedefedefedefedefedefedefedefede" "TheoremOSModuleMarker" "TheoremOSFileMarker.lean" ".lake/informalization-goals-fedefedefedefedefedefedefedefede-123456.json"

end TheoremOSInformalizationGoals_fedefedefedefedefedefedefedefede
