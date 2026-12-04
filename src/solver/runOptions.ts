import { parseArgs } from 'node:util';
import { canonicalMathJson } from '../math/mathRuntimeIo';
import { nativeProcess } from '../math/nativeProcess';
import type { SolverRunState } from './archive';
import { legacyCollaborationRetired } from './researchRetirement';
import { DEFAULT_TEAM_AGENTS, MIN_TEAM_AGENTS, MAX_TEAM_AGENTS } from './teamCapacity';

function raw(args: string[]) {
  return parseArgs({
    args,
    options: {
      workspace: { type: 'string' },
      'receipt-file': { type: 'string' },
      'task-file': { type: 'string' },
      output: { type: 'string' },
      'build-manifest': { type: 'string' },
      model: { type: 'string', default: 'deepseek-flash' },
      effort: { type: 'string', default: 'high' },
      codex: { type: 'string' },
      resume: { type: 'boolean' },
      harness: { type: 'string' },
      'harness-executable': { type: 'string' },
      'harness-profile': { type: 'string' },
      'max-run-seconds': { type: 'string', default: '0' },
      'max-turns': { type: 'string', default: '0' },
      'max-total-tokens': { type: 'string', default: '0' },
      'prepare-timeout-seconds': { type: 'string', default: '0' },
      'max-turn-seconds': { type: 'string', default: '0' },
      'evaluator-command': { type: 'string' },
      'evaluator-timeout-seconds': { type: 'string', default: '0' },
      'proof-timeout-seconds': { type: 'string', default: '0' },
      'no-explanations': { type: 'boolean' },
      'no-original-tactics': { type: 'boolean' },
      'explanation-language': { type: 'string' },
      'proof-environment-cache-dir': { type: 'string' },
      'startup-only': { type: 'boolean' },
      'check-statement': { type: 'boolean' },
      help: { type: 'boolean' },
      'knowledge-base': { type: 'string' },
      'continuation-manifest': { type: 'string' },
      'library-catalog': { type: 'string' },
      'library-catalog-sha256': { type: 'string' },
      'continuation-source-run': { type: 'string' },
      method: { type: 'string', default: 'direct' },
      workers: { type: 'string' },
      'module-plan': { type: 'string' },
      scheduler: { type: 'string', default: 'plan' },
      coordination: { type: 'string' },
      'plan-approval': { type: 'boolean' },
      'research-mode': { type: 'string' },
      'skill-loading': { type: 'string' },
      'common-research-skill': { type: 'string' },
      'skill-delegation': { type: 'string' },
      'skill-max-agents': { type: 'string' },
      'agent-team': { type: 'string' },
      'skill-preferred-profiles': { type: 'string' },
      'skill-expert-cards-file': { type: 'string' },
      'portfolio-exploration': { type: 'boolean' },
      'portfolio-seconds': { type: 'string' },
    },
  }).values;
}
export type RunValues = ReturnType<typeof raw>;
export function parseRunOptions(args: string[], entryPoint: string): RunValues {
  if (nativeProcess) return nativeProcess.parseSolverOptions(args, entryPoint);
  const values = raw(args);
  if (values.help) return values;
  if (
    entryPoint === 'historical-component' ||
    values['portfolio-exploration'] ||
    values['portfolio-seconds'] !== undefined
  )
    throw new Error(legacyCollaborationRetired);
  const publicRun = entryPoint !== 'internal';
  if (publicRun && !values.resume) {
    if (
      (values.workers !== undefined && values.workers !== '1') ||
      values['skill-delegation'] === 'read-only' ||
      (values.coordination !== undefined && values.coordination !== 'independent') ||
      values['module-plan'] ||
      values.scheduler !== 'plan' ||
      (values['common-research-skill'] && values.workers !== '1')
    )
      throw new Error(
        'math_native_team_required: use --agent-team N for collaboration or your pinned historical revision for host scheduling experiments.',
      );
    const codex = (values.harness ?? 'codex') === 'codex';
    if (codex && values.workers === undefined && values['research-mode'] !== 'legacy' && !values['skill-delegation'])
      values['agent-team'] ??= values['skill-max-agents'] ?? String(DEFAULT_TEAM_AGENTS);
  }
  if (values['agent-team'] !== undefined) {
    if (
      (values['research-mode'] !== undefined && values['research-mode'] !== 'skill') ||
      (values['skill-delegation'] !== undefined && values['skill-delegation'] !== 'team') ||
      (values['skill-max-agents'] !== undefined && values['skill-max-agents'] !== values['agent-team'])
    )
      throw new Error('conflicting --agent-team and Skill research options');
    values['research-mode'] = 'skill';
    values['skill-delegation'] = 'team';
    values['skill-max-agents'] = values['agent-team'];
  }
  return values;
}
export type Strategy = {
  harness: string;
  model: string;
  coordination: 'independent' | 'cooperative';
  researchMode: string;
  skillLoading: string;
  commonLoading?: string;
  delegationMode?: string;
  maxAgents: number;
};
export function resolveRunStrategy(
  values: RunValues,
  savedConfiguration: SolverRunState | undefined,
  modelSpecified: boolean,
  customModules = false,
): Strategy {
  if (nativeProcess)
    return nativeProcess.solverStrategy(
      values,
      savedConfiguration && {
        coordination: savedConfiguration.coordination,
        agentHarness: { id: savedConfiguration.agentHarness?.id },
        model: savedConfiguration.model,
        researchMode: savedConfiguration.researchMode,
        researchSkill: { loading: savedConfiguration.researchSkill?.loading },
        commonResearchSkill: { loading: savedConfiguration.commonResearchSkill?.loading },
        researchDelegation: {
          mode: savedConfiguration.researchDelegation?.mode,
          maxAgents: savedConfiguration.researchDelegation?.maxAgents,
        },
        researchSkillWorkflow: savedConfiguration.researchSkillWorkflow,
      },
      modelSpecified,
      customModules,
    );
  if (
    values['skill-delegation'] === 'read-only' ||
    Number(values.workers) > 1 ||
    (!values.resume && values.coordination === 'cooperative' && !values['skill-delegation'])
  )
    throw new Error(legacyCollaborationRetired);
  if (values.workers !== undefined && values.workers !== '1') throw new Error('invalid --workers');
  const coordination =
    values.coordination ?? (savedConfiguration ? (savedConfiguration.coordination ?? 'cooperative') : 'independent');
  const harness = values.harness ?? savedConfiguration?.agentHarness?.id ?? 'codex';
  if (!['codex', 'claude-code', 'opencode', 'cli'].includes(harness)) throw new Error('invalid --harness');
  if (harness !== 'codex' && values.codex) throw new Error('--codex requires --harness codex');
  if (values.codex && values['harness-executable'] && values.codex !== values['harness-executable'])
    throw new Error('conflicting --codex and --harness-executable');
  if (harness !== 'codex' && !modelSpecified && !savedConfiguration)
    throw new Error('--model is required for --harness ' + harness);
  const model = savedConfiguration && !modelSpecified ? savedConfiguration.model : values.model!;
  const researchMode =
    values['research-mode'] ?? savedConfiguration?.researchMode ?? (harness === 'codex' ? 'legacy' : 'skill');
  if (!['legacy', 'skill'].includes(researchMode)) throw new Error('invalid --research-mode');
  const skillMode = researchMode === 'skill';
  const skillLoading =
    values['skill-loading'] ?? savedConfiguration?.researchSkill?.loading ?? (harness === 'codex' ? 'native' : 'file');
  if (!['native', 'file'].includes(skillLoading) || (!skillMode && values['skill-loading']))
    throw new Error('invalid --skill-loading');
  if (!(harness === 'codex') && skillLoading === 'native')
    throw new Error('math_harness_native_skill_loading_unsupported');
  const commonLoading = values['common-research-skill'] ?? savedConfiguration?.commonResearchSkill?.loading;
  if (commonLoading && (!['native', 'file'].includes(commonLoading) || (skillMode && commonLoading !== skillLoading)))
    throw new Error('invalid --common-research-skill');
  const delegationMode = values['skill-delegation'] ?? savedConfiguration?.researchDelegation?.mode;
  if ((delegationMode && (!skillMode || delegationMode !== 'team')) || (values['skill-max-agents'] && !delegationMode))
    throw new Error('invalid --skill-delegation');
  const maxAgents = Number(
    values['skill-max-agents'] ?? savedConfiguration?.researchDelegation?.maxAgents ?? DEFAULT_TEAM_AGENTS,
  );
  if (
    delegationMode &&
    (!Number.isSafeInteger(maxAgents) || maxAgents < MIN_TEAM_AGENTS || maxAgents > MAX_TEAM_AGENTS)
  )
    throw new Error('invalid --skill-max-agents');
  if (delegationMode === 'team' && harness !== 'codex') throw new Error('math_team_requires_codex_dynamic_tools');
  if (values['skill-preferred-profiles'] !== undefined && delegationMode !== 'team')
    throw new Error('invalid --skill-preferred-profiles: requires --skill-delegation team');
  if (values['skill-expert-cards-file'] !== undefined && delegationMode !== 'team')
    throw new Error('invalid --skill-expert-cards-file: requires --skill-delegation team');
  if (
    skillMode &&
    savedConfiguration &&
    !savedConfiguration.researchSkillWorkflow &&
    (coordination !== 'independent' ||
      values.method !== 'direct' ||
      values.scheduler !== 'plan' ||
      values['module-plan'] ||
      values['plan-approval'])
  )
    throw new Error('math_skill_research_requires_single_independent_direct');
  if (delegationMode === 'team' && (coordination !== 'independent' || values['module-plan']))
    throw new Error('math_team_requires_single_lead');
  if (values.method !== 'direct') throw new Error('invalid --method');
  if (!['plan', 'critical-path', 'continuation'].includes(values.scheduler!)) throw new Error('invalid --scheduler');
  if (customModules && values.scheduler !== 'plan') throw new Error('custom modules cannot combine with --scheduler');
  if (coordination !== 'independent' && coordination !== 'cooperative') throw new Error('invalid --coordination');
  if (values['module-plan'] && (customModules || values.scheduler !== 'plan'))
    throw new Error('--module-plan requires --scheduler plan and no injected modules');
  return {
    coordination,
    harness,
    model,
    researchMode,
    skillLoading,
    commonLoading,
    delegationMode,
    maxAgents,
  };
}
export function resolveRunLimits(values: RunValues, strategy: Strategy, savedApproval: boolean) {
  if (nativeProcess) {
    const limits = nativeProcess.solverLimits(values, strategy, savedApproval);
    for (const key of ['maxRunMs', 'proofTimeoutMs', 'preparationMs', 'maxTurnMs', 'maxTurns', 'evaluatorMs'] as const)
      if (limits[key] === 0) limits[key] = Infinity;
    return limits;
  }
  const required = (key: keyof RunValues) => {
    const v = values[key];
    if (typeof v !== 'string' || !v.trim()) throw new Error(`--${key} is required`);
    return v;
  };
  const limit = (key: keyof typeof values, unlimited = false): number => {
    const value = Number(required(key));
    if (!Number.isSafeInteger(value) || value < (unlimited ? 0 : 1)) throw new Error(`invalid --${key}`);
    return unlimited && value === 0 ? Infinity : value;
  };
  const maxRunMs = limit('max-run-seconds', true) * 1000;
  const proofTimeoutMs = limit('proof-timeout-seconds', true) * 1000;
  const preparationMs = limit('prepare-timeout-seconds', true) * 1000;
  const maxTurnMs = limit('max-turn-seconds', true) * 1000;
  const maxTurns = limit('max-turns', true);
  const maxTotalTokens = Number(values['max-total-tokens']);
  if (!Number.isSafeInteger(maxTotalTokens) || maxTotalTokens < 0) throw new Error('invalid --max-total-tokens');
  const evaluatorMs = limit('evaluator-timeout-seconds', true) * 1000;
  if (values['explanation-language'] !== undefined && !['zh', 'en'].includes(values['explanation-language']))
    throw new Error('invalid --explanation-language');
  if (values['continuation-source-run'] && strategy.researchMode !== 'skill')
    throw new Error('--continuation-source-run requires Skill research');
  const planApproval = values['plan-approval'] ?? savedApproval;
  if (planApproval && strategy.delegationMode !== 'team') throw new Error('--plan-approval requires a native team');
  if (values['continuation-source-run'] && values['continuation-manifest'])
    throw new Error('--continuation-source-run cannot combine with --continuation-manifest');
  return {
    maxRunMs,
    proofTimeoutMs,
    preparationMs,
    maxTurnMs,
    maxTurns,
    evaluatorMs,
    tokenLimit: maxTotalTokens,
    planApproval,
  };
}

type FrozenInput = {
  agentHarness?: unknown;
  researchMode: string;
  researchSkill?: unknown;
  commonResearchSkill?: unknown;
  researchDelegation?: unknown;
  plannedSession: unknown;
  hostLibrary: boolean;
  legacyMethod: boolean;
  coordination: string;
  planApproval: boolean;
  workspace: string;
  receiptDigest: string;
  worktree: string;
  identity: Record<string, string | undefined>;
};
export function frozenRunConfiguration(state: SolverRunState, input: FrozenInput) {
  const savedIdentity: Record<string, string | null> = {},
    expectedIdentity: Record<string, string | null> = {};
  for (const [key, value] of Object.entries(input.identity)) {
    savedIdentity[key] = (state[key as keyof SolverRunState] as string | undefined) ?? null;
    expectedIdentity[key] = value ?? null;
  }
  const saved = {
    agentHarness: state.agentHarness,
    researchMode: state.researchMode ?? 'legacy',
    researchSkill: state.researchSkill,
    commonResearchSkill: state.commonResearchSkill,
    researchDelegation: state.researchDelegation,
    plannedSession: state.agentSessionPlan,
    continuation: Boolean(state.continuationDigest),
    writer: Boolean(state.writerStopUnconfirmed),
    tokenLimit: state.tokenBudget?.maxTotalTokens ?? 0,
    coordination: state.coordination ?? 'cooperative',
    planApproval: Boolean(state.planApproval),
    schema: state.schema,
    workspace: state.problem.workspace,
    receiptDigest: state.problem.receiptDigest,
    worktree: state.worktree,
    identity: savedIdentity,
  };
  if (nativeProcess) return nativeProcess.solverFrozenConfiguration(saved, { ...input, identity: expectedIdentity });
  const equal = (a: unknown, b: unknown) => canonicalMathJson(a ?? null) === canonicalMathJson(b ?? null);
  if (!equal(saved.agentHarness, input.agentHarness)) throw new Error('math_resume_harness_identity_changed');
  if (
    saved.researchMode !== input.researchMode ||
    !equal(saved.researchSkill, input.researchSkill) ||
    !equal(saved.commonResearchSkill, input.commonResearchSkill) ||
    !equal(saved.researchDelegation, input.researchDelegation)
  )
    throw new Error('math_resume_research_strategy_changed');
  if (saved.plannedSession && !equal(saved.plannedSession, input.plannedSession))
    throw new Error('math_resume_session_plan_changed');
  if (input.hostLibrary && saved.continuation) throw new Error('library_knowledge_history_unauthorized');
  if (saved.writer)
    throw new Error('math_writer_stop_unconfirmed: recover into a new isolated workspace before resuming.');
  const restoreMethod = !state.methodDigest && input.legacyMethod;
  if (restoreMethod) savedIdentity.methodDigest = expectedIdentity.methodDigest;
  if (saved.coordination !== input.coordination) throw new Error('math_resume_coordination_changed');
  if (saved.planApproval !== input.planApproval) throw new Error('math_resume_plan_approval_changed');
  if (
    saved.schema !== 'deepscientist.math.solver.v1' ||
    saved.workspace !== input.workspace ||
    saved.receiptDigest !== input.receiptDigest ||
    saved.worktree !== input.worktree ||
    !equal(savedIdentity, expectedIdentity)
  )
    throw new Error('math_resume_identity_changed');
  return { tokenLimit: saved.tokenLimit, restoreMethod };
}
