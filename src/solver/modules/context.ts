import path from 'node:path';
import fs from 'node:fs';
import { mathDigest, canonicalMathJson, readMathText } from '../../math/mathRuntimeIo';
import { assertMathCanonicalPath } from '../../math/paths';
import { readLeanResidualGoalSnapshot } from '../../math/leanResidualGoals';
import { mathematicsRuntimeInstruction } from '../../math/mathRuntimeEnvironment';
import { MATH_TOOLS_SHA256_ENV, mathToolsInstruction, type MathTools } from '../../math/mathTools';
import { CERTIFICATE_KERNEL_MODULE, isCertificateSlotFile } from '../../math/certificateSlots';
import { isTheoryModuleFile, THEORY_MODULE_NAMESPACE } from '../../math/theoryModules';
import { DECLARATION_INDEX_FILE } from '../declarationIndex';
import type { SolverRunState } from '../archive';
import { committedSource, type SolverProblem } from '../problem';
import type { ProofCheck } from './evidence';
import { solverProofFeedback, type SolverFailure } from '../feedback';
import { isFeasibilityReview, isFinalCandidateReview, type CooperativeAction } from '../tasks';
import type { StatementAction, StatementReview } from '../statementReview';
import {
  knowledgeContextConsumers,
  knowledgeContextSections,
  type KnowledgeContextSnapshot,
  type KnowledgeRetrieval,
} from '../knowledgeContext';
import { continuationContextSection, readContinuationSnapshot, type ContinuationSnapshot } from '../continuationInput';
import { continuationReferenceSection, referenceQuery } from '../continuationSearch';
import { knowledgeApplicationContextSections } from '../knowledgeApplications';
import { installedLibraryContextSections } from '../installedLibraryContext';
import type { LibraryAccess } from '../libraryAccess';
import {
  compileContextSections,
  compileTaskContext,
  frozenSourceContext,
  TaskContextError,
  type CompiledContext,
  type ContextManifest,
  type ContextSection,
} from '../contextCompiler';
import type { CustomResearchModule, ResearchModuleSlot } from './policy';
import { assertMathAgentSkillsCurrent, type MathAgentSkill } from '../../runtime/agentSkills';
import { buildWorkflowResearchGuide } from '../researchGuidance';
import {
  executionLimitsSections,
  prepareSkillResearchContext,
  skillResearchContinuationSection,
} from '../skillResearchContext';
import type { AgentTeamAssignment, AgentTeamRole } from '../agentTeamContext';
import { researchSkillIdentity } from '../researchSkill';
import { buildResearchToolGuide, longCommandGuidance, researchToolCommand } from '../researchToolGuide';
import type { ResearchToolHelp } from '../researchToolHelp';

export type ContextAccess = Readonly<{
  teamRole?: AgentTeamRole;
  teamAssignment?: AgentTeamAssignment;
  /** Dispatch-time observations; execution and request admission remain host enforced. */
  executionLimits?: Readonly<{ turnTimeoutMs?: number; turnCheckpointMs?: number; remainingRunMs(): number }>;
  root: string;
  /** The bundled Agent commands (scripts/build-agent-tools.ts) for shells that cannot read `root`; default `root`/bin/math.ts. */
  tools?: string;
  worktree: string;
  environment: NodeJS.ProcessEnv;
  taskText: string;
  continuation?: ContinuationSnapshot;
  /** Read and digest-bound by the run; its instruction is advisory and needs no file access here. */
  mathTools?: MathTools;
  corpusFile?: string;
  knowledgeFile?: string;
  knowledgeDigest?: string;
  knowledgeSnapshot?: KnowledgeContextSnapshot;
  installedLibrary?: KnowledgeContextSnapshot;
  libraryCatalog?: LibraryAccess;
  retrievalRoot: string;
  sourceFeedback?: string;
  previousCheck?: ProofCheck;
  previousFailures?: readonly SolverFailure[];
  assignment?: CooperativeAction;
  /** Prompt byte allowance only; this does not limit solving time or turns. */
  maxContextBytes?: number;
  maxOptionalContextBytes?: number;
  customModuleRules?: readonly CustomResearchModule[];
  /** Same mathematical skill for every explicitly controlled comparison arm. */
  researchSkill?: MathAgentSkill;
  /** Pure fixture context; real frozen problems always load their committed source. */
  frozenContexts?: Readonly<Record<string, string>>;
}>;
export type ContextBundle = Readonly<{
  assignment?: CooperativeAction;
  toolHelp?: ResearchToolHelp;
  instructions: string;
  message: string;
  /** Same-thread dispatch compiled under the same byte budget as the full context. */
  continuationMessage?: string;
  continuationManifest?: ContextManifest;
  /** Recompile before dispatch so an added checkpoint instruction participates in selection and accounting. */
  compileDispatch?: (options: ResearchDispatchOptions, current?: ContextBundle) => CompiledContext;
  scope: 'original-problem-and-allowed-library' | 'fixed-statement';
  sources: Readonly<{ problemReceiptDigest: string }>;
  manifest?: ContextManifest;
  knowledgeRetrievals?: readonly (KnowledgeRetrieval & { included: boolean; omissionReason?: string })[];
}>;

export type ResearchDispatchOptions = Readonly<{
  continuation?: boolean;
  taskSwitch?: boolean;
  checkpointInstruction?: string;
}>;
const dispatchPrefix = (text?: string): ContextSection[] =>
  text
    ? [
        {
          id: 'dispatch-checkpoint-instruction',
          kind: 'checkpoint',
          text,
        },
      ]
    : [];

/** Finalize the exact message before the host saves its manifest or opens a model turn. */
function compileCustomDispatch(
  context: ContextBundle,
  options: ResearchDispatchOptions,
  preserveInventory = true,
): CompiledContext {
  const continued = options.continuation || (options.taskSwitch && context.continuationMessage !== undefined);
  const previous = continued ? (context.continuationManifest ?? context.manifest) : context.manifest;
  const message = continued ? (context.continuationMessage ?? context.message) : context.message;
  const sourceManifest = preserveInventory
    ? continued && context.continuationMessage !== context.message
      ? context.continuationManifest
      : context.manifest
    : undefined;
  let compiled = compileContextSections({
    instructions: context.instructions,
    mandatory: [
      ...dispatchPrefix(options.checkpointInstruction),
      { id: 'dispatch-message', kind: 'continuation', text: message },
    ],
    maxContextBytes: previous?.maxBytes,
    maxOptionalContextBytes: previous?.maxOptionalBytes,
    requiredTaskIds: sourceManifest?.requiredTaskIds,
    omitted: sourceManifest?.omitted,
    inlineManifest: false,
  });
  if (sourceManifest)
    compiled = {
      ...compiled,
      manifest: {
        ...compiled.manifest,
        included: [
          ...compiled.manifest.included.filter(item => item.id === 'dispatch-checkpoint-instruction'),
          ...sourceManifest.included,
        ],
        optionalBytes: sourceManifest.optionalBytes,
        mandatoryBytes: compiled.manifest.usedBytes - sourceManifest.optionalBytes,
      },
    };
  return compiled;
}

/** Finalize the actual M4 output, including replacements of the built-in prompt. */
export function finalizeResearchDispatch(context: ContextBundle, options: ResearchDispatchOptions = {}): ContextBundle {
  const compiled = context.compileDispatch?.(options, context) ?? compileCustomDispatch(context, options);
  return withResearchDispatch(context, compiled);
}

function withResearchDispatch(context: ContextBundle, compiled: CompiledContext): ContextBundle {
  return {
    ...context,
    ...compiled,
    ...(context.knowledgeRetrievals
      ? {
          knowledgeRetrievals: context.knowledgeRetrievals.map(retrieval => ({
            ...retrieval,
            included: compiled.manifest.included.some(item => item.id === retrieval.sectionId),
            omissionReason: compiled.manifest.omitted.find(item => item.id === retrieval.sectionId)?.reason,
          })),
        }
      : {}),
  };
}

/** Backtranslation is built from the formal snapshot alone, in a fresh session. */
export function buildStatementReviewContext(
  review: StatementReview,
  action: StatementAction,
  problemReceiptDigest: string,
): ContextBundle {
  const blind = action.kind === 'backtranslate';
  const instructions =
    'You are the Independent Reviewer of one fixed Lean declaration. Read only STATEMENT.json and the supplied definitions in this workspace. ' +
    'Do not read parent directories, other workspaces, git history, task journals or external candidate solutions. Leave all snapshot inputs unchanged; write only RESEARCH.md. ' +
    'Use the Lean-exported elaboration in STATEMENT.json to resolve names, coercions and imported definitions. Flag relevant ambiguous or unavailable definitions instead of guessing. ' +
    'A translation or review is advisory and grants no Lean proof acceptance. Bound tool output in bytes.\n' +
    (blind
      ? 'Translate the Lean statement into mathematics using its formal context only. State all quantifiers, assumptions and relevant definitions explicitly. ' +
        'The intended mathematical explanation is deliberately withheld. Write the translation as ordinary Markdown in RESEARCH.md.\n'
      : 'Compare the saved independent backtranslation with the intended mathematics and premises below. Check missing hypotheses, changed quantifiers and changes of meaning. ' +
        'Write one JSON object in RESEARCH.md: {"verdict":"accepted|changes_requested"}. Optional summary and evidenceRefs explain the decision. ' +
        'Plain JSON or a math/json fence is accepted. The host binds your response to the fixed snapshot.\n');
  return {
    instructions,
    scope: 'fixed-statement',
    sources: { problemReceiptDigest },
    message:
      'Cooperative assignment:\n' +
      JSON.stringify(action) +
      '\n\nRead the fixed formal snapshot in STATEMENT.json.\n' +
      (blind
        ? ''
        : '\nIntended mathematics:\n' +
          review.intendedStatement +
          '\nPremises:\n' +
          JSON.stringify(review.premises) +
          '\nSaved independent backtranslation:\n' +
          JSON.stringify(review.translation)),
  };
}

/** M4 builds prompts from the host's scoped cooperation view; hints remain advisory. */
export function buildResearchContext(
  task: SolverProblem,
  state: Readonly<SolverRunState>,
  access: ContextAccess,
): ContextBundle {
  const skillWorkflow = state.researchMode === 'skill' && state.researchSkillWorkflow === 'full';
  if (skillWorkflow) {
    if (
      !access.researchSkill ||
      canonicalMathJson(researchSkillIdentity(access.researchSkill)) !== canonicalMathJson(state.researchSkill)
    )
      throw new Error('math_research_skill_changed');
  }
  // A native team's approval record uses the historical cooperation shape for storage only.
  const nativeTeam = state.researchDelegation?.mode === 'team';
  const cooperation = nativeTeam ? undefined : state.cooperation;
  if (Boolean(access.continuation) !== Boolean(state.continuationDigest))
    throw new Error('math_continuation_identity_missing');
  if (access.continuation && access.continuation.digest !== state.continuationDigest)
    throw new Error('math_continuation_identity_changed');
  const singleSkill =
    skillWorkflow && !state.workers && !cooperation && !access.assignment
      ? prepareSkillResearchContext(task, state, { ...access, researchSkill: access.researchSkill! })
      : undefined;
  const soloWorkspace = Boolean(singleSkill && !nativeTeam);
  if (skillWorkflow && !singleSkill) assertMathAgentSkillsCurrent([access.researchSkill!]);
  const command = researchToolCommand(access.root, access.tools);
  const fixedReview = access.assignment?.kind === 'review';
  const planningLead = access.assignment?.kind === 'lead';
  const readOnlySources =
    fixedReview ||
    planningLead ||
    (access.assignment?.kind === 'task' &&
      (isFeasibilityReview(access.assignment.task) || isFinalCandidateReview(access.assignment.task)));
  const planDraft = planningLead ? '.scratch/plan.json' : undefined;
  const taskLogPath =
    access.assignment?.kind === 'task'
      ? 'the current worktree-root delivery log named in the assignment message'
      : undefined;
  const continuation =
    singleSkill?.continuation ??
    (access.continuation &&
      readContinuationSnapshot(access.continuation.file, access.continuation.digest, {
        taskDigest: state.taskDigest,
        problemReceiptDigest: task.receiptDigest,
      }));
  if (Boolean(access.knowledgeFile) !== Boolean(access.knowledgeDigest))
    throw new Error('math_knowledge_identity_missing');
  if (
    access.knowledgeSnapshot &&
    (!access.knowledgeFile ||
      access.knowledgeSnapshot.digest !== access.knowledgeDigest ||
      (state.knowledgeDigest && state.knowledgeDigest !== access.knowledgeSnapshot.digest))
  )
    throw new Error('math_knowledge_identity_changed');
  if (access.mathTools && access.environment[MATH_TOOLS_SHA256_ENV] !== access.mathTools.digest)
    throw new Error('math_tools_identity_changed');
  const toolHelp =
    access.assignment && ['lead', 'task'].includes(access.assignment.kind) && !skillWorkflow
      ? buildResearchToolGuide(task, access, state.environmentDigest).help.build()
      : undefined;
  const knowledgeRules = access.knowledgeFile
    ? `${planningLead ? 'Before planning or repeating a search' : 'Before developing a new proof or repeating a search'}, consult the saved theorem knowledge base: ${command} knowledge search --catalog ${shellArgument(access.knowledgeFile)} --sha256 ${shellArgument(access.knowledgeDigest!)} --environment ${shellArgument(state.environmentDigest)} --problem-receipt ${shellArgument(state.problem.receiptDigest)} --query 'MATHEMATICAL_KEYWORDS' --goal 'EXACT_LEAN_GOAL_AND_CONTEXT'. Batch up to eight --query arguments to share one search index. You may omit --query to search only the exact goal; goal shape and version compatibility labels are advisory. ` +
      `Inspect a hit with ${command} knowledge get --catalog ${shellArgument(access.knowledgeFile)} --sha256 ${shellArgument(access.knowledgeDigest!)} --id 'THEOREM_ID' --metadata --max-bytes 16000. Deferred fields have complete:false and a read handle; they are not empty or complete interfaces. Rerun the same metadata command with --field 'FIELD_NAME' --offset OFFSET, starting at read.startOffset and then following nextOffset until truncated:false. Concatenate text pages exactly; parse JSON fields only after all pages are joined. Read the complete type and premises before applying a candidate. ` +
      `Inspect recorded dependencies with ${command} knowledge dependencies --catalog ${shellArgument(access.knowledgeFile)} --sha256 ${shellArgument(access.knowledgeDigest!)} --id 'THEOREM_ID' --depth 2. Missing coverage is unknown. ` +
      `Inspect historical consumers with ${command} knowledge consumers --catalog ${shellArgument(access.knowledgeFile)} --sha256 ${shellArgument(access.knowledgeDigest!)} --id 'THEOREM_ID' --max-bytes 16000; follow nextOffset with --offset to continue. These are same-context local reference closures, not instantiated applications. Read each consumer's complete type, elaboration and source with its handles, then check the proposed application and remaining premises in the current problem. ` +
      `Read a dependency or definition in bounded excerpts with ${command} knowledge source --catalog ${shellArgument(access.knowledgeFile)} --sha256 ${shellArgument(access.knowledgeDigest!)} --id 'THEOREM_ID' --file 'ARCHIVED_FILE' --name 'QUALIFIED_DECLARATION' --max-bytes 16000; use --start-line 1 to inspect file context, or --offset NEXT_OFFSET to continue a truncated excerpt without repeating text. Excerpts do not establish complete context. ` +
      'Saved route findings are advisory research records with exact scopes, not accepted theorems. Search with --include-findings and inspect one with knowledge finding --catalog CATALOG --sha256 DIGEST --id FINDING_ID; follow its pagination to read the complete record. Recheck its assumptions, counterexample and reopening conditions against the current problem. ' +
      (fixedReview
        ? 'Inspect only knowledge records relevant to the fixed proof, with their full source, context and premises. Do not adapt, import or redeclare them during review. '
        : planningLead
          ? 'Inspect knowledge records relevant to the planned route, with their full source, context and premises. Record the intended application and remaining premises in RESEARCH.md or the task objective; assigned workers perform source adaptation and Lean application checks. Do not adapt, import or redeclare them during planning. '
          : 'A hit with installation.status:"installed-frozen" already exists in the current project with matching source bytes: use its provided import and qualified name, never copy or redeclare it. A hit with kind:"definition" is a def body, not a proposition to apply; use an installed definition by name, or read and adapt an archived definition and its dependencies into an owned file, then prove the needed properties. Its knowledge consumers list historical theorems stated about it. ' +
            'When you try a saved theorem, optionally add knowledgeUses:[{id:"THEOREM_ID",catalogDigest:"PINNED_DIGEST",declaration:{name:"Qualified.adaptedHelper",file:"Owned/File.lean"}}] to the same JSON research/proof response in RESEARCH.md. The host records this as a reported origin and separately checks actual Lean references; a citation alone is not proof acceptance. ' +
            'For a specific application, add application:{expression:"CLOSED_LEAN_TERM",expectedType:"CLOSED_EXPECTED_TYPE",context:{file:"Owned/File.lean",declaration:"ASSIGNED_THEOREM"},arguments:[{parameter:"PARAMETER",value:"ACTUAL_ARGUMENT"}],additionalPremises:[],typeclassIssues:[],adaptationSteps:[],remainingGoals:[],reconsiderWhen:[]} inside that knowledgeUses item. Close local variables with explicit binders and lambdas. The host checks up to four selected expressions in isolated proof-erased snapshots and retains scoped successes and failures. This checks the requested type only: it does not establish that the type closes the original consumer, or accept any erased helper proof. Changed inputs require a fresh check. ' +
            `You may inspect one expression beforehand with ${command} check-lean --workspace ${shellArgument(path.join(access.worktree, task.projectRelative))} --file 'Owned/File.lean' --context 'ASSIGNED_THEOREM' --type 'CLOSED_EXPECTED_TYPE' --expression 'CLOSED_LEAN_TERM'. Do not scan all catalog entries with application checks. `) +
      'The task context may include bounded saved-theorem candidates already searched by the host for this exact assignment or the original-goal frontier. Inspect these candidates before repeating the same search; the manifest records hints omitted for context budget. An input-not-searched status or zero lexical matches does not establish that no useful theorem exists. ' +
      (fixedReview
        ? 'Historical records and local diagnostics remain advisory; inspect actual fixed-candidate references and current host evidence before deciding.\n'
        : planningLead
          ? 'Historical receipts never accept a proof in the current problem. Inspect complete statement and proof dependencies, respect the frozen assumptions, and record the knowledge theorem id, intended consumer and exact remaining inference in RESEARCH.md.\n'
          : 'Inspect the complete type, all premises and statement/proof dependencies before reuse. source-header types require the complete source context and are not closed types. Search is lexical and a missing hit does not establish a missing theorem. For entries without an installed-frozen match, adapt only needed declarations from their historical sources into owned files. Respect the frozen problem and allowed imports, then check the actual application with Lean and return for independent host acceptance. Never copy an entire archived Submission over current goals or inherit historical receipts. Record the knowledge theorem id and the consumer in RESEARCH.md.\n')
    : '';
  const readOnlyLibraryRules =
    readOnlySources && access.libraryCatalog
      ? `For a library declaration used by the ${fixedReview ? 'fixed candidate' : 'planned route'}, inspect its full pinned interface and context with ${command} library search --worktree ${shellArgument(access.worktree)} --query 'QUALIFIED_NAME' --goal 'EXACT_LEAN_CONTEXT', then ${command} library get --worktree ${shellArgument(access.worktree)} --name 'QUALIFIED_NAME' --max-bytes 16000. Follow source.nextOffset with --offset until source.complete is true. These are read-only inspections; do not import, request or copy modules during ${fixedReview ? 'review' : 'planning'}.\n`
      : '';
  const taskRules =
    access.assignment?.kind === 'task' && access.assignment.task.kind === 'lemma'
      ? access.assignment.task.declaration === 'definition'
        ? "Define the declaration named in the current assignment: save one def of exactly the requested type with a complete body, matching the objective's intended meaning. Preserve other helper statements, definition bodies and original goal proofs.\n"
        : 'Prove the lemma named in the current assignment. You may repair solver-created lemma proofs and add newly named helpers in owned Lean files. Preserve existing helper statements, definition bodies and every original goal proof exactly as it appears in assignment.seedCommit, including existing sorry placeholders. A preserved placeholder in another declaration does not block delivery of your completed helper.\n'
      : access.assignment?.kind === 'task' && access.assignment.task.kind === 'goal'
        ? 'Prove only the original declaration named in the current assignment. Preserve every other original goal proof exactly as it appears in assignment.seedCommit, including existing sorry placeholders. Other workers and the host handle those goals.\n'
        : '';
  const cooperative = Boolean(cooperation);
  const proofFiles = [...new Set(task.targets.map(target => target.proofPath))];
  const proofFileArguments = proofFiles.length
    ? proofFiles.map(file => `--file ${shellArgument(file)}`).join(' ')
    : "--file 'OWNED_FILE.lean'";
  const singleSolverDelivery =
    (state.workerCount ?? 1) === 1 && !cooperative && !access.assignment
      ? `When every original target has a complete proof, remove probes and save all proof files and a concise worktree-root RESEARCH.md before the final diagnostic. Run ${command} check-lean --worktree ${shellArgument(access.worktree)} ${proofFileArguments} --timeout-seconds 0. A successful diagnostic covering all current original proof files automatically hands writing back to the host. Reuse a successful diagnostic when its sources and environment are unchanged; do not rebuild or repeat it. Return briefly if the turn is still open. Do not search for delivery protocols or create result JSON or receipts. The host freezes the sources and performs independent Lean acceptance; a local diagnostic is not acceptance. If the host reports a failed check, repair the reported error and submit the corrected files through the same diagnostic. Then return for independent host checking.\n`
      : '';
  const responsibility = access.assignment
    ? 'Carry out only your current cooperative assignment. The original problem and task text describe the overall research objective, not permission to prove or edit other assignments. The host integrates checked work and verifies every original target.'
    : 'You prove the original mathematical problem in Lean.';
  const diagnosticExecutionRules = planningLead
    ? ''
    : `Use this entry point for saved-file checks and temporary #check/#synth probes: ${command} check-lean --worktree ${shellArgument(access.worktree)} --file 'OWNED_FILE.lean' --timeout-seconds 0. ` +
      'It prepares local dependency artifacts without writing shared package caches. Direct lake build or lake env lean can attempt writes to read-only packages or miss local module artifacts. Remove temporary probe commands before proof delivery. ';
  const instructions = skillWorkflow
    ? (singleSkill?.instructions ??
        buildWorkflowResearchGuide(task, access, state.environmentDigest).instructions +
          '\n' +
          responsibility +
          '\n' +
          `Editable paths: ${JSON.stringify([...(readOnlySources ? [] : task.ownedFiles.filter(file => !Object.hasOwn(task.frozenFiles ?? {}, file))), 'RESEARCH.md', ...(planDraft ? [planDraft] : [])])}. ` +
          (taskLogPath ? 'You may append to ' + taskLogPath + '. ' : '') +
          (readOnlySources ? 'Leave every Lean source unchanged. ' : '') +
          taskRules) +
      '\n' +
      (['M1', 'M3', 'M4', 'M5'] as const)
        .map(slot => strategyAdvice(access, slot, '', slot !== 'M5' || cooperative))
        .join('\n')
    : `${responsibility} Work only in this isolated worktree.
Edit only ${[...(readOnlySources ? [] : editableOwnedFiles(task.ownedFiles, file => path.join(access.worktree, task.projectRelative, file), task.frozenFiles)), path.join(access.worktree, 'RESEARCH.md'), ...(planDraft ? [path.join(access.worktree, planDraft)] : []), ...(taskLogPath ? [taskLogPath] : [])].join(', ')}.
${access.assignment ? 'Save RESEARCH.md and delivery logs at these exact worktree-root paths' : 'Save RESEARCH.md at its exact worktree-root path'}, including when a diagnostic command runs inside the Lean project subdirectory.
Temporary ${planningLead ? 'mathematical notes and tool output' : 'probes, backups and diagnostic output'} may be written under ${path.join(access.worktree, '.scratch', 'tmp')} or the Lean project's .scratch/tmp directory. The shell's TMPDIR points to the worktree-local directory; run mkdir -p "$TMPDIR" before creating temporary files. /tmp is read-only. Untracked regular scratch files stay advisory and remain outside formal proof checkpoints. Do not git add scratch files or use symlinks there. ${planningLead ? 'Retain useful mathematical findings in RESEARCH.md before returning.' : 'Retain reusable proof code and findings in RESEARCH.md or owned Lean files before returning.'}
Preserve original declaration kinds, names, parameters, types, assumptions, options and namespace/section context. Keep all existing imports. ${fixedReview ? 'Review original definition bodies and statement types without changing them.' : planningLead ? 'Inspect original definition bodies and statement types without changing them.' : 'Original goals may include def declarations whose bodies must be filled; retain all other original definition bodies.'} ${readOnlySources ? 'Leave all Lean source files, imports and environment configuration unchanged.' : 'In a Mathlib project, you may add import Mathlib or any pinned Mathlib.* import in owned files. You may also import installed frozen Submission.Library.* modules, frozen local modules already imported by the original owned files, or other owned modules. Avoid import cycles and do not edit trusted problem or package files.'} Proofs you submit for acceptance must not use sorry, admit, native_decide, unsafe or new axioms. Do not read external candidate solutions.
${longCommandGuidance}
${taskRules}${knowledgeRules}${readOnlyLibraryRules}${
        access.libraryCatalog &&
        !readOnlySources &&
        !(
          access.assignment?.kind === 'task' &&
          (isFeasibilityReview(access.assignment.task) || isFinalCandidateReview(access.assignment.task))
        )
          ? `Search the complete pinned TheoremOS release before reproving a fact or reporting a library gap: ${command} library search --worktree ${shellArgument(access.worktree)} --query 'MATHEMATICAL_KEYWORDS' --goal 'EXACT_LEAN_GOAL_AND_CONTEXT'. This also finds modules not installed in this problem. Inspect the full interface and module context with ${command} library get --worktree ${shellArgument(access.worktree)} --name 'QUALIFIED_NAME' --max-bytes 16000; follow source.nextOffset with --offset until source.complete is true. A source-header type may depend on section assumptions. For installed-frozen hits, import the given module and test the actual application in Lean. For a needed not-installed hit, submit ${command} library request --worktree ${shellArgument(access.worktree)} --name 'QUALIFIED_NAME' --reason 'EXACT_USE_AND_PREMISES', save your current proof work and RESEARCH.md, and return. You may request up to eight names. The host validates a pinned dependency closure and starts a new frozen continuation of the same original problem; requests neither mutate this run's library nor grant proof acceptance. Do not copy or redeclare library sources.\n`
          : ''
      }${strategyAdvice(access, 'M1', fixedReview ? 'Inspect the fixed proof and its exact source-bound evidence. Batch independent reads and bound output in bytes.' : planningLead ? 'Inspect the frozen problem, relevant library interfaces and saved findings to develop the mathematical route. Batch independent read-only searches and bound output in bytes.' : 'Use installed library lemmas and test uncertain bridges early. Batch independent searches and reads, reuse results, bound output in bytes and show the earliest Lean error and goal.')} ${cooperative ? 'The host launches the cooperative agents; do not spawn agents inside this session.' : 'Do not spawn agents inside this session.'}${cooperative ? ` ${strategyAdvice(access, 'M5', 'Lead planning saves a task graph and returns promptly; assigned workers investigate and prove it.')}` : ''}
${planningLead ? strategyAdvice(access, 'M3', 'Use the current mathematical route and saved peer evidence to choose the next planning decision.') : `For diagnostics, run ${command} check-lean --workspace ${shellArgument(path.join(access.worktree, task.projectRelative))} --file 'OWNED_FILE.lean' --timeout-seconds 0. Its --file path is relative to --workspace: use Submission.lean or Submission/Theory/Topic.lean without repeating the Lean project prefix. It writes JSON to stdout and progress to stderr; capture them separately (for example, > "$TMPDIR/check.json" 2> "$TMPDIR/check.log") and parse only stdout. It compiles saved sources with pinned imports and bounded output. ${diagnosticExecutionRules}Read firstBlocking and its exact position; follow diagnosticArtifacts for captured messages, local hypotheses and goals when previews are incomplete. Source/environment digests identify the checked inputs; inspect captureComplete before treating captured output as complete. The diagnostic sourceDigest hashes project configuration and transitive source files; it is not the file SHA256 or the host owned-source digest. Its environmentDigest also uses the diagnostic tool's identity scheme; different digest schemes need not match. Compare file bytes with the sourceFiles entries in .lake/lean-diagnostics-latest.json or diagnosticArtifacts, and compare digests only within the same scheme. phases[].cached:true means the tool matched source, configuration, environment and compiled artifact digests; it reuses a saved diagnostic, not a new compilation or proof acceptance. A new source change or a concrete failure needs a new check; an unchanged successful check does not need a copy or rebuild just to clear cached:true. To preflight an uncertain closed task type, add --type 'CLOSED_LEAN_TYPE' --context 'EXISTING_QUALIFIED_DECLARATION' with exactly one --file. This elaborates a type in a disposable proof-erased snapshot using that declaration's scopes; it does not check a proof or make future helper names available. Keep unavailable future dependencies explicit and revise an invalid interface before sending workers to prove it. Poll a returned process ID. A timeout is inconclusive. ${strategyAdvice(access, 'M3', fixedReview ? 'Report a failed check against the fixed candidate without changing its sources; resolve the discrepancy or request changes.' : 'Repair the earliest error; avoid rebuilding dependencies or repeating unchanged checks.')} ${fixedReview ? 'If the environment is unavailable, report the exact limitation in your verdict and return.' : 'For math_original_context_changed or math_original_declaration_changed, use the reported file and recovery instructions to restore the offending context or declaration from the seed commit while preserving new proof work, then retry the saved-file check. Keep helper-specific scopes and instances inside their proofs. If the environment is unavailable or the same startup error remains after a repair, report it and return.'}`}
${planningLead ? '' : `For a finite Boolean inference, use ${command} check-finite --json 'JSON' --witnesses 16. Supply {"schema":"theorem-os.finite-boolean-cnf.v1","variables":["A"],"fixed":[],"clauses":[[{"variable":"A","value":true}]]}. Each clause is a disjunction of matching literals and all clauses must hold. Preserve the exact input data and returned digests, satisfyingCount and complete witnesses in your research evidence. A satisfying assignment can refute only a claimed contradiction of those constraints; it does not refute their geometric construction or the original theorem. Size-unsupported results are inconclusive. Enumeration and its translation remain advisory and must be formalized for proof acceptance.\n`}
${declarationIndexRules(access.worktree, command)}${readOnlySources && !planningLead ? 'Inspect relevant declarations and their original assumptions without editing them.' : planningLead ? `Inspect relevant declarations and their original assumptions without editing them. ${strategyAdvice(access, 'M4', 'Keep RESEARCH.md as a concise mathematical route checkpoint with exact open questions and intended consumers.')}` : `${kernelCertificateRules(task, command, path.join(access.worktree, task.projectRelative))}${theoryModuleRules(task)}${libraryModuleRules(task)}Add helpers in owned modules; definitions may be noncomputable. For type lookup, add single-name #check commands such as #check Finset.sum_eq_single in the existing namespace. For instance lookup, use #synth MeasureSpace ℝ or parenthesize complex types, such as #synth Fintype (Fin 2). If a known library declaration is unavailable, find its module in the installed corpus and import that explicit Mathlib.* module in the owned file; an unknown name alone does not establish a missing library theorem. Check the actual saved file, remove probes before delivery, and save checked helpers, gaps and next steps in RESEARCH.md. ${strategyAdvice(access, 'M4', 'Keep this file as a concise current checkpoint; replace obsolete status instead of appending transcripts. Earlier committed notes remain in git history.')} ${singleSolverDelivery || 'Then return for independent host checking. '}Turns may be checkpointed and resumed. Verify computational results in Lean.`}
${access.corpusFile ? `For library lookup, run ${command} search-lean --workspace ${shellArgument(access.retrievalRoot)} --corpus ${shellArgument(access.corpusFile)} --sha256 ${shellArgument(access.environment.DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256!)} --query 'THEOREM_NAME_OR_DESCRIPTION'. Batch up to 8 queries. Pass --goal 'LEAN_GOAL_AND_CONTEXT' when you know the exact Lean target. Try a Lean name, a common theorem name, or words from its statement. Ranking is advisory. ${planningLead ? 'Read complete source context and saved elaboration evidence before expanding a search; delegate an uncertain Lean application check to an assigned worker.' : 'Confirm types and known names with Lean #check before expanding a search: generated and core declarations may have no Mathlib source header.'}\n` : ''}${access.mathTools ? mathToolsInstruction(access.mathTools, access.worktree) : ''}${mathematicsRuntimeInstruction(access.environment.DEEPSCIENTIST_MATH_ENV_FILE)}`;
  const originalProblem = `${access.taskText}\n\nOriginal problem:\n${task.contract.formalStatement}`;
  let message =
    access.sourceFeedback ||
    (state.check && !state.check.passed
      ? solverProofFeedback(state.check, access.previousCheck, access.previousFailures ?? state.failures)
      : originalProblem);
  let checkpoint: string | undefined;
  if (!state.threadId && state.previousThreadIds?.length) {
    const notes = path.join(access.worktree, 'RESEARCH.md');
    if (fs.existsSync(notes)) {
      assertMathCanonicalPath(notes);
      // A checkpoint is optional. Its full text is either selected or explicitly omitted by the compiler.
      checkpoint = readMathText(notes, 1_000_000);
    }
  }
  const bundle: ContextBundle = {
    instructions,
    ...(toolHelp ? { toolHelp } : {}),
    message,
    scope: 'original-problem-and-allowed-library',
    sources: { problemReceiptDigest: task.receiptDigest },
  };
  const residualSnapshot = readLeanResidualGoalSnapshot({
    projectRoot: path.join(access.worktree, task.projectRelative),
    env: access.environment,
    consumers: knowledgeContextConsumers(task, cooperation, access.assignment, state.environmentDigest),
  });
  const residualGoals = residualSnapshot.goals;
  const residualSections: ContextSection[] = residualGoals.map(goal => ({
    id: `residual-goal:${mathDigest(canonicalMathJson(goal))}`,
    kind: 'feedback',
    priority: 6,
    text:
      'Current residual goal from complete, source-matched Lean diagnostics (advisory; not proof acceptance):\n' +
      JSON.stringify({ ...goal, goalText: undefined }) +
      '\n' +
      goal.goalText,
  }));
  for (const record of Object.values(cooperation?.proofSearchRecords ?? {}))
    residualSections.push({
      id: `proof-search:${record.taskId}:${record.checkpoint.digest}`,
      kind: 'feedback',
      priority: 6,
      text:
        'Host-retained advisory proof-search checkpoint for this scope. Read the worker-local copy in COOPERATION.json.proofSearchRecords before continuing:\n' +
        JSON.stringify({
          taskId: record.taskId,
          taskDigest: record.taskDigest,
          basis: record.basisDigest,
          generation: record.generation,
          checkpointDigest: record.checkpoint.digest,
          workerReportedToolUsage: record.toolUsage,
          proofAcceptance: record.proofAcceptance,
        }),
    });
  if (residualSnapshot.omissions.length)
    residualSections.push({
      id: 'residual-goals:reader-omissions',
      kind: 'feedback',
      priority: 6,
      text:
        'Additional source-matched residual diagnostics were omitted by the bounded reader. Inspect the current diagnostic artifacts before treating these goals as fully covered:\n' +
        JSON.stringify(residualSnapshot.omissions),
    });
  const knowledgeSections = access.knowledgeSnapshot
    ? knowledgeContextSections({
        problem: task,
        cooperation,
        action: access.assignment,
        knowledge: access.knowledgeSnapshot,
        environmentDigest: state.environmentDigest,
        residualGoals,
        installedLibrary: access.installedLibrary,
        residualOmissions: residualSnapshot.omissions,
      })
    : [];
  const librarySections = access.installedLibrary
    ? installedLibraryContextSections({
        problem: task,
        cooperation,
        action: access.assignment,
        library: access.installedLibrary,
        taskText: access.taskText,
        environmentDigest: state.environmentDigest,
        residualGoals,
        residualOmissions: residualSnapshot.omissions,
      })
    : [];
  const allowKnowledgeApplications =
    !access.assignment ||
    access.assignment.kind === 'lead' ||
    (access.assignment.kind === 'task' && !isFinalCandidateReview(access.assignment.task));
  const applicationSections =
    access.knowledgeSnapshot && allowKnowledgeApplications
      ? knowledgeApplicationContextSections({
          uses: cooperation
            ? (cooperation.deliveries?.flatMap(delivery => delivery.knowledgeUses ?? []) ?? [])
            : (state.knowledgeUses ?? []),
          projectRoot: path.join(access.worktree, task.projectRelative),
          env: access.environment,
          environmentDigest: state.environmentDigest,
          catalogDigest: access.knowledgeSnapshot.digest,
          tasks:
            cooperation?.tasks.map(node => node.task) ??
            task.targets.map((target, index) => ({
              id: `original_goal_${index + 1}`,
              kind: 'goal' as const,
              revision: 0,
              objective: `Prove ${target.theoremName}`,
              dependsOn: [],
              ...target,
            })),
        })
      : [];
  const query = continuation && referenceQuery(task, access.taskText, access.assignment);
  const reference = continuation && query ? continuationReferenceSection(continuation, command, query) : undefined;
  const attachments = continuation && continuationContextSection(continuation, command, task.projectRelative);
  const currentHints = [...residualSections, ...librarySections, ...knowledgeSections, ...applicationSections];
  const compilation = {
    problem: task,
    cooperation,
    action: access.assignment,
    taskText: access.taskText,
    feedback: message.startsWith(originalProblem) ? message.slice(originalProblem.length).trim() || undefined : message,
    checkpoint,
    ...(soloWorkspace ? {} : readFrozenContexts(task, access)),
    maxContextBytes: access.maxContextBytes,
    maxOptionalContextBytes: access.maxOptionalContextBytes,
    environmentDigest: state.environmentDigest,
    mandatory: [
      ...(attachments ? [attachments] : []),
      ...(singleSkill?.teamObservation ? [singleSkill.teamObservation] : []),
      ...(skillWorkflow && !state.compactSoloResearch
        ? [
            {
              id: 'research-skill-identity',
              kind: 'assignment' as const,
              text: 'Frozen research skill:\n' + canonicalMathJson(state.researchSkill),
            },
          ]
        : []),
      ...(singleSkill?.hasDeclarationFeedback
        ? [
            {
              id: 'declaration-feedback',
              kind: 'feedback' as const,
              text:
                'Read current host declaration feedback at ' +
                path.join(access.worktree, '.scratch/declaration-feedback.json') +
                ' before resubmitting.',
            },
          ]
        : []),
    ],
    optional: reference ? [...currentHints, reference] : currentHints,
  };
  const compileFull = (checkpointInstruction?: string) =>
    compileTaskContext({
      ...compilation,
      soloWorkspace,
      instructions,
      mandatory: [
        ...dispatchPrefix(checkpointInstruction),
        ...executionLimitsSections(access.executionLimits),
        ...(compilation.mandatory ?? []),
      ],
    });
  const compileSingleContinuation = (mandatory: readonly ContextSection[], checkpointInstruction?: string) =>
    compileContextSections({
      instructions,
      mandatory: [
        ...dispatchPrefix(checkpointInstruction),
        ...executionLimitsSections(access.executionLimits),
        skillResearchContinuationSection(task, state),
        ...mandatory,
        ...(!soloWorkspace && attachments ? [attachments] : []),
      ],
      optional: soloWorkspace ? currentHints : compilation.optional,
      maxContextBytes: access.maxContextBytes,
      maxOptionalContextBytes: access.maxOptionalContextBytes,
      inlineManifest: false,
    });
  const continued = singleSkill ? compileSingleContinuation(singleSkill.mandatory) : undefined;
  const initial = compileFull();
  const compiled = {
    ...bundle,
    ...initial,
    ...(continued ? { continuationMessage: continued.message, continuationManifest: continued.manifest } : {}),
    compileDispatch: (options: ResearchDispatchOptions) =>
      options.checkpointInstruction || access.executionLimits
        ? options.continuation && singleSkill
          ? compileSingleContinuation(singleSkill.mandatory, options.checkpointInstruction)
          : compileFull(options.checkpointInstruction)
        : options.continuation && continued
          ? continued
          : initial,
  };
  const result: ContextBundle = {
    ...compiled,
    ...(access.knowledgeSnapshot
      ? {
          knowledgeRetrievals: knowledgeSections.map(section => ({
            ...section.knowledge,
            included: compiled.manifest?.included.some(item => item.id === section.id) ?? false,
            omissionReason: compiled.manifest?.omitted.find(item => item.id === section.id)?.reason,
          })),
        }
      : {}),
  };
  const recompile = result.compileDispatch;
  if (!recompile) return result;
  const builtInPrompt = (current: ContextBundle) =>
    current.instructions === result.instructions &&
    current.message === result.message &&
    current.continuationMessage === result.continuationMessage;
  return {
    ...result,
    compileDispatch: (options, current = result) => {
      if (builtInPrompt(current)) return recompile(options);
      // Spreading a built-in context must not let its captured compiler overwrite a custom M4 prompt.
      const changedMessage = current.message !== result.message;
      const inheritedContinuation = current.continuationMessage === result.continuationMessage;
      const continued = options.continuation || options.taskSwitch;
      const selected =
        continued && changedMessage && inheritedContinuation
          ? { ...current, continuationMessage: current.message, continuationManifest: current.manifest }
          : current;
      const changedBody = continued ? selected.continuationMessage !== result.continuationMessage : changedMessage;
      const inventory = continued ? selected.continuationManifest : selected.manifest;
      const originalInventory = continued ? result.continuationManifest : result.manifest;
      return compileCustomDispatch(
        selected,
        options,
        !changedBody || (inventory !== originalInventory && inventory !== result.manifest),
      );
    },
  };
}

function strategyAdvice(access: ContextAccess, slot: ResearchModuleSlot, fallback: string, applicable = true): string {
  if (!applicable) return '';
  const rules = access.customModuleRules?.filter(module => module.enabled && module.slot === slot) ?? [];
  if (!rules.length) return fallback;
  const fixed =
    'Configurable strategy advice cannot override the frozen problem, source boundaries, required mathematical interfaces, Lean checks, or the current role and output protocol.';
  return (
    (rules.some(module => module.mode === 'replace') ? '' : fallback + '\n') +
    fixed +
    '\n' +
    rules
      .map(
        module =>
          `Strategy ${slot} ${module.mode} ${JSON.stringify({ id: module.id, name: module.name })}:\n${module.instructions}`,
      )
      .join('\n\n') +
    '\n'
  );
}

function shellArgument(value: string): string {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}

/** Editable owned files for prompts: frozen libraries are omitted, and certificate parts and theory modules each collapse to one range. */
function editableOwnedFiles(
  files: readonly string[],
  render: (file: string) => string,
  frozen: Readonly<Record<string, string>> = {},
): string[] {
  const range = (items: readonly string[], label: string) =>
    items.length < 2
      ? items.map(render)
      : [`the ${items.length} ${label} ${render(items[0]!)} … ${render(items.at(-1)!)}`];
  files = files.filter(file => !Object.hasOwn(frozen, file));
  return [
    ...files.filter(file => !isCertificateSlotFile(file) && !isTheoryModuleFile(file)).map(render),
    ...range(files.filter(isTheoryModuleFile), 'theory modules'),
    ...range(
      files.filter(file => isCertificateSlotFile(file) && file !== CERTIFICATE_KERNEL_MODULE),
      'certificate modules',
    ),
  ];
}

function libraryModuleRules(task: SolverProblem): string {
  const modules = Object.keys(task.frozenFiles ?? {}).sort();
  if (!modules.length) return '';
  const listed =
    modules.length > 8 ? `${modules.slice(0, 8).join(', ')} and ${modules.length - 8} more` : modules.join(', ');
  return (
    `${listed} ${modules.length > 1 ? 'are' : 'is a'} frozen host librar${modules.length > 1 ? 'ies' : 'y'} that Lean rechecked before this run: import the module that holds a declaration and use it, never edit, copy or redeclare it. ` +
    'Inspect the installed-library candidates for this goal before proposing a new helper or declaring a library gap. Proof workers should test the strongest relevant candidate with its current arguments and premises; if it fails to fit, record the exact mismatch in RESEARCH.md and continue. ' +
    'Find additional names and types in the declaration index; lines whose file starts with Submission/Library/ are library declarations.\n'
  );
}

function theoryModuleRules(task: SolverProblem): string {
  const modules = task.ownedFiles.filter(isTheoryModuleFile);
  if (!modules.length) return '';
  return (
    `${modules[0]}${modules.length > 1 ? ` … ${modules.at(-1)}` : ''} are owned theory-library modules; each starts as an empty namespace ${THEORY_MODULE_NAMESPACE} block. ` +
    'Give each mathematical topic its own module: its definitions, their basic API and sanity lemmas, then the theorems built on them. Small modules compile and are cached separately, and later runs reuse them. ' +
    `Write declarations between the existing namespace and end lines, so a theorem named Foo.bar there is ${THEORY_MODULE_NAMESPACE}.Foo.bar; never add top-level open, variable, section or nested namespace lines, and keep open … in or set_option … in inside proofs. ` +
    'Keep existing imports. In a Mathlib project, add import Mathlib or any pinned Mathlib.* import as needed. Import earlier theory modules or the frozen modules already imported by original files. Import a theory module from a consumer without creating a cycle. Record which module holds which topic in RESEARCH.md.\n'
  );
}

function kernelCertificateRules(task: SolverProblem, command: string, project: string): string {
  if (!task.ownedFiles.includes(CERTIFICATE_KERNEL_MODULE)) return '';
  return (
    `For a finite integer computation, generate a kernel-checked certificate with ${command} kernel-certificate --json 'SPEC' --workspace ${shellArgument(project)}; run it with --help first for the box and witness spec formats and limits, and omit --workspace for a dry-run plan. ` +
    `Set "kernelModule":${JSON.stringify(CERTIFICATE_KERNEL_MODULE)} and list unused Submission/Certificates/PartNN.lean files in "modules"; one certificate occupies one or more parts and each part holds at most one certificate. ` +
    `${CERTIFICATE_KERNEL_MODULE} is a frozen host library: import it, never edit it. The first part holds shared definitions, middle parts hold chunk theorems and the last proves NAME.holds by decide +kernel without native_decide. ` +
    'Each local module is compiled in isolation and unchanged modules are reused from a cache, so split large computations over more parts instead of enlarging one. Check the first chunk module with check-lean before generating the full range. ' +
    'Import the last part from a non-certificate owned file and bridge NAME.check to the needed proposition with KernelCompute.intLe_eq_true, intLt_eq_true, intEq_eq_true and Bool.and_eq_true. ' +
    'Record the spec, returned inputDigest and covered ranges in RESEARCH.md. Generated text is unchecked until Lean accepts every module.\n'
  );
}

function declarationIndexRules(worktree: string, command: string): string {
  const index = shellArgument(path.join(worktree, DECLARATION_INDEX_FILE));
  return (
    `To find an owned helper, run ${command} declarations search --index ${index} --query 'KEYWORDS' --limit 12 --max-bytes 4096 before scanning Lean files. ` +
    `Use --file 'Submission.lean' to restrict the exact project-relative file, and ${command} declarations get --index ${index} --name 'QUALIFIED_NAME' --max-bytes 8192 for its indexed type; then read source at the returned file:line if truncated. ` +
    'Search returns short type previews and omittedMatches, so refine keywords or file instead of dumping the raw index. The host rebuilds it from saved owned sources each turn. ' +
    "It is lexical, not Lean-checked, omits structures, inductives and this turn's edits, and reports indexOmissions for skipped declarations or unreadable files. Leave it unchanged.\n"
  );
}

const frozenContextCache = new Map<string, Readonly<Record<string, string>>>();
function readFrozenContexts(problem: SolverProblem, access: ContextAccess) {
  if (!problem.workspace && access.frozenContexts) return { frozenContexts: access.frozenContexts };
  const key = JSON.stringify([problem.receiptDigest, problem.baseCommit, access.worktree, problem.workspace]);
  const cached = frozenContextCache.get(key);
  if (cached) return { frozenContexts: cached };
  const contexts = Object.fromEntries(
    problem.ownedFiles
      .filter(file => file.endsWith('.lean') && !Object.hasOwn(problem.frozenFiles ?? {}, file))
      .map(file => {
        if (path.posix.basename(file) === 'Solution.lean')
          throw new TaskContextError('math_context_missing_required', `forbidden-source:${file}`);
        let source: string | undefined;
        for (const repository of [...new Set([access.worktree, problem.workspace].filter(Boolean))]) {
          try {
            source = committedSource(repository, problem.baseCommit, path.posix.join(problem.projectRelative, file));
            break;
          } catch {
            /* A newly prepared fixture may expose the frozen object only in its source repository. */
          }
        }
        if (source === undefined) throw new TaskContextError('math_context_missing_required', `frozen-source:${file}`);
        return [file, frozenSourceContext(problem, file, source)];
      }),
  );
  frozenContextCache.set(key, contexts);
  if (frozenContextCache.size > 16) frozenContextCache.delete(frozenContextCache.keys().next().value!);
  return { frozenContexts: contexts };
}
