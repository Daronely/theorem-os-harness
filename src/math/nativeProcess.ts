import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import type { LibrarySelection } from '../solver/libraryCatalog';
import type { LibraryReleaseArtifacts, ValidatedLibraryRelease } from './libraryRelease';
import type { EffectiveLibraryPack } from './libraryEffectivePack';
import type { LibraryPack } from './libraryPacks';
import type { MathProcessStopReceipt } from './mathProcess';
import type { HarnessProcessIdentity } from './mathProcessIdentity';
import type { NativeBudgetObservation, TokenBudget } from '../solver/usageBudget';
import type { NativeTeamBudgetInput, AgentTeamBudgetProjection } from '../solver/agentTeamBudget';

import type { RunValues, Strategy } from '../solver/runOptions';
import type { TeamMemberInputs, TeamMemberStep } from '../solver/teamMemberSchedule';
import type { ResearchObservation, ResearchStep } from '../solver/researchLoop';
import type { FinalEvaluationPolicy } from '../solver/evaluation';

declare const __THEOREMOS_NATIVE_PROCESS_SHA256__: string;
declare const __THEOREMOS_WORKER_PROCESS_SHA256__: string;

import type { MathRetrievalCorpus, MathRetrievalCache } from './mathRetrievalCorpus';
import type { MathLocalModule, mathConstructionHeader } from './mathConstructionSources';
import type { SolverProblem, SolverSourceConstraints, SolverSourceError } from '../solver/problem';
import type { DiagnosticStep } from './leanDiagnostics';
import type { LeanSourceDeclaration } from './leanSource';
import type { LeanModuleArtifact } from './leanModuleBuild';
import type { LeanToolchainReadiness } from './leanToolchainReadiness';
import type { LeanDiagnosticArtifactReference, LeanDiagnosticMessage } from './leanTypes';
import type { MathematicsVerifierBatchItem, MathematicsVerifierBatchResult } from './verifier';

export type SourceReadError = { message: string; errno?: number | null; path?: string; syscall?: string };
type ReceiptHeader = Pick<MathematicsVerifierBatchResult, 'schema' | 'status' | 'sessionId' | 'targetCommit'>;
export type ReceiptBinding = Pick<
  MathematicsVerifierBatchResult['results'][number],
  | 'proofPath'
  | 'theoremName'
  | 'statementHash'
  | 'leanStatementHash'
  | 'sourceDeclarationHash'
  | 'targetCommit'
  | 'claim'
  | 'status'
  | 'sessionId'
  | 'checkId'
  | 'receiptId'
  | 'error'
> & { cleanupFailed: boolean };
type EvidenceArguments = [ReceiptHeader, string, readonly MathematicsVerifierBatchItem[], ReceiptBinding[]];
type VerificationFailureInput = ReturnType<typeof import('../solver/proofReuse').verificationFailureInput>;
type NativeProcess = Readonly<{
  prepareFormalEvaluation(
    options: unknown,
    root: string,
  ): ReturnType<typeof import('./formalizationEvaluation').prepareEvaluationLegacy>;
  readFormalEvaluation(
    directory: string,
    root: string,
  ): Omit<ReturnType<typeof import('./formalizationEvaluation').readEvaluationLegacy>, 'inputs'> & {
    inputs: Record<string, import('./formalizationEvaluation').FormalizationEvaluationReviewerInput>;
  };
  scoreFormalEvaluation(
    directory: string,
    root: string,
    decisions: string,
  ): ReturnType<typeof import('./formalizationEvaluation').scoreEvaluationLegacy>;
  evaluationRoleWorkspace(
    workspace: string,
    input: string,
    instructions: string,
    schema: string,
    write: boolean,
    limit: number,
  ): void;
  evaluationRoleFeedback(directory: string, attempt: unknown, turn: unknown): { file: string; sha256: string };
  evaluationLegacyOutput(input: unknown, output: unknown): import('./formalizationReview').FormalizationSemanticReview;
  evaluationStructuredOutput(
    input: unknown,
    output: unknown,
  ): import('./formalizationSemanticReview').StructuredSemanticReview;
  evaluationTranslation(observation: unknown, output: unknown): import('./formalization').FormalizationTranslation;
  evaluationObservation(input: unknown, environment: unknown, observation: unknown, protocol?: string): void;
  evaluationRecheckReasons(input: unknown, review: unknown): string[];
  evaluationReviewAgreement(reviews: readonly unknown[]): {
    verdict: 'approved' | 'changes_requested' | 'unknown';
    resolution: 'review-disagreement' | 'shared-mismatch-aspect' | 'independent-agreement';
    aspectDisagreements: (typeof import('./formalizationSemanticReview').structuredReviewAspects)[number][];
    sharedMismatches: (typeof import('./formalizationSemanticReview').structuredReviewAspects)[number][];
  };
  evaluationReviewUsage(attempt: unknown, currentMessage?: string, usage?: unknown): unknown;
  evaluationReviewThread(attempts: unknown, attemptId: string, thread: string): void;
  recoverEvaluationRole(
    directory: string,
    binding: unknown,
    payload: unknown,
    instructions: string,
    outputSchema: unknown,
  ): { attempt: unknown; output: unknown; outputDigest: string };
  recoverEvaluationReview(version: number, state: unknown, digest: string, cases: string[]): unknown;
  checkEvaluationTurns(directory: string, attempt: unknown): void;
  formalizationReferenceFiles(input: unknown, version: number, environmentDigest: string): [string, string][];
  validateFormalizationReference(input: unknown, receipt: unknown, environmentDigest?: string): void;
  checkFormalizationCompilation(evidence: unknown): void;
  parseLeanStatementContexts(raw: string, ids: readonly string[], boundedLibrary: boolean): string;
  readFormalizationState(directory: string): unknown;
  summarizeFormalizationRun(directory: string, request: unknown, state: unknown): unknown;
  readFormalizationArtifact(directory: string): string;
  writeFormalizationArtifact(directory: string, evidence: string): string;
  publishFormalizationRound(
    directory: string,
    staging: string,
    requestDigest: string,
    round: number,
    evidenceDigest: string,
  ): void;
  bootstrapFormalizedProblem(
    directory: string,
    libraryPack: unknown,
    env: NodeJS.ProcessEnv,
  ): { artifact: string; workspaceRoot: string; receiptFile: string; taskFile: string; runArguments: string[] };
  FormalizationRoleWorkspace: new (
    input: string,
    instructions: string,
    schema: string,
  ) => import('./formalizationRoleWorkspace').FormalizationRoleWorkspace;
  FormalizationCompiler: new () => {
    run(
      project: string,
      environment: NodeJS.ProcessEnv,
      timeoutMs?: number,
    ): Promise<import('./leanDiagnostics').DiagnosticResult>;
    cancel(): void;
  };
  formalizationContextQuery(options: unknown, targets: unknown): string;
  finishFormalizationElaboration(
    directory: string,
    source: string,
    environment: string,
    libraryFiles: Record<string, string>,
    options: unknown,
    diagnostics: unknown,
    libraryPack?: unknown,
  ): string;
  validateFormalizationEvidence(evidence: unknown): boolean;
  informalizationDocument(
    evidence: unknown,
    proof: string,
    formalization?: unknown,
  ): import('../../apps/web/shared').WebExplanationDocument;
  verifyInformalizationEvidence(
    value: unknown,
  ): ReturnType<typeof import('./informalization').assertInformalizationEvidence>;
  renderInformalization(input: unknown): string;
  prepareInformalization(directory: string, input: unknown): import('./informalization').InformalizationRequest;
  readInformalization(directory: string): ReturnType<typeof import('./informalization').readInformalizationRequest>;
  informalizationBatches(
    units: { name: string; bytes: number }[],
    maxUnits: number,
    maxBytes: number,
  ): import('./informalization').InformalizationBatch[];
  informalizationAuditRejections(input: unknown, output: unknown): string[];
  informalizationAuditApproved(audit: unknown): boolean;
  formalizationTargets(source: string): { name: string; declarationHash: string }[];
  eraseFormalizationProofs(source: string): string;
  hasErasedFormalizationProofs(source: string): boolean;
  formalizationReviewIsolation(
    role: {
      toolchain: string;
      dependencyDigest: string;
      mathlib: boolean;
      allowSourcePackages: boolean;
      input: string;
      instructions: string;
      schema: string;
      libraryDigest?: string;
    },
    receipt?: Record<string, unknown>,
  ): void;
  FormalizationAudit: new (
    original: string,
    source: string,
    types: string[],
    authors: string[],
  ) => {
    freeze(workspace: string, input: string, instructions: string, schema: string): void;
    bindThread(id: string): void;
    review(value: unknown): import('./formalizationAudit').FormalizationAuditReview;
    accept(
      workspace: string,
      fileHandoff: boolean,
      turnId: string,
      response?: { turnId: string; text: string },
    ): import('./formalizationAudit').FormalizationAuditReview;
    turn(fileHandoff: boolean, view?: string): string;
    completion(status: string, turnId?: string, diagnostic?: string): void;
    publish(directory: string, result: unknown): string;
    recover(directory: string, expected: Record<string, string>): unknown;
  };
  writeLibraryRelease(
    output: string,
    input: unknown,
  ): { file: string; digest: string; id: string; revision: string; modules: number; declarations: number };
  openLibraryRelease(
    file: string,
    text: string,
    digest: string,
  ): {
    select(input: unknown): LibrarySelection;
    materialize(lock: LibrarySelection): LibraryPack | null;
  };
  prepareEnrichmentRequest(
    file: string,
    problem: string,
    retry?: string,
  ): {
    projectRoot: string;
    roots: import('./leanKnowledgeEnrichment').LeanKnowledgeEnrichmentRoot[];
    indices: number[];
  };
  finishEnrichmentRequest(
    request: unknown,
    collection: unknown,
  ): import('../solver/theoremKnowledgeEnrichment').KnowledgeEnrichment;
  writeKnowledgeEnrichment(
    file: string,
    value: unknown,
  ): {
    file: string;
    sha256: string;
    digest: string;
    records: number;
    roots: number;
    reportedRoots: number;
    missing: number;
    collected: number;
    failed: number;
    unavailable: number;
  };
  validateKnowledgeEnrichment(value: unknown): import('../solver/theoremKnowledgeEnrichment').KnowledgeEnrichment;
  knowledgeCollectorIdentity<V extends import('./leanKnowledgeEnrichment').LeanKnowledgeCollectorVersion>(
    version: V,
  ): { version: V; source: string; digest: string };
  knowledgeCollectorQuery(
    root: unknown,
    modules: unknown,
    index: number,
    version: string,
  ): { source: string; queryFile: string; referenceMarker: string; contextOutput: string; typeOutput: string };
  buildAuthorizedKnowledge(
    config: string,
    problem: unknown,
  ): {
    base: import('../solver/theoremKnowledge').TheoremKnowledgeBase;
    originSha256: string;
    libraryModules: number;
    libraryPackDigest: string | null;
  };
  verifyAuthorizedKnowledge(file: string, digest: string, expected: unknown): void;
  searchArchivedKnowledge(
    metadata: unknown,
    requests: readonly { query: string; goal?: string }[],
    options: unknown,
  ): string[];
  inspectKnowledgeObjects(file: string, directory: string, sources: Record<string, { bytes: number }>): void;
  readKnowledgeObject(file: string, directory: string, hash: string, bytes: number): string;
  writeKnowledgeObjects(file: string, directory: string, manifest: string, sources: Record<string, string>): void;
  inspectAutoModule(name: string, source: string, modules: string[], allowSorry: boolean): string[];
  validateLegacyRelease(
    files: import('./libraryLegacyBinding').LegacyLibraryArtifacts,
    bytes: Uint8Array,
    pin: string,
  ): { artifacts: LibraryReleaseArtifacts; normalizedPin: string; release: ValidatedLibraryRelease };
  resolveHostLibrary(
    config: string,
    workspace: string,
    task: string,
    target: import('./libraryHostConfig').LibraryHostTarget,
    parentOnly: boolean,
    commit?: string,
  ): EffectiveLibraryPack;
  authorizeChildLibrary(
    config: string,
    workspace: string,
    target: import('./libraryHostConfig').LibraryHostTarget,
    contents: string,
  ): void;
  hostRegistryEvidence(
    config: string,
    workspace: string,
    kind: string,
    key: string,
    contents: string,
    write: boolean,
  ): boolean;
  validateHostRelease(files: LibraryReleaseArtifacts, pin: string): ValidatedLibraryRelease;
  effectiveHostRelease(files: LibraryReleaseArtifacts, policy: unknown): EffectiveLibraryPack;
  hostDependencyLockDigest(bytes: Uint8Array): string;
  installLibraryPack(
    project: string,
    pack: LibraryPack,
    trusted: readonly string[],
    owned: readonly string[],
  ): Record<string, string>;
  buildLibraryPack(command: string, input: unknown, env: NodeJS.ProcessEnv): LibraryPack;
  captureRetrievalCorpus(root: string, scopes: readonly string[]): Promise<MathRetrievalCorpus>;
  verifyRetrievalCorpus(root: string, manifest: string): void;
  searchRetrievalCorpus(
    root: string,
    manifest: string,
    queries: readonly string[],
    limit: number,
    goal?: string,
    cache?: MathRetrievalCache,
  ): string;
  runGit(
    root: string,
    args: readonly string[],
    maxBytes: number,
    timeoutMs: number,
    env: NodeJS.ProcessEnv,
    input?: Buffer,
  ): { stdout: Buffer; stderr: Buffer; status: number | null; signal: number | null; errno: number | null };
  leanSandboxArguments(input: unknown): string[];
  leanPackageMount(project: string, checkout: string): string | null;
  leanSandboxPackageFiles(
    project: string,
    sandboxProject: string,
    packages: string,
    mount: string | undefined,
    temp: string,
    sealed: boolean,
  ): { overrides: string; manifest: string | null } | null;
  solverLakeModule(sourceRoot: string, output: string, file: string): string[];
  parseSolverOptions(args: string[], entry: string): RunValues;
  solverStrategy(values: RunValues, saved: unknown, modelSpecified: boolean, customModules: boolean): Strategy;
  solverLimits(
    values: RunValues,
    strategy: Strategy,
    savedApproval: boolean,
  ): {
    planApproval: boolean;
    maxRunMs: number;
    proofTimeoutMs: number;
    preparationMs: number;
    maxTurnMs: number;
    maxTurns: number;
    evaluatorMs: number;
    tokenLimit: number;
  };
  solverFrozenConfiguration(saved: unknown, expected: unknown): { restoreMethod: boolean; tokenLimit: number };
  TeamMailbox: new (
    sequence: number,
    entries: { threadId: string; status: string; sequence?: number }[],
  ) => {
    queue(thread: string): void;
    recover(thread?: string): number[];
    queued(thread: string): number[];
    handoff(thread: string, indices: number[]): number;
    confirm(thread: string, sequence: number, ack: unknown, connected: boolean, indices: number[]): void;
  };
  teamSessionBinding(event: Record<string, unknown>): unknown;
  prepareWorkerProject(worktree: string, problem: SolverProblem): string;
  teamTurnCallback(params: Record<string, unknown>): string | null;
  TeamTurnHandoff: new () => {
    acknowledge(operation: string, reply: Record<string, unknown>): void;
    ready(interrupted: boolean): boolean;
  };
  nextTeamMember(input: TeamMemberInputs): TeamMemberStep;
  saveTeamResearchCheckpoint(input: {
    directory: string;
    worktree: string;
    runId: string;
    problemReceiptDigest: string;
    environmentDigest: string;
    agentId: string;
    taskId: string;
    commit: string;
    summary: string;
    status: import('../solver/agentTeamResearch').AgentTeamResearchArtifactStatus;
  }): import('../solver/agentTeamResearch').AgentTeamResearchArtifactReference;
  teamWorkspace(
    request:
      | { action: 'import'; source: string; target: string; commit: string }
      | { action: 'archive'; directory: string; source: string; commits: readonly string[] }
      | { action: 'prepare'; sourceWorktree: string; worktree: string; seedCommit: string; migrationDirectory: string },
  ): void;
  nextResearchStep(event: ResearchObservation): ResearchStep;
  projectMathEnvironment(source: NodeJS.ProcessEnv): Record<string, string>;
  resolveMathEnvironment(source: NodeJS.ProcessEnv, file: string, homes: string[]): NodeJS.ProcessEnv;
  ProofEnvironmentLease: new () => {
    acquire(path: string, token: string, timeoutMs: number): Promise<void>;
    close(): void;
  };
  verifierElanHome(source: NodeJS.ProcessEnv, host: NodeJS.ProcessEnv, home: string): string | null;
  verifierToolchainBin(project: string, env: NodeJS.ProcessEnv, home: string): string | null;
  verifierToolIdentity(
    project: string,
    source: NodeJS.ProcessEnv,
    host: NodeJS.ProcessEnv,
    home: string,
  ): string | null;
  LeanDiagnosticSession: new (
    project: string,
    library: string,
    files: readonly string[],
    skip: readonly string[],
    environment: string,
    limit: number,
    tool?: string,
  ) => {
    next(expired: boolean): DiagnosticStep;
    record(result: unknown): DiagnosticStep;
    checkpoint(result: unknown): void;
  };
  authenticatedLeanEvalReceipt(
    file: string,
    current: string,
    env: NodeJS.ProcessEnv,
  ): import('./leanEvalBootstrap').LeanEvalBootstrapReceipt;
  bootstrapLeanTask(
    workspace: string,
    inputJson: string,
    env: NodeJS.ProcessEnv,
    artifacts?: LibraryReleaseArtifacts,
    policy?: import('./libraryEffectivePack').LibraryTaskPolicy,
  ): import('./leanTask').LeanTaskReceipt;
  solverProofImports(
    problem: Pick<SolverSourceConstraints, 'sourceImports' | 'trustedFiles' | 'declarations'>,
    source: string,
  ): string[];
  mergeTaskChanges(
    project: string,
    problem: Pick<
      SolverProblem,
      'ownedFiles' | 'projectRelative' | 'frozenFiles' | 'sourceImports' | 'trustedFiles' | 'declarations'
    >,
    changes: readonly import('../solver/cooperativeProof').DeclarationChange[],
    imports: readonly { file: string; module: string }[],
    conditions: readonly import('../solver/tasks').CooperativeTask[],
    delivery?: { seed: string; sources: { file: string; before: string; after: string }[] },
  ):
    | { files: Record<string, string> }
    | { missing: { file: string; name: string; role: 'edited' | 'anchor' } }
    | { io: SourceReadError };
  omitTaskHelpers(source: string, originals: SolverProblem['declarations'][string], names: readonly string[]): string;
  taskDeclarationStart(source: string, offset: number, floor?: number): number;
  conditionalTaskSource(input: import('../solver/conditionalProjection').ConditionalProjectionInput): string;
  conditionalTaskExpected(
    theorem: string,
    taskType: string,
    dependencies: readonly import('../solver/conditionalProjection').ConditionalDependency[],
  ): string;
  taskSourceReferences(source: string, offset: number): { name: string; offset: number; receiverField: boolean }[];
  taskBindingInfo(
    header: string,
    relative: number,
    offset: number,
  ): {
    resultOffset: number;
    parameters: string;
    resultType: string;
    bound: { name: string; offset: number; scope: number }[];
  };
  leanProjectionNotations(
    source: string,
    regions: readonly { startOffset: number; endOffset: number }[],
  ): import('../solver/projectionNotation').ProjectionNotation[];
  projectionOpens(
    sources: Record<string, string>,
    declarations: unknown[],
  ): {
    visible: Record<string, string[]>;
    opened: import('../solver/taskOpenBindings').OpenBinding[][];
    restricted: Record<string, import('../solver/taskOpenBindings').RestrictedOpen[]>;
  };
  leanProjectionScopes(source: string): {
    name?: string;
    qualifiedName?: string;
    namespace: string;
    opens: { namespace: string; command: string; startOffset: number; endOffset: number; local: boolean }[];
    startOffset: number;
    endOffset: number;
    bodyOffset: number;
    parametersOffset: number;
    declarationType: string;
  }[];
  leanReceiptId(row: Record<string, unknown>): string;
  classifyLeanVerification(
    result: {
      exitCode: number | null;
      aborted: boolean;
      timedOut: boolean;
      errorCode?: string;
      errorMessage?: string;
      stdout: string;
      stderr: string;
      diagnostics: string;
    },
    command: string,
    root: string,
    expired: boolean,
    packages?: string,
    exportError?: string,
  ): Pick<import('./verifier').MathematicsVerifierResult, 'status' | 'verifier' | 'error'>;
  leanDeclarationQuery(
    source: string,
    queries: readonly {
      name: string;
      declarationBegin: string;
      declarationEnd: string;
      axiomBegin: string;
      axiomEnd: string;
      dependencyMarker: string;
      referenceMarker: string;
    }[],
    options?: {
      moduleName?: string;
      expectedDeclarationType?: string;
      expectedDeclarationTypes?: Readonly<Record<string, string>>;
      forbiddenImportModules?: readonly string[];
      dependencyCandidates?: readonly string[];
      referenceModules?: readonly { module: string; file: string }[];
      directProof?: boolean;
    },
  ): string;
  leanDeclarationExports(
    stdout: string,
    queries: readonly {
      name: string;
      localName?: string;
      declarationBegin: string;
      declarationEnd: string;
      axiomBegin: string;
      axiomEnd: string;
      referenceMarker: string;
      dependencyMarker: string;
    }[],
    options: { files?: readonly string[]; directProof?: boolean; dependencyCandidates?: readonly string[] },
  ):
    | { error: string }
    | {
        hashes: Record<string, string>;
        types: Record<string, string>;
        axioms: Record<string, string[]>;
        usedDependencies: Record<string, string[]>;
        references: Record<string, import('./leanReferences').LeanDeclarationReferences>;
        direct: Record<string, import('./leanReferences').LeanDeclarationReferences['proof']>;
      };
  parseLeanDeclarationType(source: string, names: readonly string[]): { type: string; universes?: string[] };
  leanReferenceCommands(
    name: string,
    modules: readonly { module: string; file: string }[],
    marker: string,
    options?: { maxBytes: number; maxReferences: number; fuel: number },
  ): string[];
  leanReferenceReport(
    stdout: string,
    marker: string,
    files: readonly string[],
    options: import('./leanReferences').LeanReferenceCollectionOptions,
  ): import('./leanReferences').LeanReferenceReport;
  hasTaskConnection(
    task: import('../solver/tasks').CooperativeTask,
    assignment: import('../solver/tasks').TaskAssignment,
  ): boolean;
  checkTaskInputs(
    task: import('../solver/tasks').CooperativeTask,
    assignment: import('../solver/tasks').TaskAssignment,
    conditions: readonly import('../solver/tasks').CooperativeTask[],
    environment: string,
    problem: string,
  ): void;
  TaskSourceSnapshot: new (
    problem: Pick<
      SolverProblem,
      | 'projectRelative'
      | 'receiptDigest'
      | 'declarations'
      | 'trustedFiles'
      | 'sourceImports'
      | 'frozenFiles'
      | 'targets'
    >,
    commit: string,
    entries: [string, string][],
  ) => {
    needsBase(task: import('../solver/tasks').CooperativeTask): boolean;
    project(
      request: import('../solver/taskSourceSnapshot').SourceRequest & { observe: true },
      original?: string,
    ): import('../solver/taskSourceSnapshot').SourceObservation;
    project(
      request: import('../solver/taskSourceSnapshot').SourceRequest & { observe: false },
      original?: string,
    ): Record<string, string>;
    expected(
      task: import('../solver/tasks').CooperativeTask,
      conditions: readonly import('../solver/tasks').CooperativeTask[],
    ): string | null;
  };
  renderTaskFile(
    problem: Pick<SolverSourceConstraints, 'sourceImports' | 'declarations' | 'trustedFiles'>,
    source: string,
    edits: import('../solver/taskProjectionFile').TaskFileProjection,
  ): string;
  ProofReferenceSnapshot: new (entries: [string, string][]) => {
    bytes: number;
    contextDigest: string;
    inputs(
      root: { file: string; name: string },
      references: { file: string; name: string }[],
      statementOnly: boolean,
      typedRoot: boolean,
    ): { file: string; name?: string; digest: string }[] | null;
  };
  taskFileChanges(
    file: string,
    project: string,
    originals: SolverProblem['declarations'][string],
    before: string,
    after: string,
    seed: string,
    task?: import('../solver/tasks').CooperativeTask,
  ): import('../solver/cooperativeProof').DeclarationChange[];
  compactTaskSources(
    originals: SolverProblem['declarations'],
    sources: Record<string, string>,
    task: import('../solver/tasks').CooperativeTask,
    retained: readonly string[],
    preserved: readonly { file: string; name: string }[],
  ): Record<string, string>;
  deterministicLeanFailure(batch: VerificationFailureInput): boolean;
  leanResourceLimitFailure(batch: VerificationFailureInput): boolean;
  shouldRetryFullTaskProjection(
    proofs: { projectionMode?: 'compact'; passed: boolean; verification: VerificationFailureInput }[],
  ): boolean;
  taskTypeContractError(task: Pick<import('../solver/tasks').CooperativeTask, 'id' | 'kind' | 'type'>): string | null;
  RecoveryRecheck: new (
    opened: ReturnType<NativeProcess['openRecoveredSnapshot']>,
    gitEnv: NodeJS.ProcessEnv,
    env: NodeJS.ProcessEnv,
  ) => {
    context(): { problem: SolverProblem; canonicalCommit: string; environmentDigest: string; worktree: string };
    nextBatch(): import('../solver/recovery').RecoveryCheckBatch | null;
    checked(checks: string): import('../solver/recovery').RecoveryCheckBatch | null;
    rejected(reason: string): import('../solver/recovery').RecoveryCheckBatch | null;
    interrupt(): void;
    result(): {
      report: import('../solver/recovery').SnapshotRecovery;
      state: import('../solver/archive').SolverRunState;
    };
  };
  openRecoveredSnapshot(
    output: string,
    env: NodeJS.ProcessEnv,
  ): {
    state: import('../solver/archive').SolverRunState;
    report: import('../solver/recovery').SnapshotRecovery;
    reportFile: string;
    worktree: string;
  };
  recoverMathSnapshot(
    snapshot: string,
    output: string,
    env: NodeJS.ProcessEnv,
    source?: string,
  ): import('../solver/recovery').SnapshotRecovery;
  buildContributionFlow(
    state: import('../solver/archive').SolverRunState,
    journal: import('../solver/contributionFlow').ContributionJournal | undefined,
    continuation: ReturnType<typeof import('../solver/progress').buildProofContinuation>,
  ): import('../solver/contributionFlow').ResearchContributionFlow;
  freezeContinuation(directory: string, manifest: string, digest: string, contents: Record<string, string>): string;
  autoLibraryPlannerInput(data: string): import('./autoLibraryPlanner').AutoLibraryPlannerInput | null;
  captureSeedSource(source: string, destination: string, state: import('../solver/archive').SolverRunState): unknown;
  checkSeedCheckout(
    state: import('../solver/archive').SolverRunState,
    previous: string | undefined,
    seeded: boolean,
  ): void;
  prepareSeedCheckout(state: import('../solver/archive').SolverRunState, source: unknown, previous?: string): string;
  SeedDeclarationVerifier: new () => {
    run(
      frozen: string,
      stage: string,
      request: unknown,
      env: NodeJS.ProcessEnv,
      timeoutMs?: number,
    ): Promise<import('./mathProcess').MathProcessResult>;
    cancel(): void;
  };
  installSeedCheckout(state: import('../solver/archive').SolverRunState, commit: string): void;
  seedSourcePolicy(problem: import('../solver/problem').SolverProblem): string;
  seedConfiguration(state: import('../solver/archive').SolverRunState): string;
  seedPrepared(state: import('../solver/archive').SolverRunState, file: string, seeded: boolean): void;
  seedCaptureIdentity(
    source: unknown,
    state: import('../solver/archive').SolverRunState,
    file: string,
    sourceFile: string,
  ): void;
  freezeSeedSource(
    source: unknown,
    digest: string,
    directory: string,
  ): import('../solver/continuationInput').ContinuationSnapshot;
  buildInspectionBase(
    state: import('../solver/archive').SolverRunState,
    result?: Record<string, unknown>,
  ): import('../solver/inspection').InspectionBase;
  inspectStoredArtifacts(
    stateFile: string,
    state: import('../solver/archive').SolverRunState,
  ): Pick<import('../solver/storedRunInspection').StoredRunInspectionArtifacts, 'continuation' | 'declarations'>;
  renderInspectionReport(report: Parameters<typeof import('../solver/inspection').renderRunInspection>[0]): string;
  readInspectionJournal(
    runId: string,
    output?: string,
    batch?: string,
    log?: string,
  ): {
    journal: import('../solver/storedRunInspection').StoredInspectionJournal;
    eventsJson: string;
  };
  authenticatedLeanTaskReceipt(file: string, env: NodeJS.ProcessEnv): import('./leanTask').LeanTaskReceipt;
  authenticatedSolverProblem(workspace: string, receipt: unknown, env: NodeJS.ProcessEnv): SolverProblem;
  solverSourceViolation(
    project: string,
    problem: SolverSourceConstraints,
  ):
    | {
        file: string;
        message: ConstructorParameters<typeof SolverSourceError>[1];
        declaration: string | null;
        exampleLine?: number;
      }
    | SourceReadError
    | null;
  leanTypeQueryCommands(type: string, output: string, application?: string): string;
  leanTypeQueryProjection(input: unknown): {
    files: { file: string; source: string }[];
    query: string;
    output: string;
    commands: string;
    digest: string;
  };
  historicalLeanEvalManifest(rootLock: string, lakefile: string, toolchain: string): string;
  leanEvalObligations(
    id: string,
    config: string,
    holes: string,
    challenge: string,
    template: string,
    lakefile: string,
    toolchain: string,
  ): {
    holeNames: readonly string[];
    publicObligations: readonly Readonly<{ name: string; kind: 'theorem' | 'def'; declarationHash: string }>[];
  };
  scanLeanDeclarations(source: string, mode: 'named' | 'projection' | 'legacy-where'): LeanSourceDeclaration[];
  harvestLeanModule(store: string, key: string, root: string, stem: string): LeanModuleArtifact[] | null;
  restoreLeanModule(directory: string, secret: string, store: string, key: string): LeanModuleArtifact[] | null;
  persistLeanModule(directory: string, secret: string, store: string, key: string, files: LeanModuleArtifact[]): void;
  leanArtifactDigest(output: string): string;
  retainLeanDiagnostics(
    project: string,
    context: unknown,
    result: unknown,
  ): { reference: LeanDiagnosticArtifactReference; observed: LeanDiagnosticMessage[] };
  capturedLeanDiagnostics(project: string, reference: LeanDiagnosticArtifactReference, environment: string): boolean;
  saveLatestLeanDiagnostics(project: string, record: unknown): void;
  listProbePackageInputs(
    root: string,
    sourceOnly: boolean,
    checkpoint: () => void,
  ): { relative: string; source: string; links: string[] }[];
  copyProbeSnapshotFile(
    source: string,
    checkpoint: () => void,
    size: number,
    target?: string,
  ): { digest: string; identity: string; bytes: number; mode: number };
  readProofImageSeed(
    path: string,
    helperDigest: string,
    config: Record<string, string | null>,
    contents: string,
  ): (import('./mathProofEnvironmentSeed').MathProofEnvironmentSeed & { imagePath: string }) | null;
  proofImageContentDigest(files: readonly { path: string; digest: string; mode: number }[]): string;
  openProofImageCache(root: string): {
    read(pin: string): import('./mathProofEnvironmentCache').MathProofEnvironmentCacheEntry | null;
    imagePath(entry: import('./mathProofEnvironmentCache').MathProofEnvironmentCacheEntry): string;
    createImagePath(pin: string): string;
    publish(entry: import('./mathProofEnvironmentCache').MathProofEnvironmentCacheEntry): void;
    invalidate(pin: string): void;
  };
  proofEnvironmentConfiguration(project: string): Record<string, string | null>;
  verifySealedProofEnvironment(project: string, descriptor: unknown, path: string, mapped: boolean): void;
  leanImportHeader(source: string): ReturnType<typeof mathConstructionHeader>;
  leanModuleGraph(root: string, files: readonly string[]): MathLocalModule[];
  checkLeanSources(root: string, files: readonly string[]): void;
  leanModuleFile(name: string): string;
  allowedLeanSource(file: string): boolean;
  leanToolchainReadiness(projectRoot: string, env: NodeJS.ProcessEnv, timeoutMs?: number): LeanToolchainReadiness;
  parseLeanDiagnosticOutput(output: string): { messages: LeanDiagnosticMessage[]; raw: string; unlocated: string[] };
  proofReceiptsMatch(...args: EvidenceArguments): boolean;
  attributeProofReceipts(
    ...args: EvidenceArguments
  ): { status: MathematicsVerifierBatchResult['status']; passed: boolean; bound: boolean }[] | null;
  SolverEvaluation: new (
    base: string,
    commit: string,
    digest: string,
    external: boolean,
    official: boolean,
  ) => FinalEvaluationPolicy;
  readRunArchive(file: string): string;
  runArchiveMatches(file: string, identity: string): boolean;
  writeRunArchive(file: string, canonicalJson: string): string;
  CodexTurnEvidence: new () => {
    bind(id: string): void;
    route(id: string): 'early' | 'active' | 'foreign';
    recordOutput(id?: string): void;
    outcome(status: string, submitted: boolean, checkpoint: boolean, finalItem: boolean): string;
  };
  CodexStdout: new (onData: (frames: Buffer[], eof: boolean, tooLarge: boolean, errno: number) => void) => {
    childFd(): number;
    spawned(): void;
    close(): void;
  };
  CodexStdin: new (onError: (errno: number) => void) => {
    childFd(): number;
    spawned(): void;
    write(json: string): void;
    close(): void;
  };
  solverConclusion(
    report: import('../solver/researchLoop').SettlementReport,
  ): import('../solver/researchLoop').RunConclusion;
  codexInitialize(experimental: boolean): Record<string, unknown>;
  codexThreadDispatch(
    id: string,
    metadataOnly: boolean,
    settings: Record<string, unknown>,
    tools?: readonly unknown[],
    bootstrap?: Record<string, unknown>,
  ): {
    method: string;
    params: Record<string, unknown>;
  };
  codexMemberInput(
    envelope: Record<string, unknown>,
    threadId: string,
    message: string,
    first: boolean,
    skills: readonly { name: string; path: string; loading: string }[],
  ): Record<string, unknown>;
  codexTurnDispatch(spec: unknown): Record<string, unknown>;
  codexBindThread(spec: unknown, result: Record<string, unknown>): string;
  CodexChild: new (
    program: string,
    environment: NodeJS.ProcessEnv,
    input: object,
    output: object,
    onExit: (code: number | null, signal: number | null) => void,
    launch?: { args: string[]; descriptors: readonly number[]; infoDescriptor?: number },
    onIdentity?: (result: { identity?: HarnessProcessIdentity; error?: string }) => void,
  ) => {
    stop(): Promise<void>;
    confirm(): Promise<import('./mathProcess').MathProcessStopReceipt>;
  };
  CodexRequests: new () => {
    open(method: string): number | null;
    take(id: number): string | null;
    has(id: number): boolean;
    close(): void;
    fail(): number[];
  };
  Sub2ApiExchange: new () => {
    start(
      port: number,
      key: string,
      streaming: boolean,
      body: string,
    ): Promise<{ status: number; contentType: string }>;
    read(): Promise<Buffer | null>;
    cancel(): void;
  };
  Sub2ApiCredential: new (
    token?: string,
    command?: {
      executable: string;
      profile: string;
      args: string[];
      environment: Record<string, string>;
      timeoutMs: number;
      refreshMs: number;
    },
  ) => { load(): Promise<string>; close(): void };
  responsesAdmissionError(body: string, model: string, effort: string, outputSchema?: string): string | null;
  ResponseUsageObserver: new (streaming: boolean) => {
    accept(chunk: Uint8Array): number;
    readonly terminal: boolean;
    finish(failure?: string): import('../runtime/modelRequest').ModelRequestReceipt;
  };
  buildTokenBudget(
    maxTotalTokens: number,
    records: readonly NativeBudgetObservation[],
    enforcement: TokenBudget['enforcement'],
  ): TokenBudget;
  projectTeamBudget(input: NativeTeamBudgetInput): AgentTeamBudgetProjection;
  nextProofRecovery(
    freeze: boolean,
    declaration: boolean,
    proof: boolean,
  ): 'freeze' | 'declarations' | 'proof' | 'done';
  savedProofRecovery(reviewAllowed: boolean, frozenPending: boolean, passed: boolean, phase: string): boolean;
  researchRecoverable(reason: string): boolean;
  researchRetryDelay(
    reason: string,
    attempts: number,
    turns: number,
    maxTurns: number,
    remainingMs: number,
    aborted: boolean,
  ): number | null;
  researchCooldownDelay(
    reason: string,
    frameTooLarge: boolean,
    cycles: number,
    maxTurns: number,
    remainingMs: number,
    aborted: boolean,
  ): number | null;
  researchCooldownWait(
    nextRetryAt: number,
    now: number,
    allowed: boolean,
    turns: number,
    maxTurns: number,
    remainingMs: number,
  ): number | null;
  declarationRecovery(
    commit: string,
    pendingCommit: string | undefined,
    pendingDigest: string | undefined,
    completed: boolean,
    requested: boolean,
    requestDigest: string | undefined,
  ): 'check' | 'cleanup' | 'none';
  identify(info: Record<string, unknown>): HarnessProcessIdentity;
  confirm(identity: HarnessProcessIdentity): MathProcessStopReceipt;
  reap(identity: HarnessProcessIdentity): void;
  exitTicks(): number | null;
  probe(pid: number): 'active' | 'absent' | 'unavailable';
  signal(pid: number, signal: string, exitTicks?: number): boolean;
  sweep(sid: number, exitTicks: number): number | null;
}>;

function load(expected: string, directory: string): NativeProcess {
  const fd = fs.openSync(
    path.join(directory, 'theoremos-process.node'),
    fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW | fs.constants.O_NONBLOCK,
  );
  try {
    const stat = fs.fstatSync(fd);
    if (
      !stat.isFile() ||
      (stat.mode & 0o222) !== 0 ||
      crypto.createHash('sha256').update(fs.readFileSync(fd)).digest('hex') !== expected
    )
      throw new Error('math_native_process_digest_invalid');
    const handle = { exports: {} };
    // Load the exact inode that was checked. Keep its descriptor for the lifetime of
    // the loaded addon so this dlopen name cannot be reused for another library.
    process.dlopen(handle, `/proc/self/fd/${fd}`);
    return handle.exports as NativeProcess;
  } catch (error) {
    fs.closeSync(fd);
    throw error;
  }
}

// The image runs its worker sources using Bun's --define. Standalone CJS bundles
// have their own compile-time pin and can be moved together with the addon.
function configuredNativeProcess() {
  if (typeof __THEOREMOS_NATIVE_PROCESS_SHA256__ !== 'undefined')
    return load(__THEOREMOS_NATIVE_PROCESS_SHA256__, __dirname);
  if (typeof __THEOREMOS_WORKER_PROCESS_SHA256__ !== 'undefined')
    return load(__THEOREMOS_WORKER_PROCESS_SHA256__, path.resolve(__dirname, '../../out/main'));
}
export const nativeProcess = configuredNativeProcess();
