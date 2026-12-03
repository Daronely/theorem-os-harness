import type { SolverRunState } from './archive';
import type { ContextSection } from './contextCompiler';
import { agentTeamDispatchBudget, agentTeamDispatchTask, agentTeamInboxPreview } from './agentTeamViews';

export type AgentTeamRole = Readonly<{ id: string; role: 'lead' | 'worker' }>;
export type AgentTeamAssignment = Readonly<{ taskId: string; message: string; sourceCommit: string }>;

/** Stable authority and identity; professional profiles live in the pinned skill and current assignment. */
export function agentTeamInstructions(role: AgentTeamRole, maxAgents: number): string {
  const shared =
    'Each member has a separate worktree. ' +
    "Call collaboration tools directly in their exposed namespace, not through functions.exec. A child's final answer is automatically delivered to its parent. " +
    'Use canonical agent paths or thread IDs with native tools and the observed workspace member IDs with theoremos_team. ' +
    'Use theoremos_team for checked handoffs and evidence.';
  if (role.role === 'lead')
    return (
      'You are the Lead of a flat mathematical research team (member ID lead, native path /root). ' +
      `Decide when to use native collaboration tools for independent gaps. Capacity is ${maxAgents} including you and idle members. ` +
      'Use spawn_agent with the assignment and optional Route: and Profiles: headers. Omit model and reasoning_effort to inherit the run configuration. ' +
      'Use followup_task to reuse a member and interrupt_agent to stop its turn while keeping its draft.\n' +
      'Only Lead dispatches, interrupts and adopts. Compare a checked delivery with the required Lean signature. Save before adopting by ID, then return so the host can apply it.\n' +
      shared
    );
  return (
    `You are a mathematical researcher and Lean proof writer; your workspace member ID is ${JSON.stringify(role.id)} and your coordinator is /root (lead). ` +
    'Use native send_message to share the first usable finding or blocker with its claim, assumptions and evidence. Members may message peers. ' +
    'Call submit for checked delivery or yield to record a dependency, then return. ' +
    'Only Lead dispatches and adopts. Do not spawn subteams or interrupt peers.\n' +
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
  const team = state.agentTeam;
  const worker = team?.workers.find(item => item.id === role.id);
  if (!team || !worker) throw new Error('math_team_agent_unknown:' + role.id);
  const current = worker.tasks.find(item => item.id === assignment.taskId);
  if (!current || current.message !== assignment.message) throw new Error('math_team_assignment_changed');
  const prior = worker.tasks.findLast(
    item =>
      item.id !== current.id && ['completed', 'failed', 'interrupted', 'cancelled', 'paused'].includes(item.status),
  );
  const inbox = agentTeamInboxPreview(team, role.id, worker.cursor, worker.previewCursor);
  const { error: currentError, failedCheck } = agentTeamDispatchTask(current);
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
          currentError,
          failedCheck,
          previousTask: prior && agentTeamDispatchTask(prior),
          landedHelpers: team.landedHelpers?.slice(-8).map(({ qualifiedName, file, commit }) => ({
            qualifiedName,
            file,
            commit,
          })),
          budget: agentTeamDispatchBudget(state),
          inbox,
          retrieval: 'Use route_summary for current team work or history and inspect-research for saved evidence.',
        }),
    },
  };
}
