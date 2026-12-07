import fs from 'node:fs';
import path from 'node:path';
import { mathematicsRuntimeInstruction } from '../math/mathRuntimeEnvironment';
import { mathToolGuide } from '../math/mathTools';
import { PANTOGRAPH_MANIFEST_ENV } from '../math/pantographSession';
import { assertMathAgentSkillsCurrent, type MathAgentSkill } from '../runtime/agentSkills';
import type { MathAgentOptions } from '../runtime/agentSession';
import type { SolverRunState } from './archive';
import { compileContextSections, type ContextSection } from './contextCompiler';
import { continuationContextSection, readContinuationSnapshot } from './continuationInput';
import { solverProofFeedback } from './feedback';
import type { ContextAccess, ContextBundle, ResearchDispatchOptions } from './modules/context';
import { planApprovalStatus } from './planApproval';
import type { SolverProblem } from './problem';
import { materializeResearchToolHelp } from './researchToolHelp';
import { buildResearchToolGuide, researchToolCommand } from './researchToolGuide';
import { eligibleAgentTeamProfiles } from './agentTeamProfiles';

/** Leave the last fifth of the available team turn for request settlement and handoff. */
export function teamTurnTiming(
  maxTurnMs: number,
  remainingRunMs?: number,
): Pick<MathAgentOptions, 'turnTimeoutMs' | 'turnCheckpointMs'> {
  const turnTimeoutMs = Number.isFinite(maxTurnMs) && maxTurnMs > 0 ? maxTurnMs : undefined;
  const remaining =
    remainingRunMs !== undefined && Number.isFinite(remainingRunMs) && remainingRunMs > 0 ? remainingRunMs : undefined;
  const effectiveMs = Math.min(turnTimeoutMs ?? Infinity, remaining ?? Infinity);
  if (!Number.isFinite(effectiveMs)) return {};
  const turnCheckpointMs = Math.max(1, Math.floor(effectiveMs * 0.8));
  return turnTimeoutMs === undefined ? { turnCheckpointMs } : { turnTimeoutMs, turnCheckpointMs };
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
          : '\nSave any verified edits to editable Lean files and RESEARCH.md by the checkpoint. New requests stop after current work settles.'),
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
  const sharedTeam = state.agentTeam?.transport === 'codex-shared';
  const planningOnly = sharedTeam && state.planApproval && planApprovalStatus(state) !== 'approved';
  const { help, leanCheckCommand } = buildResearchToolGuide(
    problem,
    access,
    state.environmentDigest,
    sharedTeam ? 'shared-team' : 'solo',
  );
  const project = path.join(access.worktree, problem.projectRelative);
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
  const sharedTeamInstructions =
    'The team shares the run worktree. Lead uses Codex native collaboration and assigns at most one writer to each editable file at a time, including RESEARCH.md. ' +
    'Members edit only their assigned files and use a unique scratch file for each probe. For a single proof file, give it one writer and assign other members independent research or review. ' +
    'Save edits directly in the shared checkout and run check-lean on the saved files. Send Lead the paths, checked claims, assumptions, exact diagnostics and open gaps in a native message, then return. ' +
    'Record reusable findings in RESEARCH.md through its assigned writer. Do not commit, reset or merge. ' +
    'Lead assembles the proof, waits for members to finish or interrupts them, checks all editable Lean files with check-lean, and returns. ' +
    'The host confirms that all writers have stopped, freezes the shared sources and independently checks all original targets for acceptance.';
  help.section(
    sharedTeam ? 'shared team' : 'delivery',
    planningOnly
      ? 'This is a read-only planning turn. Save any planning notes under .scratch and return after publishing the route for approval.'
      : sharedTeam
        ? sharedTeamInstructions
        : ownDelivery,
    '',
  );
  const cards = delegation?.mode === 'team' ? delegation.personalExperts?.cards : undefined;
  if (sharedTeam && cards?.length)
    help.section(
      'User expert cards',
      cards
        .map(card => `### asset:${card.assetId} — ${card.name}\n\n${card.summary}\n\n${card.knowledge}`)
        .join('\n\n'),
      '',
    );
  materializeResearchToolHelp({ toolHelp: help.build() }, access.worktree);
  const editable = problem.ownedFiles.filter(file => !Object.hasOwn(problem.frozenFiles ?? {}, file));
  // Stable instructions survive both the full M4 wrapper and same-thread continuations.
  const cardCatalogue = cards?.length
    ? 'Read the User expert cards section of .scratch/theoremos-help.md when selecting expertise. Include the relevant card reference and guidance in the assignment.\n\n'
    : '';
  const preferred = delegation?.mode === 'team' ? delegation.preferredProfiles : undefined;
  const pathTools = [
    'check-lean',
    ...(access.corpusFile ? ['search-lean'] : []),
    ...(access.environment[PANTOGRAPH_MANIFEST_ENV] ? ['tactic-probe'] : []),
  ];
  const preferenceInstruction = preferred?.length
    ? 'User-preferred member profiles: ' +
      eligibleAgentTeamProfiles(path.dirname(skill.path))
        .filter(profile => preferred.includes(profile.id))
        .map(profile => profile.id + ' (' + profile.name + ')')
        .join(', ') +
      '. Include the selected expertise and relevant Skill reference in member assignments.\n\n'
    : '';
  const instructions = [
    planningOnly
      ? 'Plan a route for the frozen original Lean targets. Read the existing sources and keep all edits under .scratch.'
      : 'Prove the frozen original Lean targets.',
    !planningOnly && sharedTeam && sharedTeamInstructions,
    !planningOnly && preferenceInstruction,
    !planningOnly && cardCatalogue,
    !sharedTeam
      ? 'Your shell starts in the worktree root. Edit these paths: ' +
        JSON.stringify(editable.map(file => path.join(problem.projectRelative, file))) +
        '.'
      : `Lean project: ${project}. ${planningOnly ? 'Lean paths to inspect' : 'Editable Lean paths'} relative to it: ${JSON.stringify(editable)}.`,
    !planningOnly &&
      'Follow the task’s edit scope within the editable files. For a proof-only task, put helper facts inside the original proof using have or let. ' +
        'Preserve original declaration kinds, names, types, hypotheses, options and scopes, along with frozen definitions and existing imports.',
    problem.leanTaskEnvironment === 'standard'
      ? 'This project uses the Lean standard library. Tactics such as simp and omega are available. Mathlib tactics such as ring and nlinarith are unavailable.'
      : 'Pinned Mathlib imports are allowed in Mathlib projects without cycles.',
    'Proofs must be free of sorry, admit, native_decide, unsafe and new axioms. Work independently of external candidate solutions. Leave configuration, the Skill, host help and receipts intact.',
    !planningOnly &&
      leanCheckCommand &&
      'Check a first attempt early and use Lean’s goals and errors to revise it:\n' + leanCheckCommand,
    process.platform !== 'win32' && `From the worktree root, use ${pathTools.join(', ')} directly on PATH.`,
    planningOnly
      ? ''
      : sharedTeam
        ? 'For a probe, choose a unique .scratch/tmp/*.lean path in the Lean project and pass that project-relative path to --file.'
        : `For a probe, save ${JSON.stringify(path.join(project, '.scratch/tmp/Probe.lean'))} and check it with only --file '.scratch/tmp/Probe.lean'.`,
    !sharedTeam &&
      'Save progress in worktree-root RESEARCH.md before returning. The host confirms writer shutdown before checking saved sources. Only independent checks of all original targets can accept the proof.',
    !planningOnly && 'When all original targets compile without proof holes, return for independent verification.',
    state.compactSoloResearch
      ? 'Find other tools, delivery formats and optional research guidance in .scratch/theoremos-help.md.'
      : 'Use the pinned theoremos-research Skill for research methods. Find tool guidance in .scratch/theoremos-help.md.',
    toolSummary,
    mathematicsRuntimeInstruction(access.environment.DEEPSCIENTIST_MATH_ENV_FILE),
  ]
    .filter(Boolean)
    .join('\n');
  const mandatory: ContextSection[] = [];
  const feedback = [
    access.sourceFeedback,
    state.check && !state.check.passed
      ? solverProofFeedback(state.check, access.previousCheck, access.previousFailures)
      : undefined,
  ]
    .filter(Boolean)
    .join('\n\n');
  if (feedback) mandatory.push({ id: 'host-feedback', kind: 'feedback', text: feedback });
  const declarationFeedback = path.join(access.worktree, '.scratch/declaration-feedback.json');
  const hasDeclarationFeedback = !sharedTeam && fs.existsSync(declarationFeedback);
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
  return {
    instructions,
    mandatory,
    hasDeclarationFeedback,
    continuation,
  };
}

export function buildSkillResearchContext(
  problem: SolverProblem,
  state: Readonly<SolverRunState>,
  access: ContextAccess & { researchSkill: MathAgentSkill },
): ContextBundle {
  const { instructions, mandatory, continuation } = prepareSkillResearchContext(problem, state, access);
  const attachments =
    continuation &&
    continuationContextSection(continuation, researchToolCommand(access.root, access.tools), problem.projectRelative);
  const originalProblem: ContextSection = {
    id: 'original-problem',
    kind: 'problem',
    text:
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
    scope: 'original-problem-and-allowed-library',
    sources: { problemReceiptDigest: problem.receiptDigest },
  };
}
