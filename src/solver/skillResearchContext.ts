import fs from 'node:fs';
import path from 'node:path';
import { mathematicsRuntimeInstruction } from '../math/mathRuntimeEnvironment';
import { mathToolGuide } from '../math/mathTools';
import { assertMathAgentSkillsCurrent, type MathAgentSkill } from '../runtime/agentSkills';
import type { MathAgentOptions } from '../runtime/agentSession';
import type { SolverRunState } from './archive';
import { compileContextSections, type ContextSection } from './contextCompiler';
import { continuationContextSection, readContinuationSnapshot } from './continuationInput';
import { solverProofFeedback } from './feedback';
import type { ContextAccess, ContextBundle, ResearchDispatchOptions } from './modules/context';
import type { SolverProblem } from './problem';
import { materializeResearchToolHelp } from './researchToolHelp';
import { buildResearchToolGuide, researchToolCommand } from './researchToolGuide';
import { agentTeamInstructions, agentTeamWorkerDeliveryHelp, agentTeamWorkerSection } from './agentTeamContext';
import { agentTeamDispatchBudget, agentTeamDispatchTask, agentTeamRecentEvents } from './agentTeamViews';
import { agentTeamProfileSection, eligibleAgentTeamProfiles, resolveAgentTeamLeadProfile } from './agentTeamProfiles';

/** Leave the last fifth of a bounded team turn for request settlement and handoff. */
export function teamTurnTiming(maxTurnMs: number): Pick<MathAgentOptions, 'turnTimeoutMs' | 'turnCheckpointMs'> {
  return Number.isFinite(maxTurnMs) && maxTurnMs > 0
    ? { turnTimeoutMs: maxTurnMs, turnCheckpointMs: Math.max(1, Math.floor(maxTurnMs * 0.8)) }
    : {};
}

export function executionLimitsSections(limits: ContextAccess['executionLimits']): ContextSection[] {
  if (!limits) return [];
  const remaining = limits.remainingRunMs();
  const remainingRunMs = Number.isFinite(remaining) ? Math.max(0, Math.floor(remaining)) : undefined;
  const { turnCheckpointMs, turnTimeoutMs } = limits;
  if (remainingRunMs === undefined && turnTimeoutMs === undefined && turnCheckpointMs === undefined) return [];
  return [
    {
      id: 'execution-limits',
      kind: 'feedback',
      text:
        'Execution limits (milliseconds):\n' +
        JSON.stringify({ remainingRunMs, turnCheckpointMs, turnTimeoutMs }) +
        (turnCheckpointMs === undefined
          ? ''
          : '\nSave sources and RESEARCH.md by the checkpoint. New requests stop after current work settles.'),
    },
  ];
}

/** Only selected after this frozen responsibility was actually dispatched to the same native thread. */
export function skillResearchContinuationSection(
  problem: Pick<SolverProblem, 'receiptDigest'>,
  state: Pick<SolverRunState, 'environmentDigest'>,
): ContextSection {
  return {
    id: 'same-thread-skill-research',
    kind: 'continuation',
    text:
      'Continue the frozen task in this thread.\n' +
      JSON.stringify({ problemReceiptDigest: problem.receiptDigest, environmentDigest: state.environmentDigest }),
  };
}

export function agentTeamContextSection(state: Readonly<SolverRunState>): ContextSection {
  const team = state.agentTeam;
  return {
    id: 'agent-team',
    kind: 'feedback',
    text:
      'Team observations (advisory; receive updates through native messages):\n' +
      JSON.stringify({
        workers: team?.workers
          .filter(worker => worker.status !== 'stopped')
          .map(worker => {
            const current =
              worker.tasks.find(task => task.status === 'running') ??
              worker.tasks.find(task => task.status === 'queued') ??
              worker.tasks.findLast(task => task.status === 'paused');
            return {
              id: worker.id,
              nativePath: worker.native?.agentPath,
              status: worker.status,
              activity: worker.activity,
              task: current && agentTeamDispatchTask(current),
            };
          }),
        budget: agentTeamDispatchBudget(state),
        recentEvents: agentTeamRecentEvents(team, 'lead'),
        inbox:
          'Native messages carry addressed updates. Use route_summary for routes and deliveries, history for prior tasks, and inspect or inspect-research for saved evidence.',
      }),
  };
}

/** Stable host contracts and current facts; research methods live in the pinned skill. */
export function prepareSkillResearchContext(
  problem: SolverProblem,
  state: Readonly<SolverRunState>,
  access: ContextAccess & { researchSkill: MathAgentSkill },
) {
  const skill = access.researchSkill;
  assertMathAgentSkillsCurrent([skill]);
  if (
    !state.researchSkill ||
    state.researchSkill.digest !== skill.digest ||
    state.researchSkill.name !== skill.name ||
    state.researchSkill.loading !== skill.loading
  )
    throw new Error('math_research_skill_changed');
  if (access.knowledgeFile) {
    if (!access.knowledgeDigest || access.knowledgeDigest !== state.knowledgeDigest)
      throw new Error('math_knowledge_identity_changed');
  } else if (state.knowledgeDigest) throw new Error('math_knowledge_identity_missing');
  const delegation = state.researchDelegation;
  const team = delegation?.mode === 'team';
  const soloWorkspace = state.researchSkillWorkflow === 'full' && !team && !state.commonResearchSkill;
  const { help, leanCheckCommand } = buildResearchToolGuide(
    problem,
    access,
    state.environmentDigest,
    team,
    soloWorkspace,
  );
  const project = path.join(access.worktree, problem.projectRelative);
  const teamWorker = team && access.teamRole?.role === 'worker';
  if (teamWorker && !access.teamAssignment) throw new Error('math_team_assignment_missing');
  const mathGuide = access.mathTools && mathToolGuide(access.mathTools, access.worktree);
  const toolSummary = mathGuide ? help.section('math-tools', mathGuide.detail, mathGuide.summary) : '';
  const ownDelivery =
    'Save useful source and worktree-root RESEARCH.md before returning. The host confirms writer shutdown and freezes actual source. ' +
    'A successful check-lean covering every original proof file, with no remaining proof holes, also hands writing back automatically. ' +
    'Only independent host checks of all original targets can accept the original problem.\n' +
    'Only if you have at least one locally compiled standalone declaration ready for host checking, write ' +
    JSON.stringify(path.join(access.worktree, '.scratch/declaration-submission.json')) +
    ' containing ' +
    '{"declarations":[{"file":"OWNED_FILE.lean","name":"Qualified.helper","type":"COMPLETE_CLOSED_LEAN_TYPE"}]}, then stop editing and return. ' +
    'For type, you can paste the full Lean #check output. Preserve line breaks and indentation, especially around let and have. ' +
    'Never write an empty declarations array. Optional description and premises describe scope. The host verifies each actual declaration and complete type independently. ' +
    'Other incomplete goals may remain; a helper that depends on them or on new axioms is rejected. ' +
    'The request is consumed after the turn, and its host feedback is saved at .scratch/declaration-feedback.json. ' +
    'It never claims the original problem is solved. ' +
    'At a soft milestone, record progress and the exact obstruction in fewer than 20 lines in RESEARCH.md, then return.';
  if (state.compactSoloResearch)
    help.section('research-methods', 'Optional research references: ' + path.relative(access.worktree, skill.path), '');
  help.section(
    'delivery',
    teamWorker
      ? agentTeamWorkerDeliveryHelp()
      : team
        ? 'Member delivery contract, supplied by the host: ' +
          agentTeamWorkerDeliveryHelp() +
          '\n\n' +
          'The following declaration-submission file is only for your own Lead worktree; do not assign it to a member. ' +
          ownDelivery
        : ownDelivery,
    '',
  );
  materializeResearchToolHelp({ toolHelp: help.build() }, access.worktree);
  const editable = problem.ownedFiles.filter(file => !Object.hasOwn(problem.frozenFiles ?? {}, file));
  // Stable instructions survive both the full M4 wrapper and same-thread continuations.
  // Coordinator identity comes from the host, never from an assignment's Profiles line.
  const leadProfile = team && !teamWorker ? resolveAgentTeamLeadProfile(skill).section : undefined;
  const cards = team ? delegation.personalExperts?.cards : undefined;
  const cardCatalogue =
    !teamWorker && cards?.length
      ? 'User expert cards: select a relevant ID with Profiles:. Only its assigned member receives the card text. ' +
        JSON.stringify(
          cards.map(({ assetId, name, version, summary }) => ({ id: 'asset:' + assetId, name, version, summary })),
        ) +
        '\n\n'
      : '';
  const preferred = team && !teamWorker ? delegation.preferredProfiles : undefined;
  const preferenceInstruction = preferred?.length
    ? 'User-preferred member profiles: ' +
      eligibleAgentTeamProfiles(path.dirname(skill.path))
        .filter(profile => preferred.includes(profile.id))
        .map(profile => profile.id + ' (' + profile.name + ')')
        .join(', ') +
      '. ' +
      'Select these or other relevant catalogue IDs with Profiles:.\n\n'
    : '';
  const instructions = [
    teamWorker
      ? 'Research the current Lead assignment. The frozen original problem supplies background and source constraints; the assignment defines the result you own.'
      : 'Prove the frozen original Lean targets.',
    team && agentTeamInstructions(access.teamRole ?? { id: 'lead', role: 'lead' }, delegation.maxAgents),
    leadProfile?.text,
    preferenceInstruction,
    cardCatalogue,
    soloWorkspace
      ? 'Your shell starts in the worktree root. Edit these paths: ' +
        JSON.stringify(editable.map(file => path.join(problem.projectRelative, file))) +
        '.'
      : `Lean project: ${project}. Editable Lean paths relative to it: ${JSON.stringify(editable)}.`,
    'Follow the task’s edit scope within the editable files. For a proof-only task, put helper facts inside the original proof using have or let. ' +
      'Preserve original declaration kinds, names, types, hypotheses, options and scopes, along with frozen definitions and existing imports.',
    problem.leanTaskEnvironment === 'standard'
      ? 'This project uses the Lean standard library. Tactics such as simp and omega are available. Mathlib tactics such as ring and nlinarith are unavailable.'
      : 'Pinned Mathlib imports are allowed in Mathlib projects without cycles.',
    'Proofs must be free of sorry, admit, native_decide, unsafe and new axioms. Work independently of external candidate solutions. Leave configuration, the Skill, host help and receipts intact.',
    leanCheckCommand &&
      'Check a first attempt early and use Lean’s goals and errors to revise it:\n' + leanCheckCommand,
    `For a probe, save ${JSON.stringify(path.join(project, '.scratch/tmp/Probe.lean'))} and check it with only --file '.scratch/tmp/Probe.lean'.`,
    'Save progress in worktree-root RESEARCH.md before returning. The host confirms writer shutdown before checking saved sources. Only independent checks of all original targets can accept the proof.',
    !teamWorker && 'When all original targets compile without proof holes, return for independent verification.',
    state.compactSoloResearch
      ? 'Find other tools, delivery formats and optional research guidance in .scratch/theoremos-help.md.'
      : 'Use the pinned theoremos-research Skill for research methods. Find tools and delivery formats in .scratch/theoremos-help.md.',
    toolSummary,
    mathematicsRuntimeInstruction(access.environment.DEEPSCIENTIST_MATH_ENV_FILE),
  ]
    .filter(Boolean)
    .join('\n');
  const mandatory: ContextSection[] = [];
  const feedback = [
    access.sourceFeedback,
    !teamWorker && state.check && !state.check.passed
      ? solverProofFeedback(state.check, access.previousCheck, access.previousFailures)
      : undefined,
  ]
    .filter(Boolean)
    .join('\n\n');
  if (feedback) mandatory.push({ id: 'host-feedback', kind: 'feedback', text: feedback });
  const teamObservation = team && !teamWorker ? agentTeamContextSection(state) : undefined;
  if (teamObservation) mandatory.push(teamObservation);
  const declarationFeedback = path.join(access.worktree, '.scratch/declaration-feedback.json');
  const hasDeclarationFeedback = !teamWorker && fs.existsSync(declarationFeedback);
  if (hasDeclarationFeedback)
    mandatory.push({
      id: 'declaration-feedback',
      kind: 'feedback',
      text: `Declaration check feedback is saved at ${declarationFeedback}; read it before resubmitting those declarations.`,
    });
  if (Boolean(access.continuation) !== Boolean(state.continuationDigest))
    throw new Error('math_continuation_identity_missing');
  const continuation =
    access.continuation &&
    readContinuationSnapshot(access.continuation.file, state.continuationDigest!, {
      taskDigest: state.taskDigest,
      problemReceiptDigest: problem.receiptDigest,
    });
  mandatory.push({
    id: 'saved-work',
    kind: 'sources',
    text: 'Read current Lean sources and worktree-root RESEARCH.md as needed to continue saved work.',
  });
  const workerContext = teamWorker
    ? agentTeamWorkerSection(state, access.teamRole!, access.teamAssignment!)
    : undefined;
  const workerSections = workerContext
    ? [workerContext.section, agentTeamProfileSection(skill, access.teamAssignment!.message, cards)]
    : [];
  return {
    instructions,
    mandatory,
    teamObservation,
    hasDeclarationFeedback,
    continuation,
    workerContext,
    workerSections,
  };
}

export function buildSkillResearchContext(
  problem: SolverProblem,
  state: Readonly<SolverRunState>,
  access: ContextAccess & { researchSkill: MathAgentSkill },
): ContextBundle & { inboxThrough?: number; inboxPreviewThrough?: number } {
  const { instructions, mandatory, continuation, workerContext, workerSections } = prepareSkillResearchContext(
    problem,
    state,
    access,
  );
  const attachments =
    continuation &&
    continuationContextSection(continuation, researchToolCommand(access.root, access.tools), problem.projectRelative);
  const originalProblem: ContextSection = {
    id: 'original-problem',
    kind: 'problem',
    text:
      (workerContext ? 'Frozen original problem (background for your current Lead assignment):\n' : '') +
      access.taskText +
      '\n\n' +
      JSON.stringify({
        problemReceiptDigest: problem.receiptDigest,
        environmentDigest: state.environmentDigest,
        ...(problem.contract.informalStatement === access.taskText
          ? {}
          : { statement: problem.contract.informalStatement }),
        formalStatement: problem.contract.formalStatement,
        assumptions: problem.contract.assumptions,
        targets: problem.targets,
        baselineCommit: problem.baseCommit,
        ownedFiles: problem.ownedFiles,
        frozenFiles: Object.keys(problem.frozenFiles ?? {}),
      }),
  };
  const compile = (options: ResearchDispatchOptions = {}) =>
    compileContextSections({
      instructions,
      mandatory: [
        ...workerSections,
        ...executionLimitsSections(access.executionLimits),
        options.continuation ? skillResearchContinuationSection(problem, state) : originalProblem,
        ...mandatory,
        ...(attachments ? [attachments] : []),
        ...(options.checkpointInstruction
          ? [{ id: 'checkpoint', kind: 'checkpoint' as const, text: options.checkpointInstruction }]
          : []),
      ],
      maxContextBytes: access.maxContextBytes,
      maxOptionalContextBytes: access.maxOptionalContextBytes,
      inlineManifest: false,
    });
  const full = compile();
  const continued = compile({ continuation: true });
  return {
    instructions,
    ...full,
    continuationMessage: continued.message,
    continuationManifest: continued.manifest,
    compileDispatch: options =>
      options.checkpointInstruction || access.executionLimits
        ? compile(options)
        : options.continuation
          ? continued
          : full,
    inboxThrough: workerContext?.inboxThrough,
    inboxPreviewThrough: workerContext?.inboxPreviewThrough,
    scope: 'original-problem-and-allowed-library',
    sources: { problemReceiptDigest: problem.receiptDigest },
  };
}
