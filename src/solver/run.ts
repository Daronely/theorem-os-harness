import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { VerificationCheckpointError, withVerificationCheckpoints } from './verificationCheckpoint';
import { parseRunOptions, resolveRunStrategy, resolveRunLimits, frozenRunConfiguration } from './runOptions';
import { readMathBuildManifest } from '../math/mathBuildManifest';
import { MathGitError } from '../math/mathGit';
import { scheduleMathTimeout } from '../math/mathTimers';
import {
  mathDigest,
  readMathJson,
  readMathText,
  withMathRuntimeLease,
  writeMathJsonDurable,
  type MathLease,
} from '../math/mathRuntimeIo';
import {
  projectMathematicsRuntimeEnvironment,
  resolveMathematicsRuntimeEnvironment,
} from '../math/mathRuntimeEnvironment';
import { checkResolvedLeanToolchainReadiness } from '../math/leanToolchainReadiness';
import { prepareMathProofEnvironment, MATH_PROOF_ENVIRONMENT_ENV } from '../math/mathProofEnvironment';
import { DEFAULT_MATH_PROOF_ENVIRONMENT_CACHE_ROOT } from '../math/mathProofEnvironmentCache';
import { DEFAULT_LEAN_LIBRARY_CACHE_ROOT } from '../math/leanCompilationCache';
import { resolveMathematicsLakePackagesCache } from '../math/verifier';
import { bindLeanPackages, prepareLeanDiagnosticOverrides, runLeanDiagnostics } from '../math/leanDiagnostics';
import { assertMathCanonicalPath, isMathPathWithin } from '../math/paths';
import { git, readSolverProblem, assertSolverSources } from './problem';
import { solverSourceFeedback } from './feedback';
import {
  assertMathRetrievalCorpus,
  createMathRetrievalCorpus,
  type MathRetrievalCorpus,
} from '../math/mathRetrievalCorpus';
import { readSolverRunState, writeSolverRunState, type SolverRunState } from './archive';
import { solverModuleConfiguration, solverMethodDigest } from './modules/moduleIdentity';
import {
  configurableRuntimeModules,
  configuredRuntimeModules,
  defaultRuntimeConfigurations,
  directRuntimeModules,
  type RuntimeSolverModules,
} from './modules/runtime';
import { researchModulePlanSchema, type ResearchModulePlan } from './modules/policy';
import { concludeRun, type ResearchDriver } from './researchLoop';
import { runResearchLead, type WorkerAccess } from './research';
import { DEFAULT_TEAM_AGENTS } from './teamCapacity';
import { getPreferredAgentTeamProfiles } from './agentTeamProfiles';
import { readPersonalExperts } from './personalExperts';
import { evaluateSolverProof } from './evaluation';
import { solverProofIsCurrent } from './modules/evidence';
import { checkCodexProviderConnectivity } from '../runtime/codexConnectivity';
import { buildTokenBudget } from './usageBudget';
import { selectedDeepSeekProfile } from '../runtime/deepseek';
import { WESTLAKE_NATIVE_TEAM_UNSUPPORTED, selectedWestlakeProfile } from '../runtime/westlake';
import { selectedSub2apiProfile } from '../runtime/sub2api';
import { copyKnowledgeSnapshot } from './theoremKnowledgeStore';
import { readAuthorizedKnowledgeCatalog } from './theoremKnowledgeAuthorization';
import { ExecutionDeadline } from '../runtime/executionDeadline';
import { readInstalledLibrarySnapshot } from './installedLibraryContext';
import { indexKnowledgeContextSnapshot } from './knowledgeContext';
import { assertLibraryCatalogAccess, LibraryInstallationRequested } from './libraryAccess';
import { readLibraryCatalog } from './libraryCatalog';
import { readLeanTaskReceipt } from '../math/leanTask';
import {
  copyContinuationSnapshot,
  freezeContinuationInput,
  readContinuationInput,
  readContinuationSnapshot,
  type ContinuationSnapshot,
} from './continuationInput';
import { continuationSourceStateFile, seedSingleSolverContinuation } from './singleContinuationSeed';
import { assertActiveResearchState } from './researchRetirement';
import { verifierFailureDiagnostic } from './verifierFailure';
import type { SolverExplanations } from './automaticExplanations';
import { readMathAgentSkill } from '../runtime/agentSkills';
import { prepareResearchSkill, researchSkillIdentity } from './researchSkill';
import { prepareWorkerProject } from './workerProject';
import { prepareSolverRuntimeEnvironment } from './environment';
import {
  assertResearchHarnessCurrent,
  bindResearchHarness,
  researchHarness,
  researchHarnessEnvironment,
} from '../runtime/researchHarness';
import { readCliConfiguration } from '../runtime/cliConfiguration';
import { planMathAgentSession } from '../runtime/agentSessionPlan';
import { SingleSolverProofHandoff } from './singleSolverProofHandoff';
import { assertAgentTeamProcessesStopped } from './agentTeam';
import { buildAgentTeamContributions } from './agentTeamContributions';

const runSummary = (state: SolverRunState | undefined) => {
  const workers = state?.agentTeam
    ? [
        { ...state, id: 'lead', role: 'lead', turns: state.usageAccounting?.startedTurns ?? 0 },
        ...state.agentTeam.workers,
      ]
    : undefined;
  return {
    turns: state?.turns,
    dispatchCounts: state?.dispatchCounts,
    ...(state?.originalTacticAttempt ? { originalTacticAttempt: state.originalTacticAttempt } : {}),
    ...(state?.verifierFailure ? { verifierFailure: state.verifierFailure } : {}),
    usage: state?.teamUsage ?? state?.usage,
    tokenBudget: state?.tokenBudget,
    workers: workers?.map(worker => ({
      id: worker.id,
      role: worker.role,
      turns: worker.turns,
      dispatchCounts: worker.dispatchCounts,
      usage: worker.usage,
      error: worker.error,
    })),
  };
};

export async function runSolver(
  args: string[],
  root: string,
  customModules?: RuntimeSolverModules,
  hostSignal?: AbortSignal,
  entryPoint: 'internal' | 'cli' | 'historical-component' = 'internal',
  owner?: { drive: ResearchDriver; lockDescriptor: number; conclude: typeof concludeRun },
): Promise<number> {
  const values = parseRunOptions(args, entryPoint);
  if (values.help) {
    if (entryPoint === 'historical-component') {
      console.log('Run host scheduling experiments with their pinned historical TheoremOS revision.');
      return 0;
    }
    console.log(
      `Usage: theorem-os run --workspace DIR --task-file FILE --output FILE --build-manifest FILE [--receipt-file FILE] [--resume] [--agent-team N | --workers 1] [--plan-approval] [--model MODEL --effort LEVEL] [--max-run-seconds N --max-turns N --max-turn-seconds N] [--max-total-tokens N] [--prepare-timeout-seconds N] [--proof-timeout-seconds N] [--evaluator-command CMD --evaluator-timeout-seconds N] [--proof-environment-cache-dir DIR] [--startup-only] [--check-statement]\nUse 0 for --prepare-timeout-seconds, --max-run-seconds, --max-turns, --max-turn-seconds, --proof-timeout-seconds or --evaluator-timeout-seconds to disable that limit. All time, turn and token limits default to 0 (unlimited). With an explicit proof-check timeout, an expired check saves a resumable checkpoint and the identical candidate gets more time on its next check.\n--max-total-tokens defaults to 0 (unlimited). A finite value stops new model turns after provider-reported consumption reaches it; in-flight turns finish and may exceed it. Resume retains cumulative usage and the saved allowance unless explicitly changed.`,
    );
    console.log(
      '--knowledge-base FILE attaches an immutable saved-theorem catalog. Resume requires the same catalog digest. Historical knowledge never grants proof acceptance.',
    );
    console.log(
      `New Codex runs start one Lead who can delegate up to ${DEFAULT_TEAM_AGENTS - 1} members as needed. Use --agent-team N to set the total capacity (2..8 including Lead), or --workers 1 to disable delegation. Native collaboration requires the pinned Codex team backend and a compatible provider profile.`,
    );
    console.log(
      'New proof runs default to --effort high. Resume retains the saved effort when --effort is omitted; an explicit effort must match the frozen run.',
    );
    console.log(
      '--no-original-tactics skips the automatic Lean proof attempt before the first model request in a new solo run. Resume keeps the saved setting.',
      'Accepted proofs automatically generate audited explanations of every original target. --explanation-language zh|en selects the language (default zh; resume keeps the previous language). --no-explanations skips generation. The result.explanations field records progress and artifact/proof.md paths. Explanation failures preserve proof acceptance and exit code; --resume retries them without solving again. Explanation time and tokens are separate from solving limits.',
    );
    console.log(
      '--library-catalog FILE --library-catalog-sha256 DIGEST enables agent search/get/request against one pinned release. Installation requests end this frozen run for host-controlled continuation.',
    );
    console.log(
      '--continuation-manifest FILE attaches explicit historical sources and notes without changing the verbatim task file. Resume retains the frozen attachment identity; historical material remains advisory.',
    );
    console.log(
      '--continuation-source-run OLD_RESULT_OR_STATE initializes a new native team or solo Skill run from the old run, freshly checks its saved helpers, and starts solving in the same process. With --startup-only, the run freezes its continuation and checks saved helpers when resumed. Use --resume to retry an interrupted zero-turn initialization.',
    );
    console.log(
      '--check-statement also elaborates the target files at startup (theorem bodies may still be sorry) and fails with math_statement_check_failed on a Lean error; statement-diagnostics.json keeps the messages.',
    );
    console.log(
      '--plan-approval lets the native Lead publish an initial route for approval. Use inspect to read it and edit --approve-plan VERSION to approve it. Waiting pauses the solving clock.',
    );
    console.log(
      '--harness codex|claude-code|opencode|cli selects the agent for the pinned proof workflow. The additional harnesses run a single researcher and require Linux bubblewrap, an explicit --model and a dedicated --harness-profile DIR. --harness-executable overrides the native binary. Resume retains the frozen backend and session plan.',
    );
    console.log(
      '--harness cli runs any configured headless command using DEDICATED_PROFILE/cli.json: argv, stdin/file/argument input, text/JSON/JSONL output, optional exact native session resume and usage fields. Use --harness-profile DIR and an explicit --model; --harness-executable optionally overrides the configured executable. CLIs without reasoning control require explicit --effort none. Commands without native resume receive full context on every turn and continue from saved sources/notes. Missing or partial usage blocks further finite-budget dispatches. See docs/generic-cli.md.',
    );
    console.log(
      'Codex Lead delegates and communicates with native tools. theoremos_team handles route approval, saved-result lookup and checked proof handoffs. Configured limits are shared. Reproduce host scheduling experiments with their pinned historical revision.',
    );
    console.log(
      '--skill-preferred-profiles engineer,D011 optionally suggests member work roles and domain specialties from the pinned Skill to the team Lead. The Lead chooses actual assignments and may use other profiles. Omit for no preference on a new run; resume retains the saved selection.',
    );
    console.log(
      '--skill-expert-cards-file FILE freezes user-selected expert cards for a team run. Lead sees their catalogue and can select asset:<assetId> in a member assignment. Resume reuses the saved cards.',
    );
    console.log(
      'Team mode makes an early collaboration decision and exposes remaining run time and turn deadlines to every member. A finite --max-turn-seconds remains a hard ceiling; at 80% the host requests a checkpoint at the next model-request boundary, allowing the current response and tools to finish first. The overall deadline and cancellation remain hard stops; missing usage still blocks finite-budget continuation.',
    );
    return 0;
  }
  const specified = (key: string) => args.some(arg => arg === '--' + key || arg.startsWith('--' + key + '='));
  const publicRun = entryPoint !== 'internal';
  let savedConfiguration: SolverRunState | undefined;
  if (values.resume && values.output) {
    try {
      savedConfiguration = readSolverRunState(`${path.resolve(values.output)}.runtime/state.json`);
    } catch {
      /* The authoritative read under the run lease reports invalid resume state. */
    }
  }
  if (savedConfiguration) assertActiveResearchState(savedConfiguration);
  const strategyValues =
    publicRun && !values.resume && values['research-mode'] === undefined
      ? { ...values, 'research-mode': 'skill' }
      : values;
  const options = resolveRunStrategy(strategyValues, savedConfiguration, specified('model'), Boolean(customModules));
  values.model = options.model;
  const { coordination, researchMode, skillLoading, commonLoading, delegationMode, maxAgents } = options;
  const skillMode = researchMode === 'skill';
  const harness = researchHarness(options.harness);
  const configured = configuredRuntimeModules(values.method!, values.scheduler!);
  const baseModules = values['module-plan']
    ? configurableRuntimeModules(
        researchModulePlanSchema.parse(readMathJson(values['module-plan'])) as ResearchModulePlan,
        coordination,
        1,
      )
    : (customModules ?? configured);
  const modules: RuntimeSolverModules =
    harness.id === 'codex'
      ? baseModules
      : {
          ...baseModules,
          M1: {
            ...baseModules.M1,
            version: baseModules.M1.version + ':' + harness.id + ':v1',
            open:
              customModules && customModules.M1.open !== directRuntimeModules.M1.open
                ? customModules.M1.open
                : harness.open,
          },
        };
  const required = (key: keyof typeof values): string => {
    const value = values[key];
    if (typeof value !== 'string' || !value.trim()) throw new Error(`--${key} is required`);
    return value;
  };
  const { maxRunMs, proofTimeoutMs, preparationMs, maxTurnMs, maxTurns, evaluatorMs, tokenLimit, planApproval } =
    resolveRunLimits(values, options, Boolean(savedConfiguration?.planApproval));
  let maxTotalTokens = tokenLimit;
  const tokenLimitSpecified = specified('max-total-tokens');
  const effortSpecified = specified('effort');
  const workspace = fs.realpathSync(required('workspace'));
  const output = path.resolve(required('output'));
  assertMathCanonicalPath(output);
  if (isMathPathWithin(workspace, output)) throw new Error('math_output_must_be_outside_solver_workspace');
  fs.mkdirSync(path.dirname(output), { recursive: true, mode: 0o700 });
  const directory = `${output}.runtime`;
  fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
  assertMathCanonicalPath(directory);
  const stat = fs.statSync(directory);
  if (stat.mode & 0o077 || (process.getuid && stat.uid !== process.getuid()))
    throw new Error('math_state_directory_not_private');
  const stateFile = path.join(directory, 'state.json');
  const controller = new AbortController();
  const abort = () => controller.abort();
  const hostAbort = () => controller.abort(hostSignal?.reason);
  hostSignal?.addEventListener('abort', hostAbort, { once: true });
  if (hostSignal?.aborted) hostAbort();
  process.once('SIGINT', abort);
  process.once('SIGTERM', abort);
  const preparationStarted = Date.now();
  let preparing = true;
  let deadline = Infinity;
  let executionClock: ExecutionDeadline | undefined;
  const cancelPreparation = scheduleMathTimeout(abort, preparationMs);
  let ownedState: SolverRunState | undefined;
  let proofEnvironment: Awaited<ReturnType<typeof prepareMathProofEnvironment>> | undefined;
  let continuationSeeding = false;
  let continuationSourceRun =
    values['continuation-source-run'] && continuationSourceStateFile(values['continuation-source-run']);
  let ownsRun = false;
  let publishedExit: number | undefined;
  const emit = (event: string, details = {}) =>
    console.log(
      JSON.stringify({
        event,
        at: Date.now(),
        ...details,
        ...(ownedState
          ? {
              runId: ownedState.runId,
              problemReceiptDigest: ownedState.problem.receiptDigest,
              environmentDigest: ownedState.environmentDigest,
            }
          : {}),
      }),
    );
  const disposeProofEnvironment = async () => {
    const environment = proofEnvironment;
    proofEnvironment = undefined;
    await environment?.dispose();
  };
  const runWithLease = async (lease: MathLease): Promise<number> => {
    const execute = async (): Promise<number> => {
      const signal = lease.signal;
      const resumedState = values.resume ? readSolverRunState(stateFile) : undefined;
      if (resumedState) assertActiveResearchState(resumedState);
      const buildFile = fs.realpathSync(required('build-manifest'));
      const bundleRoot = path.join(root, 'out', 'main');
      readMathBuildManifest(buildFile, root, bundleRoot);
      const task = fs.readFileSync(required('task-file'), 'utf8');
      const receiptFile = values['receipt-file'] || path.join(workspace, 'active-problem.json');
      const problem = readSolverProblem(workspace, receiptFile);
      const assertHostProblemCurrent = () => {
        if (
          problem.libraryBinding?.hostConfiguration &&
          readSolverProblem(workspace, receiptFile).receiptDigest !== problem.receiptDigest
        )
          throw new Error('library_host_binding_changed');
      };
      if (
        problem.libraryBinding?.hostConfiguration &&
        (values['continuation-manifest'] || values['continuation-source-run'])
      )
        throw new Error('library_knowledge_history_unauthorized');
      if (values['library-catalog'] || values['library-catalog-sha256']) assertLibraryCatalogAccess(problem);
      if (Boolean(values['library-catalog']) !== Boolean(values['library-catalog-sha256']))
        throw new Error('math_library_catalog_pin_missing');
      const libraryCatalog =
        values['library-catalog'] && readLibraryCatalog(values['library-catalog'], values['library-catalog-sha256']);
      if (
        libraryCatalog &&
        (problem.kind !== 'lean-task' ||
          readLeanTaskReceipt(problem.activeProblemPath).environmentDigest !==
            libraryCatalog.identity.environmentDigest)
      )
        throw new Error('math_library_catalog_environment_changed');
      const continuationIdentity = { taskDigest: mathDigest(task), problemReceiptDigest: problem.receiptDigest };
      const continuationInput = values['continuation-manifest']
        ? readContinuationInput(values['continuation-manifest'], continuationIdentity)
        : undefined;
      let continuation: ContinuationSnapshot | undefined;
      const worktree = path.join(directory, 'worktree');
      const profileArgument = values['harness-profile'] ?? savedConfiguration?.agentHarness?.profile;
      if (harness.id !== 'codex' && !profileArgument)
        throw new Error('--harness-profile is required for --harness ' + harness.id);
      const profile = profileArgument
        ? fs.realpathSync(profileArgument)
        : process.env.CODEX_HOME || path.join(os.homedir(), '.config/deepscientist/math-sol-codex');
      const cli = harness.id === 'cli' ? readCliConfiguration(profile) : undefined;
      const codexWestlake = harness.id === 'codex' ? selectedWestlakeProfile(profile) : undefined;
      // Historical runs keep the transport frozen by their existing checkpoint.
      const nativeTeamRun =
        delegationMode === 'team' && (!values.resume || resumedState?.agentTeam?.transport === 'native-agent-control');
      const westlakeTeamError =
        WESTLAKE_NATIVE_TEAM_UNSUPPORTED + ': select a native-compatible Codex profile such as the Responses gateway.';
      if (!values.resume && codexWestlake && nativeTeamRun) throw new Error(westlakeTeamError);
      const sourceEnvironment = { ...process.env };
      // Explicit CLI-only inputs, including unusually named credentials, never enter host Lean.
      for (const key of cli?.inheritEnvironment ?? []) delete sourceEnvironment[key];
      const preparedEnvironment = prepareSolverRuntimeEnvironment(sourceEnvironment);
      let { environment: env, corpusFile, corpusBytes, corpus } = preparedEnvironment;
      const { mathTools } = preparedEnvironment;
      const executable =
        values['harness-executable'] ??
        values.codex ??
        savedConfiguration?.agentHarness?.executable ??
        (nativeTeamRun
          ? process.env.THEOREMOS_CODEX_BACKEND_EXECUTABLE || path.join(root, 'out/codex-backend/codex')
          : (cli?.executable ??
            (harness.id === 'codex'
              ? process.env.DEEPSCIENTIST_MATH_CODEX_EXECUTABLE || 'codex'
              : harness.id === 'claude-code'
                ? 'claude'
                : 'opencode')));
      // Historical Codex checkpoints retain their existing binding; explicit new flags opt into full launch identity.
      const pinHarness =
        harness.id !== 'codex' ||
        specified('harness-executable') ||
        specified('harness-profile') ||
        Boolean(savedConfiguration?.agentHarness) ||
        nativeTeamRun;
      const agentHarness = pinHarness
        ? bindResearchHarness(harness.id, executable, profile, process.env, values.model)
        : undefined;
      const harnessEnvironment =
        harness.id === 'codex'
          ? undefined
          : researchHarnessEnvironment(harness.id, process.env, { profile, model: values.model! });
      const assertHarnessCurrent = agentHarness
        ? () => assertResearchHarnessCurrent(agentHarness, harnessEnvironment ?? {}, values.model)
        : undefined;
      const sub2apiProfile =
        modules.M1.open === directRuntimeModules.M1.open ? selectedSub2apiProfile(profile) : undefined;
      const westlakeProfile = modules.M1.open === directRuntimeModules.M1.open ? codexWestlake : undefined;
      const providerProfile =
        modules.M1.open === directRuntimeModules.M1.open
          ? (selectedDeepSeekProfile(profile) ?? sub2apiProfile ?? westlakeProfile)
          : undefined;
      const knowledge = values['knowledge-base']
        ? readAuthorizedKnowledgeCatalog(
            values['knowledge-base'],
            workspace,
            values['receipt-file'] || path.join(workspace, 'active-problem.json'),
          )
        : undefined;
      if (cli && !cli.efforts.includes(resumedState && !effortSpecified ? resumedState.effort : values.effort!))
        throw new Error('math_cli_effort_unsupported');
      const skillFile = path.join(root, 'skills/theoremos-research/SKILL.md');
      const loadedSkill = skillMode ? readMathAgentSkill(skillFile, skillLoading as 'native' | 'file') : undefined;
      const researchSkill = loadedSkill && researchSkillIdentity(loadedSkill);
      const commonSkill = commonLoading
        ? (loadedSkill ?? readMathAgentSkill(skillFile, commonLoading as 'native' | 'file'))
        : undefined;
      const commonResearchSkill = commonSkill && researchSkillIdentity(commonSkill);
      const savedTeam = resumedState?.researchDelegation;
      const requestedProfiles =
        values['skill-preferred-profiles']?.split(',') ??
        (savedTeam?.mode === 'team' ? savedTeam.preferredProfiles : undefined);
      const preferredProfiles =
        delegationMode === 'team' && requestedProfiles
          ? getPreferredAgentTeamProfiles(loadedSkill!, requestedProfiles)
          : undefined;
      const personalExperts =
        values['skill-expert-cards-file'] !== undefined
          ? readPersonalExperts(values['skill-expert-cards-file'])
          : savedTeam?.mode === 'team'
            ? savedTeam.personalExperts
            : undefined;
      const researchDelegation: SolverRunState['researchDelegation'] =
        delegationMode === 'team'
          ? {
              mode: 'team',
              maxAgents,
              ...(preferredProfiles?.length ? { preferredProfiles } : {}),
              ...(personalExperts && { personalExperts }),
            }
          : undefined;
      const compactSoloResearch = resumedState
        ? resumedState.compactSoloResearch
        : publicRun &&
          skillMode &&
          harness.id === 'codex' &&
          !delegationMode &&
          !commonSkill &&
          !specified('skill-loading');
      const sessionSkill = compactSoloResearch ? undefined : (loadedSkill ?? commonSkill);
      const plannedSession = planMathAgentSession(
        harness.id,
        {
          ...(sessionSkill ? { skills: [sessionSkill] } : {}),
          completedOutput: new SingleSolverProofHandoff(problem, worktree, () => {}).output,
        },
        cli,
      );
      const identity = {
        taskDigest: mathDigest(task),
        buildDigest: mathDigest(fs.readFileSync(buildFile)),
        providerProfile: providerProfile?.profile,
        providerProfileDigest: providerProfile?.digest,
        environmentDigest: preparedEnvironment.environmentDigest,
        evaluatorDigest: mathDigest(values['evaluator-command'] || 'host-default'),
        model: values.model!,
        effort: resumedState && !effortSpecified ? resumedState.effort : values.effort!,
        methodDigest: solverMethodDigest(modules, coordination),
        knowledgeDigest: knowledge?.digest,
        libraryCatalogDigest: libraryCatalog ? libraryCatalog.identity.catalogDigest : undefined,
      };
      // Generation prepares its own proof environment; do not freeze solver worktree mounts into its resumable identity.
      const explanationEnv = env;
      const explainAccepted = async (state: SolverRunState, result: Record<string, unknown>, worktree: string) => {
        const previous = result.explanations as SolverExplanations | undefined;
        const language =
          (values['explanation-language'] as 'zh' | 'en' | undefined) ?? (previous?.language === 'en' ? 'en' : 'zh');
        if (values['no-explanations']) {
          if (!previous) {
            result.explanations = {
              status: 'disabled',
              language,
              directory: path.join(directory, 'explanations', language),
              targets: [],
            };
            try {
              lease.assertOwned();
              writeMathJsonDurable(output, result);
            } catch {
              emit('explanation_failed', { reason: 'automatic_explanation_failed', output });
            }
          }
          return;
        }
        cancelPreparation();
        try {
          await disposeProofEnvironment();
          const { generateSolverExplanations } = await import('./automaticExplanations');
          await generateSolverExplanations({
            problem: state.problem,
            worktree,
            directory,
            root,
            buildManifest: buildFile,
            language,
            writer: {
              model: state.model,
              effort: state.effort,
              profile: agentHarness?.profile ?? profile,
              executable: agentHarness?.executable ?? executable,
              ...(agentHarness ? { agentHarness } : {}),
            },
            env: explanationEnv,
            signal,
            onEvent: emit,
            onUpdate: summary => {
              lease.assertOwned();
              result.explanations = summary;
              writeMathJsonDurable(output, result);
            },
          });
        } catch {
          // The accepted result was saved first. A generation or persistence error never invalidates that proof.
          const failed = result.explanations as SolverExplanations | undefined;
          if (!failed || failed.status === 'running') {
            result.explanations = {
              status: signal.aborted ? 'stopped' : 'error',
              language,
              directory: path.join(directory, 'explanations', language),
              targets: (failed?.targets ?? []).map(target =>
                target.status === 'pending' || target.status === 'running'
                  ? { ...target, status: signal.aborted ? 'stopped' : 'error', reason: 'automatic_explanation_failed' }
                  : target,
              ),
            };
            try {
              lease.assertOwned();
              writeMathJsonDurable(output, result);
            } catch {
              /* Keep the already-persisted accepted proof result. */
            }
          }
          emit('explanation_failed', { reason: 'automatic_explanation_failed', output });
        }
      };
      const moduleConfiguration = solverModuleConfiguration(modules);
      let state: SolverRunState;
      let sourceFeedback: string | undefined;
      let leadSkill: WorkerAccess['researchSkill'];
      const prepareSkill = (worktree: string) => {
        const expected = state.researchSkill ?? state.commonResearchSkill;
        return expected && prepareResearchSkill(root, worktree, expected, state.problem);
      };
      if (values.resume) {
        state = resumedState!;
        if (values['no-original-tactics'] && state.originalTacticsEnabled)
          throw new Error('math_resume_original_tactics_changed');
        if (
          continuationSourceRun &&
          state.pendingContinuationSource &&
          continuationSourceRun !== continuationSourceStateFile(state.pendingContinuationSource)
        )
          throw new Error('math_resume_continuation_changed');
        continuationSourceRun ??= state.pendingContinuationSource;
        assertAgentTeamProcessesStopped(state);
        const frozen = frozenRunConfiguration(state, {
          agentHarness,
          researchMode,
          researchSkill,
          commonResearchSkill,
          researchDelegation,
          plannedSession,
          coordination,
          planApproval,
          workspace,
          receiptDigest: problem.receiptDigest,
          worktree,
          identity,
          hostLibrary: Boolean(problem.libraryBinding?.hostConfiguration),
          legacyMethod: defaultRuntimeConfigurations.has(modules) && coordination === 'cooperative',
        });
        if (!tokenLimitSpecified) maxTotalTokens = frozen.tokenLimit;
        if (frozen.restoreMethod) state.methodDigest = identity.methodDigest;
        if (state.continuationDigest) {
          continuation = readContinuationSnapshot(
            path.join(directory, 'continuation.json'),
            state.continuationDigest,
            continuationIdentity,
          );
          if (continuationInput && continuationInput.digest !== state.continuationDigest)
            throw new Error('math_resume_continuation_changed');
        } else if (continuationInput) throw new Error('math_resume_continuation_changed');
        // Use the current authoritative receipt instead of trusting nested archived source policy.
        state.problem = problem;
        leadSkill = prepareSkill(state.worktree);
        sourceFeedback = solverSourceFeedback(state.problem, state.worktree);
        assertSolverSources(state.problem, workspace);
        if (state.phase === 'finished' && fs.existsSync(output)) {
          const result = readMathJson(output) as Record<string, unknown> & {
            status: string;
            runId: string;
            solution_commit: string;
          };
          if (result.status === 'evaluated_passed' || result.status === 'evaluated_failed') {
            assertSolverSources(state.problem, state.worktree);
            if (
              !state.check?.passed ||
              result.runId !== state.runId ||
              result.solution_commit !== state.check.commit ||
              !solverProofIsCurrent(state.problem, state.worktree, state.check) ||
              !solverProofIsCurrent(state.problem, workspace, state.check)
            )
              throw new Error('math_resume_completed_proof_changed');
            if (result.status === 'evaluated_passed') await explainAccepted(state, result, state.worktree);
            return result.status === 'evaluated_passed' ? 0 : 2;
          }
        }
        if (codexWestlake && nativeTeamRun) throw new Error(westlakeTeamError);
      } else {
        if (fs.existsSync(stateFile) || fs.existsSync(output)) throw new Error('math_run_exists_use_resume');
        if (git(workspace, ['status', '--porcelain', '--untracked-files=no']))
          throw new Error('math_workspace_has_uncommitted_sources');
        if (continuationInput) continuation = freezeContinuationInput(continuationInput, directory);
        ownsRun = true;
        state = {
          schema: 'deepscientist.math.solver.v1',
          runId: crypto.randomUUID(),
          problem,
          ...identity,
          ...(agentHarness ? { agentHarness } : {}),
          agentSessionPlan: plannedSession,
          ...(compactSoloResearch && { compactSoloResearch: true as const }),
          ...(researchSkill ? { researchMode: 'skill', researchSkill, researchSkillWorkflow: 'full' } : {}),
          ...(skillMode &&
          !values['no-original-tactics'] &&
          !delegationMode &&
          !commonResearchSkill &&
          !continuation &&
          !continuationSourceRun &&
          !customModules &&
          !values['module-plan']
            ? { originalTacticsEnabled: true as const }
            : {}),
          ...(commonResearchSkill ? { commonResearchSkill } : {}),
          ...(researchDelegation ? { researchDelegation } : {}),
          ...(nativeTeamRun
            ? {
                agentTeam: {
                  schema: 'theorem-os.agent-team.v1' as const,
                  transport: 'native-agent-control' as const,
                  workers: [],
                  events: [],
                  deliveries: [],
                  adoptions: [],
                  operations: [],
                },
              }
            : {}),
          ...(continuation ? { continuationDigest: continuation.digest } : {}),
          ...(continuationSourceRun ? { pendingContinuationSource: continuationSourceRun } : {}),
          worktree,
          phase: 'prepared',
          turns: 0,
          dispatchCounts: {},
          workerCount: 1,
          coordination,
          ...(planApproval ? { planApproval } : {}),
          moduleConfiguration,
          tokenBudget: buildTokenBudget(
            maxTotalTokens,
            [],
            westlakeProfile ? 'provider-observed-upstream-request-limit' : undefined,
          ),
        };
        git(workspace, ['worktree', 'add', '--detach', state.worktree, problem.baseCommit]);
        writeSolverRunState(stateFile, state);
        leadSkill = prepareSkill(state.worktree);
      }
      ownsRun = true;
      ownedState = state;
      state.tokenBudget = buildTokenBudget(
        maxTotalTokens,
        [state, ...(state.agentTeam?.workers ?? [])],
        state.tokenBudget?.enforcement,
      );
      const save = () => {
        lease.assertOwned();
        writeSolverRunState(stateFile, state);
      };
      const prepareProject = (worktree: string) => {
        const project = prepareWorkerProject(worktree, state.problem);
        if (sourcePackages) bindLeanPackages(project, sourcePackages);
        return project;
      };
      const sourceProject = path.join(workspace, problem.projectRelative);
      const sourcePackages = resolveMathematicsLakePackagesCache(sourceProject, env);
      if (!sourcePackages) {
        const manifestFile = path.join(sourceProject, 'lake-manifest.json');
        const manifest = fs.existsSync(manifestFile)
          ? (readMathJson(manifestFile) as { packages?: unknown })
          : undefined;
        if (Array.isArray(manifest?.packages) && manifest.packages.length) {
          emit('preparation_failed', {
            workerId: 'solver',
            diagnostics:
              'No manifest-compatible Lake package cache is configured. Supply a trusted cache with the pinned Git revisions; sandboxed verification never downloads dependencies.',
          });
          throw new Error('math_lake_packages_unavailable');
        }
      }
      const project = prepareProject(state.worktree);
      if (!values.resume) sourceFeedback = solverSourceFeedback(state.problem, state.worktree);
      if (sourceFeedback) {
        state.check = undefined;
        save();
      }
      if (values['startup-only']) {
        const connectivity =
          modules.M1.open === directRuntimeModules.M1.open
            ? await checkCodexProviderConnectivity({ env, signal, profile })
            : {
                status: 'not-required',
                diagnostics: 'The custom execution component does not use the built-in Codex provider.',
              };
        writeMathJsonDurable(path.join(directory, 'provider-connectivity.json'), connectivity);
        if (connectivity.status === 'unavailable') {
          emit('preparation_failed', { workerId: 'solver', diagnostics: connectivity.diagnostics });
          throw new Error('math_codex_provider_unreachable');
        }
      }
      const readiness = checkResolvedLeanToolchainReadiness({ projectRoot: project, env, timeoutMs: 180_000 });
      writeMathJsonDurable(path.join(directory, 'toolchain-readiness.json'), readiness);
      if (readiness.status !== 'ready') {
        emit('preparation_failed', { workerId: 'solver', diagnostics: readiness.diagnostics });
        throw new Error('math_lean_toolchain_unavailable');
      }
      if (sourcePackages) {
        // Model-side path overrides are regenerated after binding the frozen packages.
        // Their worktree-specific paths must not invalidate the preparation cache on resume.
        const overrides = path.join(project, '.lake', 'package-overrides.json');
        assertMathCanonicalPath(overrides);
        fs.rmSync(overrides, { force: true });
        proofEnvironment = await prepareMathProofEnvironment(project, sourcePackages, {
          env,
          signal,
          deadlineAt: preparationStarted + preparationMs,
          cacheRoot: values['proof-environment-cache-dir'] || DEFAULT_MATH_PROOF_ENVIRONMENT_CACHE_ROOT,
          onProgress: phase => emit('proof_environment', { phase }),
        });
        env = { ...env, [MATH_PROOF_ENVIRONMENT_ENV]: proofEnvironment.environmentValue };
      }
      const checkDependencies = async (
        workerId: string,
        projectRoot: string,
        timeoutMs = preparationMs - (Date.now() - preparationStarted),
      ) => {
        if (sourcePackages) prepareLeanDiagnosticOverrides(projectRoot);
        const diagnostics = await runLeanDiagnostics({
          projectRoot,
          files: [...new Set(problem.targets.map(target => target.proofPath))],
          dependenciesOnly: true,
          excludedFiles: problem.ownedFiles,
          env,
          signal,
          timeoutMs,
          onProgress: file => emit('dependency_check', { workerId, file }),
        });
        writeMathJsonDurable(
          path.join(directory, workerId === 'solver' ? 'preparation-diagnostics.json' : `preparation-${workerId}.json`),
          diagnostics,
        );
        if (diagnostics.exitCode !== 0 || diagnostics.timedOut) {
          emit('preparation_failed', {
            workerId,
            timedOut: diagnostics.timedOut,
            diagnostics: (diagnostics.stderr || diagnostics.stdout || 'Lean dependency check did not finish.').slice(
              0,
              2000,
            ),
          });
          throw new Error('math_lean_dependencies_failed');
        }
        return diagnostics;
      };
      const diagnostics = await checkDependencies('solver', project);
      const checkSources = modules.M2.checkPreparedSources?.bind(undefined, problem.baseCommit) ?? runLeanDiagnostics;
      // Library-pack modules are only advisory until Lean accepts them in this environment, without sorry.
      if (problem.frozenFiles && Object.keys(problem.frozenFiles).length) {
        emit('library_pack_check', { files: Object.keys(problem.frozenFiles).length });
        const library = await checkSources({
          projectRoot: project,
          files: Object.keys(problem.frozenFiles),
          env,
          signal,
          timeoutMs: preparationMs - (Date.now() - preparationStarted),
          onProgress: file => emit('library_pack_check', { file }),
          sharedLibraryCache: { root: DEFAULT_LEAN_LIBRARY_CACHE_ROOT, files: problem.frozenFiles },
          onSharedCache: (phase, file) => emit('library_pack_cache', { phase, ...(file ? { file } : {}) }),
        });
        writeMathJsonDurable(path.join(directory, 'library-pack-diagnostics.json'), library);
        const sorry =
          'messages' in library &&
          library.messages?.find(message => /declaration uses '?sorry'?/u.test(message.message));
        if (library.exitCode !== 0 || library.timedOut || sorry) {
          emit('preparation_failed', {
            workerId: 'solver',
            timedOut: library.timedOut,
            diagnostics: (sorry
              ? `${sorry.file ?? ''} ${sorry.message}`
              : library.stderr || library.stdout || 'Library-pack check did not finish.'
            ).slice(0, 2000),
          });
          throw new Error('math_library_pack_failed');
        }
      }
      // A generated statement (auto-library spec) must elaborate before any model turn tries to prove it.
      if (values['check-statement']) {
        const statement = await checkSources({
          projectRoot: project,
          files: [...new Set(problem.targets.map(target => target.proofPath))],
          env,
          signal,
          timeoutMs: preparationMs - (Date.now() - preparationStarted),
          onProgress: file => emit('statement_check', { file }),
        });
        writeMathJsonDurable(path.join(directory, 'statement-diagnostics.json'), statement);
        if (statement.exitCode !== 0 || statement.timedOut) {
          emit('preparation_failed', {
            workerId: 'solver',
            timedOut: statement.timedOut,
            diagnostics: (statement.stderr || statement.stdout || 'Statement check did not finish.').slice(0, 2000),
          });
          throw new Error('math_statement_check_failed');
        }
      }
      let corpusCreated = false;
      if (!corpusFile && sourcePackages && fs.existsSync(path.join(sourcePackages, 'mathlib', 'Mathlib'))) {
        corpusFile = path.join(project, '.lake', 'retrieval-corpus.json');
        if (!fs.existsSync(corpusFile)) {
          if (state.retrievalDigest) throw new Error('math_corpus_identity_changed');
          emit('library_index', { phase: 'creating', package: 'mathlib' });
          corpus = await createMathRetrievalCorpus(project, ['mathlib']);
          corpusCreated = true;
          signal.throwIfAborted();
          writeMathJsonDurable(corpusFile, corpus);
        }
        corpusBytes = Buffer.from(readMathText(corpusFile), 'utf8');
        corpus ??= JSON.parse(corpusBytes.toString('utf8')) as MathRetrievalCorpus;
        const digest = mathDigest(corpusBytes);
        if (state.retrievalDigest && state.retrievalDigest !== digest) throw new Error('math_corpus_identity_changed');
        state.retrievalDigest = digest;
        save();
        env = {
          ...env,
          DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS: corpusFile,
          DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256: digest,
        };
      }
      const retrievalRoot = corpus?.projectSubdirectory ? state.worktree : project;
      if (corpusFile) {
        if (
          corpus?.projectSubdirectory &&
          corpus.projectSubdirectory !== state.problem.projectRelative.replaceAll(path.sep, '/')
        )
          throw new Error('math_corpus_project_mismatch');
        // Creation already verifies every frozen source; persisted inputs need a fresh check.
        if (!corpusCreated) assertMathRetrievalCorpus(retrievalRoot, corpus);
        emit('library_index', { phase: 'ready', sourceFiles: corpus!.sources.length });
      }
      assertHostProblemCurrent();
      const installedLibrary = readInstalledLibrarySnapshot(problem, state.environmentDigest);
      const knowledgeSnapshot =
        knowledge &&
        indexKnowledgeContextSnapshot({
          digest: knowledge.digest,
          base: {
            entries: knowledge.base.entries,
            evidence: knowledge.base.evidence,
            contexts: knowledge.base.contexts,
            routeFindings: knowledge.base.routeFindings,
          },
        });
      const prepareAccess = (
        workerId: string,
        workerRoot: string,
        workerProject: string,
        workerCorpus: string | undefined,
        pinnedSkill: WorkerAccess['researchSkill'],
      ): WorkerAccess => {
        const workerContinuation = continuation && copyContinuationSnapshot(continuation, workerProject);
        assertHostProblemCurrent();
        let knowledgeFile: string | undefined;
        if (knowledge) {
          if (knowledge.base.libraryAuthorization)
            readAuthorizedKnowledgeCatalog(
              values['knowledge-base']!,
              workspace,
              values['receipt-file'] || path.join(workspace, 'active-problem.json'),
              knowledge.digest,
            );
          knowledgeFile = path.join(workerProject, '.lake', 'theorem-knowledge.json');
          copyKnowledgeSnapshot(knowledge, values['knowledge-base']!, knowledgeFile);
        }
        const environmentFile = path.join(directory, `environment-${workerId}.json`);
        const environment = {
          ...env,
          DEEPSCIENTIST_MATH_ENV_FILE: environmentFile,
          DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS: workerCorpus,
        };
        writeMathJsonDurable(environmentFile, projectMathematicsRuntimeEnvironment(environment), 0o400);
        return {
          environment: resolveMathematicsRuntimeEnvironment(environment),
          corpusFile: workerCorpus,
          ...(harnessEnvironment ? { harnessEnvironment } : {}),
          ...(assertHarnessCurrent ? { assertHarnessCurrent } : {}),
          ...(cli ? { nativeContinuity: cli.session.mode !== 'fresh' } : {}),
          ...(pinnedSkill ? { researchSkill: pinnedSkill } : {}),
          ...(state.commonResearchSkill && pinnedSkill ? { commonResearchSkill: pinnedSkill } : {}),
          retrievalRoot: corpus?.projectSubdirectory ? workerRoot : workerProject,
          ...(mathTools ? { mathTools } : {}),
          ...(installedLibrary ? { installedLibrary } : {}),
          ...(libraryCatalog
            ? {
                libraryCatalog: {
                  file: path.resolve(values['library-catalog']!),
                  digest: libraryCatalog.identity.catalogDigest,
                },
              }
            : {}),
          ...(workerContinuation ? { continuation: workerContinuation } : {}),
          ...(problem.libraryBinding?.hostConfiguration
            ? {
                assertKnowledgeCurrent: () => {
                  if (knowledge)
                    readAuthorizedKnowledgeCatalog(knowledgeFile!, workspace, receiptFile, knowledge.digest);
                  else assertHostProblemCurrent();
                },
              }
            : {}),
          ...(knowledge ? { knowledgeFile, knowledgeDigest: knowledge.digest, knowledgeSnapshot } : {}),
        };
      };
      let leadAccess = prepareAccess('solver', state.worktree, project, corpusFile, leadSkill);
      const prepareTeamWorker = async (workerId: string, workerWorktree: string): Promise<WorkerAccess> => {
        signal.throwIfAborted();
        const accessId = 'team-' + workerId;
        const workerProject = prepareProject(workerWorktree);
        const lake = path.join(workerProject, '.lake');
        await checkDependencies(accessId, workerProject, Math.min(preparationMs, executionClock!.remainingMs()));
        let workerCorpusFile: string | undefined;
        if (corpusFile) {
          workerCorpusFile = path.join(lake, 'retrieval-corpus.json');
          assertMathCanonicalPath(workerCorpusFile);
          if (fs.existsSync(workerCorpusFile)) {
            if (mathDigest(readMathText(workerCorpusFile)) !== env.DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256)
              throw new Error('math_corpus_identity_changed');
          } else fs.writeFileSync(workerCorpusFile, corpusBytes!, { mode: 0o400, flag: 'wx' });
        }
        return prepareAccess(accessId, workerWorktree, workerProject, workerCorpusFile, prepareSkill(workerWorktree));
      };
      if (continuationSourceRun) {
        state.pendingContinuationSource = continuationSourceRun;
        save();
        continuationSeeding = true;
        await seedSingleSolverContinuation({
          sourceRun: continuationSourceRun,
          run: stateFile,
          root,
          buildManifest: buildFile,
          signal,
          lease,
          preparedEnvironment: env,
          timeoutMs: maxRunMs === Infinity ? Infinity : Math.max(1, preparationMs - (Date.now() - preparationStarted)),
          deferChecks: values['startup-only'],
          onProgress: emit,
          onSeeded: seeded => {
            state = ownedState = seeded;
          },
        });
        continuationSeeding = false;
        if (!state.continuationDigest) throw new Error('math_continuation_identity_missing');
        continuation = readContinuationSnapshot(
          path.join(directory, 'continuation.json'),
          state.continuationDigest,
          continuationIdentity,
        );
        leadAccess = prepareAccess('solver', state.worktree, project, corpusFile, leadSkill);
      }
      emit('ready', {
        runId: state.runId,
        worktree: state.worktree,
        workers: [{ id: 'solver', role: 'lead', worktree: state.worktree, ownedFiles: state.problem.ownedFiles }],
      });
      emit('preparation_finished', { durationMs: Date.now() - preparationStarted, dependencies: diagnostics.phases });
      if (values['startup-only']) {
        writeMathJsonDurable(output, {
          schema: 'deepscientist.math.run.v2',
          runId: state.runId,
          problemId: state.problem.contract.problemId,
          status: 'prepared',
          startup_only: true,
          evaluator: { status: 'skipped' },
          stateFile,
        });
        return 0;
      }
      signal.throwIfAborted();
      cancelPreparation();
      preparing = false;
      state.solveStartedAt = Date.now();
      state.solveFinishedAt = undefined;
      state.solveWaitingMs = 0;
      deadline = state.solveStartedAt + maxRunMs;
      executionClock = new ExecutionDeadline(maxRunMs, abort);
      const executionBudget = {
        remainingMs: () => executionClock!.remainingMs(),
        setWaiting: (waiting: boolean) => {
          const previous = executionClock!.waiting;
          executionClock!.setWaiting(waiting);
          state.solveWaitingMs = executionClock!.waitingMs();
          if (previous !== executionClock!.waiting)
            emit(executionClock!.waiting ? 'plan_approval_wait_started' : 'plan_approval_wait_ended');
        },
      };
      emit('solve_started', { budgetMs: maxRunMs, maxTurnMs });
      const winner = await withVerificationCheckpoints(
        {
          environmentDigest: state.environmentDigest,
          problemReceiptDigest: state.problem.receiptDigest,
          checkpoints: (state.verificationCheckpoints ??= []),
          save,
          emit,
        },
        () =>
          runResearchLead({
            drive: owner?.drive,
            state,
            access: leadAccess,
            modules,
            root,
            buildFile,
            taskText: task,
            executable: agentHarness?.executable ?? executable,
            profile,
            signal,
            deadline,
            executionBudget,
            maxTurns,
            maxTurnMs,
            maxTotalTokens,
            proofTimeoutMs,
            prepareTeamWorker,
            save,
            emit,
          }),
      );
      executionClock.stop();
      state.solveWaitingMs = executionClock.waitingMs();
      state.solveFinishedAt = Date.now();
      let evaluation: Record<string, unknown> = { status: 'skipped', reason: 'proof_incomplete' };
      if (winner?.check.passed) {
        state.phase = 'evaluating';
        save();
        readMathBuildManifest(buildFile, root, bundleRoot);
        const evaluationStarted = Date.now();
        emit('evaluation_started', { workerId: state.winningWorker ?? 'solver' });
        evaluation = await evaluateSolverProof(state.problem, winner.check, env, signal, {
          command: values['evaluator-command'],
          timeoutMs: evaluatorMs,
          teamContributions:
            state.agentTeam?.transport === 'native-agent-control' && state.agentTeam.deliveries.length > 0,
        });
        emit('evaluation_finished', { status: evaluation.status, durationMs: Date.now() - evaluationStarted });
      }
      state.phase = 'finished';
      save();
      const { status, code } = (owner?.conclude ?? concludeRun)({
        aborted: signal.aborted,
        evaluation: String(evaluation.status),
        limited: Boolean(state.tokenBudget?.reason),
      });
      const result = {
        schema: 'deepscientist.math.run.v2',
        runId: state.runId,
        problemId: state.problem.contract.problemId,
        status,
        run_outcome: status,
        solution_commit: state.check?.passed ? state.check.commit : null,
        solver_ready_receipt_valid: state.check?.passed === true,
        completion_signal_valid: evaluation.status === 'passed',
        evaluator: evaluation,
        ...runSummary(state),
        ...(state.agentTeam?.transport === 'native-agent-control'
          ? { teamContributions: buildAgentTeamContributions(state, evaluation) }
          : {}),
        ...(status === 'runtime_error' && typeof evaluation.reason === 'string' ? { reason: evaluation.reason } : {}),
        ...(status === 'limit_reached' && state.tokenBudget?.reason ? { reason: state.tokenBudget.reason } : {}),
        solveWallMs: state.solveFinishedAt - state.solveStartedAt,
        solveExecutionMs: executionClock.executionMs(),
        solveWaitingMs: state.solveWaitingMs,
        stateFile,
        winningWorker: state.winningWorker,
      };
      writeMathJsonDurable(output, result);
      if (status === 'evaluated_passed') await explainAccepted(state, result, winner!.worktree);
      emit('finished', { status, output });
      return code;
    };
    try {
      const code = await execute();
      await disposeProofEnvironment();
      publishedExit = code;
      return code;
    } catch (error) {
      // Cleanup remains under the run lock; preserve the execution error if cleanup also fails.
      try {
        await disposeProofEnvironment();
      } catch {
        /* The original failure controls the checkpoint. */
      }
      if (!ownsRun) {
        emit('rejected', {
          reason: error instanceof Error ? error.message : 'math_runtime_error',
          ...(error instanceof MathGitError ? { git: error.diagnostic } : {}),
        });
        return 1;
      }
      lease.assertOwned();
      const checkpoint = error instanceof VerificationCheckpointError;
      const libraryRequest = error instanceof LibraryInstallationRequested ? error : undefined;
      executionClock?.stop();
      const status =
        controller.signal.aborted || checkpoint
          ? 'limit_reached'
          : libraryRequest
            ? 'library_requested'
            : 'runtime_error';
      // Initialization owns durable progress before its final in-memory handoff.
      if (continuationSeeding) ownedState = readSolverRunState(stateFile);
      if (ownedState) {
        // A zero-turn continuation can retry any preparation step, including
        // snapshot distribution and startup-only output after the seed handoff.
        if (!(preparing && continuationSourceRun && ownedState.phase === 'prepared')) ownedState.phase = 'finished';
        if (ownedState.solveStartedAt && !ownedState.solveFinishedAt) ownedState.solveFinishedAt = Date.now();
        if (executionClock) ownedState.solveWaitingMs = executionClock.waitingMs();
        ownedState.error =
          controller.signal.aborted || checkpoint || libraryRequest
            ? undefined
            : error instanceof Error
              ? error.message
              : 'math_runtime_error';
        const verification = verifierFailureDiagnostic(error);
        if (verification) ownedState.verifierFailure = verification;
        writeSolverRunState(stateFile, ownedState);
      }
      writeMathJsonDurable(output, {
        schema: 'deepscientist.math.run.v2',
        status,
        run_outcome: status,
        reason: controller.signal.aborted
          ? preparing
            ? 'math_preparation_stopped'
            : 'math_run_stopped'
          : error instanceof Error
            ? error.message
            : 'math_runtime_error',
        runId: ownedState?.runId,
        problemId: ownedState?.problem.contract.problemId,
        ...runSummary(ownedState),
        ...(ownedState?.solveStartedAt && ownedState.solveFinishedAt
          ? { solveWallMs: ownedState.solveFinishedAt - ownedState.solveStartedAt }
          : {}),
        ...(executionClock
          ? { solveExecutionMs: executionClock.executionMs(), solveWaitingMs: executionClock.waitingMs() }
          : {}),
        ...(libraryRequest
          ? { libraryRequest: { request: libraryRequest.request, worktree: libraryRequest.worktree } }
          : {}),
        evaluator: { status: 'skipped' },
        stateFile,
      });
      publishedExit = controller.signal.aborted || checkpoint ? 4 : 1;
      emit('finished', { status, output, ...(error instanceof MathGitError ? { git: error.diagnostic } : {}) });
      return publishedExit;
    }
  };
  try {
    return await withMathRuntimeLease(
      {
        lockPath: path.join(directory, 'run.lock'),
        flockExecutable: '/usr/bin/flock',
        signal: controller.signal,
        inheritedDescriptor: owner?.lockDescriptor,
      },
      runWithLease,
    );
  } catch (error) {
    // The lease has ended. A cancelled operation can already have published its final checkpoint.
    if (publishedExit !== undefined) return publishedExit;
    emit('rejected', { reason: error instanceof Error ? error.message : 'math_runtime_error' });
    return controller.signal.aborted ? 4 : 1;
  } finally {
    executionClock?.stop();
    cancelPreparation();
    hostSignal?.removeEventListener('abort', hostAbort);
    process.removeListener('SIGINT', abort);
    process.removeListener('SIGTERM', abort);
  }
}
