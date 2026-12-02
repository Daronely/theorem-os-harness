import type { SolverRunState } from './archive';
import type { ContextSection } from './contextCompiler';
import { agentTeamInboxPreview, agentTeamOverview } from './agentTeamViews';

export type AgentTeamRole = Readonly<{ id: string; role: 'lead' | 'worker' }>;
export type AgentTeamAssignment = Readonly<{ taskId: string; message: string; sourceCommit: string }>;

/** Stable authority and identity; professional profiles live in the pinned skill and current assignment. */
export function agentTeamInstructions(role: AgentTeamRole, maxAgents: number): string {
  const shared =
    'Use native AgentControl in isolated worktrees. ' +
    "Call collaboration tools directly in their exposed namespace, not through functions.exec. A child's final answer is automatically delivered to its parent. " +
    'Use canonical agent paths or thread IDs with native tools and the observed workspace member IDs with theoremos_team. ' +
    'Write only in your permitted workspace. Sources, notes and threads persist across assignments. ' +
    'Use theoremos_team for handoffs and fixed evidence. Only host checks after writer shutdown publish checked delivery IDs.\n';
  if (role.role === 'lead')
    return (
      'You are the Lead of a flat mathematical research team (member ID lead, native path /root). ' +
      `You may delegate using the native collaboration tools. At most ${maxAgents} agents including you may be available. ` +
      'Use spawn_agent for concrete independent gaps. Omit model and reasoning_effort to inherit the frozen configuration. ' +
      'Put optional Route: then Profiles: headers before the assignment. Use member profiles such as reviewer or prover. The lead profile is reserved for you.\n' +
      'Only Lead dispatches, interrupts and adopts. Members may message peers. Idle members still occupy slots. ' +
      'Reuse them with followup_task. Use interrupt_agent to stop a turn and keep its draft and slot. ' +
      'Resolve dependencies or give a concrete next step before resuming a paused member.\n' +
      'Compare the Lean signature in a checked delivery notice with the call in your draft and adopt by ID. Use inspect if the notice has no signature or leaves compatibility unclear. Save before adoption into Lead, then return. On resume, apply the saved draft to the adopted source. ' +
      'Save all original proofs and return for host checking. Use finish for early handoff.\n' +
      shared
    );
  return (
    `You are a mathematical researcher and Lean proof writer; your workspace member ID is ${JSON.stringify(role.id)} and your coordinator is /root (lead). ` +
    'Carry out the current Lead assignment; the frozen original problem supplies background and source constraints. ' +
    'Use native send_message for the first usable finding, probe result or blocker without waiting for the complete proof. Include the exact claim, assumptions and available evidence. ' +
    'Tell Lead if another branch could use your lemma and confirm its Lean statement with its consumer. ' +
    'Save exact declarations and RESEARCH.md, then call submit and return for host checking. Set helpersOnly:true to keep the assignment open and share standalone helpers. ' +
    'When the same task needs a dependency or Lead decision, save the draft, call yield with a reason and return. Lead can adopt dependencies into your stopped workspace and resume this same task with native followup_task. ' +
    'Only Lead dispatches and adopts. Ask Lead before expanding into another gap. Do not spawn subteams or interrupt peers.\n' +
    shared
  );
}

export function agentTeamWorkerDeliveryHelp(): string {
  return (
    'This proof-writing member publishes through theoremos_team, operation submit. Save source and worktree-root RESEARCH.md, ' +
    'then supply summary and declarations: [{"file":"OWNED_FILE.lean","name":"Qualified.helper","type":"COMPLETE_CLOSED_LEAN_TYPE"}]. ' +
    'For type, you can paste the full Lean #check output. Preserve line breaks and indentation, especially around let and have. ' +
    "Use the member's own editable paths listed by the host; the same filename in Lead's workspace is a separate copy. New independent helper declarations may be added inside these files while frozen original statements remain fixed; put scratch results in an editable owned file before nomination. " +
    'List every changed declaration since the assignment deliveryBaseCommit, including earlier unpublished or rejected drafts. ' +
    'For a new shared def or abbrev in an existing owned file, add kind:"definition". Its checked body is reusable; prove any claimed property separately. Each declaration may include description and explicit premises. Submit accepts 1–32 declarations, including original targets you have proved. ' +
    'Set helpersOnly:true to submit only standalone helpers and keep the current assignment open for resumption. ' +
    'The pending-writer-stop result acknowledges the request only: stop editing and return. The host confirms writer shutdown and checks actual source before publishing a delivery ID. ' +
    'Read your task feedback on the next assignment. Messages, notes and local checks remain advisory. ' +
    'Save reproducible findings in RESEARCH.md before returning; after writer shutdown the host records its fixed-commit advisory artifact. ' +
    'For an investigation with no formal delivery, return a useful summary without fabricating declarations. ' +
    'Only independent host checks of all frozen original targets can accept the original problem.'
  );
}

/** Refresh current work without promoting a prior task, peer message or Lead check into this member's result. */
export function agentTeamWorkerSection(
  state: Readonly<SolverRunState>,
  role: AgentTeamRole,
  assignment: AgentTeamAssignment,
): { section: ContextSection; inboxThrough: number; inboxPreviewThrough: number } {
  const worker = state.agentTeam?.workers.find(item => item.id === role.id);
  if (!worker) throw new Error('math_team_agent_unknown:' + role.id);
  const current = worker.tasks.find(item => item.id === assignment.taskId);
  if (!current || current.message !== assignment.message) throw new Error('math_team_assignment_changed');
  const overview = agentTeamOverview(state, { focusAgentId: role.id, assignmentTaskId: current.id });
  const own = overview.workers.find(item => item.id === role.id)!;
  const prior = own.tasks
    .filter(
      item =>
        item.id !== current.id && ['completed', 'failed', 'interrupted', 'cancelled', 'paused'].includes(item.status),
    )
    .at(-1);
  const inbox = agentTeamInboxPreview(state.agentTeam!, role.id, worker.cursor, worker.previewCursor);
  return {
    inboxThrough: inbox.through,
    inboxPreviewThrough: inbox.previewThrough,
    section: {
      id: 'agent-team-assignment',
      kind: 'assignment',
      text:
        'Current native task instructions (latest accepted followup; earlier instructions remain in native history; frozen problem and source constraints still apply):\n' +
        JSON.stringify({
          agentId: role.id,
          coordinator: 'lead',
          taskId: current.id,
          objective: assignment.message,
          objectiveRevision: current.objectiveRevision ?? 1,
          workKind: current.workKind,
          ...(current.routeId ? { routeId: current.routeId } : {}),
          deliveryExposures: worker.exposures ?? [],
          sourceCommit: assignment.sourceCommit,
          deliveryBaseCommit: current.seedCommit,
          cancelRequested: current.cancelRequested,
          pauseRequested: current.pauseRequested,
          previousTask: prior,
          ...overview,
          inbox,
        }),
    },
  };
}
