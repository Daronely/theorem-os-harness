import fs from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { canonicalMathJson, mathDigest, readMathText, writeMathTextDurable } from '../math/mathRuntimeIo';
import { assertMathCanonicalPath, isMathPathWithin } from '../math/paths';
import { inspectScopedLeanDeclarations, leanDeclarationKeys } from '../math/leanSource';
import { leanNameWithoutRoot, maskLeanCommentsAndStrings } from '../math/leanSyntax';
import { bindLeanPackages } from '../math/leanDiagnostics';
import { formalVerificationToolIdentity } from '../math/verifier';
import { hasDeterministicLeanFailure, proofReuseEnvironment } from './proofReuse';
import {
  applyTaskChanges,
  ownedSourceDigest,
  taskChanges,
  TaskIntegrationMissingDeclarationError,
  type DeclarationChange,
} from './cooperativeProof';
import {
  checkTeamDeclarationArtifacts,
  DeclarationArtifactCheckError,
  DeclarationSubmissionError,
  teamDeclarationListSchema,
  validateDeclarationArtifact,
  type DeclarationArtifact,
  type DeclarationArtifactIdentity,
  type DeclarationSubmission,
} from './declarationArtifacts';
import {
  assertSolverSources,
  committedSource,
  commitSolverSources,
  git,
  solverProofImports,
  withSolverWorktree,
} from './problem';
import { locateKnowledgeDeclaration } from './theoremKnowledge';
import { solverSourceDigest } from './modules/evidence';
import { archiveAgentTeamCommits, importAgentTeamCommit } from './agentTeamWorkspace';
import { teamExposureKind, teamSpawnHistory, type AgentTeamAdoptionDependency } from './agentTeamState';

type Identity = { runId: string; problemReceiptDigest: string; environmentDigest: string };
export type AgentTeamProofProvenance = z.infer<typeof provenanceSchema>;
export type AgentTeamProofDelivery = Readonly<
  Identity & {
    schema: 'theorem-os.agent-team-proof-delivery.v1';
    id: string;
    agentId: string;
    sourceWorktree: string;
    seedCommit: string;
    commit: string;
    sourceDigest: string;
    declarations: DeclarationSubmission['declarations'];
    artifacts: readonly DeclarationArtifact[];
    changes: readonly DeclarationChange[];
    imports: readonly { file: string; module: string }[];
    inferredHelperTypes?: string[];
    provenance?: AgentTeamProofProvenance;
  }
>;
export type AgentTeamProofAdoption = Readonly<
  Identity & {
    schema: 'theorem-os.agent-team-proof-adoption.v1';
    id: string;
    deliveryId: string;
    beforeCommit: string;
    commit: string;
    sourceDigest: string;
    artifacts: readonly DeclarationArtifact[];
  }
>;
type AgentTeamProofAdoptionIntent = Readonly<
  Identity & {
    schema: 'theorem-os.agent-team-proof-adoption-intent.v1';
    id: string;
    worktree: string;
    adoption: AgentTeamProofAdoption;
  }
>;
type CheckInput = {
  state: DeclarationArtifactIdentity;
  env: NodeJS.ProcessEnv;
  signal: AbortSignal;
  timeoutMs?: number;
  assertWriterStopped: () => void;
  evidenceDirectory: string;
};
export type TeamFailureCache = Map<string, { commit: string; agentId: string; error: DeclarationArtifactCheckError }>;
export class ReusedTeamCheckFailure extends DeclarationArtifactCheckError {
  constructor(
    readonly previous: { commit: string; agentId: string },
    error: DeclarationArtifactCheckError,
  ) {
    super(error.declaration, error.verification);
  }
}
export class MissingAdoptionDependencyError extends DeclarationSubmissionError {
  constructor(
    message: string,
    readonly missing: AgentTeamAdoptionDependency[],
    cause: Error,
  ) {
    super(message, { cause });
  }
}
type IntegrationInput = CheckInput & { delivery: AgentTeamProofDelivery; worktree: string; expectedCommit: string };
type AdoptionLocation = Pick<IntegrationInput, 'state' | 'worktree' | 'expectedCommit' | 'evidenceDirectory'>;
const hash = z.string().regex(/^[a-f0-9]{64}$/u),
  commitHash = z.string().regex(/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/u);
const identitySchema = { runId: z.string().min(1), problemReceiptDigest: hash, environmentDigest: hash };
const provenanceSchema = z
  .object({
    objectiveRevision: z.number().int().positive().optional(),
    objectiveDigest: hash.optional(),
    taskId: z.string().min(1).optional(),
    workKind: z.enum(['research', 'proof', 'independent-reconstruction', 'review', 'assembly']).optional(),
    spawnHistory: teamSpawnHistory.optional(),
    exposures: z
      .array(
        z
          .object({
            deliveryId: hash,
            agentId: z.string().min(1),
            taskId: z.string().min(1),
            commit: commitHash,
            kind: teamExposureKind,
            at: z.string().min(1),
          })
          .strict(),
      )
      .optional(),
  })
  .strict();
export const deliverySchema = z
  .object({
    schema: z.literal('theorem-os.agent-team-proof-delivery.v1'),
    id: hash,
    ...identitySchema,
    agentId: z.string().trim().min(1).max(1000),
    sourceWorktree: z.string().min(1),
    seedCommit: commitHash,
    commit: commitHash,
    sourceDigest: hash,
    declarations: teamDeclarationListSchema,
    artifacts: z.array(z.unknown()).min(1),
    changes: z.array(
      z
        .object({
          file: z.string(),
          name: z.string(),
          before: z.string().optional(),
          after: z.string(),
          beforeName: z.string().optional(),
          afterName: z.string().optional(),
          tail: z.string().optional(),
        })
        .strict(),
    ),
    imports: z.array(z.object({ file: z.string(), module: z.string() }).strict()),
    inferredHelperTypes: z.array(z.string()).optional(),
    provenance: provenanceSchema.optional(),
  })
  .strict();
const adoptionSchema = z
  .object({
    schema: z.literal('theorem-os.agent-team-proof-adoption.v1'),
    id: hash,
    ...identitySchema,
    deliveryId: hash,
    beforeCommit: commitHash,
    commit: commitHash,
    sourceDigest: hash,
    artifacts: z.array(z.unknown()).min(1),
  })
  .strict();
const fail = (reason: string): never => {
  throw new Error(`math_agent_team_proof_${reason}`);
};
const identityOf = (state: DeclarationArtifactIdentity): Identity => ({
  runId: state.runId,
  problemReceiptDigest: state.problem.receiptDigest,
  environmentDigest: state.environmentDigest,
});
const recordId = ({ id: _id, ...record }: { id: string }) => mathDigest(canonicalMathJson(record));
const sameIdentity = (record: Identity, state: DeclarationArtifactIdentity) =>
  canonicalMathJson(identityOf(state)) ===
  canonicalMathJson({
    runId: record.runId,
    problemReceiptDigest: record.problemReceiptDigest,
    environmentDigest: record.environmentDigest,
  });

function validateDelivery(value: unknown, state: DeclarationArtifactIdentity): AgentTeamProofDelivery {
  const parsed = deliverySchema.parse(value),
    artifacts = parsed.artifacts.map(validateDeclarationArtifact);
  const delivery = { ...parsed, artifacts } as AgentTeamProofDelivery;
  if (recordId(delivery) !== delivery.id || !sameIdentity(delivery, state)) return fail('delivery_identity_changed');
  if (
    delivery.inferredHelperTypes?.some(
      key =>
        !delivery.declarations.some(
          declaration =>
            key === declaration.file + '\0' + declaration.name &&
            !state.problem.declarations[declaration.file]?.some(
              original => original.name === declaration.name || original.name === declaration.name.split('.').at(-1),
            ),
        ),
    )
  )
    return fail('delivery_evidence_changed');
  if (
    artifacts.length !== delivery.declarations.length ||
    artifacts.some(
      (artifact, index) =>
        !sameIdentity(artifact, state) ||
        artifact.proof.commit !== delivery.commit ||
        artifact.proof.sourceDigest !== delivery.sourceDigest ||
        canonicalMathJson(artifact.declaration) !== canonicalMathJson(delivery.declarations[index]),
    )
  )
    return fail('delivery_evidence_changed');
  return delivery;
}

/** Restored evidence is history; integration always checks the selected declarations again. */
export function readAgentTeamProofDelivery(file: string, state: DeclarationArtifactIdentity): AgentTeamProofDelivery {
  assertMathCanonicalPath(file);
  return validateDelivery(JSON.parse(readMathText(file)), state);
}

function evidenceFile(
  input: Pick<CheckInput, 'state' | 'evidenceDirectory'>,
  kind: 'deliveries' | 'adoptions' | 'adoption-intents',
  id: string,
  worktree: string,
): string {
  assertMathCanonicalPath(input.evidenceDirectory);
  if ([input.state.problem.workspace, worktree].some(root => isMathPathWithin(root, input.evidenceDirectory)))
    return fail('evidence_inside_source_workspace');
  const file = path.join(input.evidenceDirectory, kind, `${id}.json`);
  assertMathCanonicalPath(file);
  return file;
}

function persist(
  input: CheckInput,
  kind: 'deliveries' | 'adoptions' | 'adoption-intents',
  record: AgentTeamProofDelivery | AgentTeamProofAdoption | AgentTeamProofAdoptionIntent,
  worktree: string,
): void {
  const file = evidenceFile(input, kind, record.id, worktree),
    directory = path.dirname(file);
  fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
  assertMathCanonicalPath(file);
  const text = canonicalMathJson(record);
  if (fs.existsSync(file)) {
    if (readMathText(file) !== text) return fail('evidence_changed');
  } else writeMathTextDurable(file, text, 0o400);
}

const intentId = (input: AdoptionLocation, delivery: AgentTeamProofDelivery) =>
  mathDigest(
    canonicalMathJson({
      ...identityOf(input.state),
      worktree: input.worktree,
      deliveryId: delivery.id,
      beforeCommit: input.expectedCommit,
    }),
  );

function validateAdoption(
  value: unknown,
  state: DeclarationArtifactIdentity,
  delivery: AgentTeamProofDelivery,
): AgentTeamProofAdoption {
  const parsed = adoptionSchema.parse(value),
    artifacts = parsed.artifacts.map(validateDeclarationArtifact);
  const adoption = { ...parsed, artifacts } as AgentTeamProofAdoption;
  if (recordId(adoption) !== adoption.id || !sameIdentity(adoption, state) || adoption.deliveryId !== delivery.id)
    return fail('adoption_identity_changed');
  if (
    artifacts.length !== delivery.declarations.length ||
    artifacts.some(
      (artifact, index) =>
        !sameIdentity(artifact, state) ||
        artifact.proof.commit !== adoption.commit ||
        artifact.proof.sourceDigest !== adoption.sourceDigest ||
        canonicalMathJson(artifact.declaration) !== canonicalMathJson(delivery.declarations[index]),
    )
  )
    return fail('adoption_evidence_changed');
  return adoption;
}

function readIntent(input: AdoptionLocation, delivery: AgentTeamProofDelivery): AgentTeamProofAdoption | undefined {
  const id = intentId(input, delivery),
    file = evidenceFile(input, 'adoption-intents', id, input.worktree);
  if (!fs.existsSync(file)) return;
  const intent = z
    .object({
      schema: z.literal('theorem-os.agent-team-proof-adoption-intent.v1'),
      id: hash,
      ...identitySchema,
      worktree: z.string(),
      adoption: z.unknown(),
    })
    .strict()
    .parse(JSON.parse(readMathText(file)));
  if (intent.id !== id || intent.worktree !== input.worktree || !sameIdentity(intent as Identity, input.state))
    return fail('adoption_intent_changed');
  const adoption = validateAdoption(intent.adoption, input.state, delivery);
  if (adoption.beforeCommit !== input.expectedCommit) return fail('adoption_intent_changed');
  return adoption;
}

/** Read the finalized checked transition, including historical journals without a receipt ID. */
export function readRecordedAgentTeamAdoption(
  input: AdoptionLocation & { commit: string; receiptId?: string },
  delivery: AgentTeamProofDelivery,
): AgentTeamProofAdoption | undefined {
  // The final receipt identifies the checked commit; the intent binds it to this receiver's worktree.
  const id = readIntent(input, delivery)?.id;
  if (!id) return;
  if (input.receiptId !== undefined && input.receiptId !== id) return fail('adoption_identity_changed');
  const file = evidenceFile(input, 'adoptions', id, input.worktree);
  const receipt = validateAdoption(JSON.parse(readMathText(file)), input.state, delivery);
  if (receipt.id !== id || receipt.commit !== input.commit || receipt.beforeCommit !== input.expectedCommit)
    return fail('adoption_identity_changed');
  return receipt;
}

function retainEvidence(
  input: CheckInput,
  worktree: string,
  artifacts: readonly DeclarationArtifact[],
  commit: string,
): void {
  const commits = [...new Set([commit, ...artifacts.map(artifact => artifact.proof.verification.targetCommit)])];
  // Validate the host evidence location before creating or moving source objects there.
  evidenceFile(input, 'deliveries', 'source-archive', worktree);
  archiveAgentTeamCommits(path.join(input.evidenceDirectory, 'sources.git'), worktree, commits);
  for (const id of commits) {
    commitHash.parse(id);
    git(worktree, ['update-ref', `refs/math/agent-team/evidence/${id}`, id]);
  }
}

function importEvidenceCommit(input: IntegrationInput, commit: string): void {
  try {
    git(input.worktree, ['cat-file', '-e', `${commit}^{commit}`]);
    return;
  } catch {
    /* An independent receiver may not have this checked source yet. */
  }
  evidenceFile(input, 'deliveries', 'source-archive', input.worktree);
  const archive = path.join(input.evidenceDirectory, 'sources.git');
  let archived = false;
  if (fs.existsSync(archive)) {
    try {
      git(archive, ['cat-file', '-e', `${commit}^{commit}`]);
      archived = true;
    } catch {
      /* Legacy records can predate the host-owned archive. */
    }
  }
  // Legacy shared-worktree evidence is retained in the frozen primary repository.
  // Never read a mutable/deleted member path supplied by a delivery record.
  if (!archived) archiveAgentTeamCommits(archive, input.state.problem.workspace, [commit]);
  importAgentTeamCommit(archive, input.worktree, commit);
}

/** Reuse committed bytes only within one delivery inspection. */
function readDeliverySources(worktree: string, projectRelative: string) {
  const sources = new Map<string, string>();
  return (revision: string, file: string) => {
    const key = revision + '\0' + file;
    let source = sources.get(key);
    if (source === undefined) {
      source = committedSource(worktree, revision, `${projectRelative}/${file}`);
      sources.set(key, source);
    }
    return source;
  };
}

function missingAdoptionDependency(
  error: unknown,
  delivery: AgentTeamProofDelivery,
  problem: DeclarationArtifactIdentity['problem'],
  readProducer: ReturnType<typeof readDeliverySources>,
  readRecipient: ReturnType<typeof readDeliverySources>,
  commit: string,
): MissingAdoptionDependencyError | undefined {
  if (!(error instanceof DeclarationArtifactCheckError) || !hasDeterministicLeanFailure(error.verification)) return;
  const unknown = [
    ...error.message.matchAll(/Unknown (?:identifier|constant) `([^`\n]+)`|The identifier `([^`\n]+)` is unknown/giu),
  ].map(match => match[1] ?? match[2]!);
  if (!unknown.length) return;
  const references = delivery.artifacts.find(
    item => item.declaration.name === error.declaration.name && item.declaration.file === error.declaration.file,
  )?.references;
  const owned = problem.ownedFiles.filter(file => file.endsWith('.lean'));
  const namesAt = (readSource: ReturnType<typeof readDeliverySources>, revision: string) => {
    const namesByFile = new Map<string, Set<string>>();
    return (file: string) => {
      let names = namesByFile.get(file);
      if (!names) {
        names = new Set(inspectScopedLeanDeclarations(readSource(revision, file)).map(item => item.qualifiedName));
        namesByFile.set(file, names);
      }
      return names;
    };
  };
  const producerNamesIn = namesAt(readProducer, delivery.commit),
    recipientNamesIn = namesAt(readRecipient, commit);
  // Lean may report a name relative to the current namespace, including a qualified suffix.
  const matchesName = (reported: string, name: string) =>
    reported.startsWith('_root_.')
      ? leanNameWithoutRoot(reported) === name
      : reported === name || name.endsWith('.' + reported);
  const candidates = new Map<string, AgentTeamAdoptionDependency>();
  const unmatched: string[] = [];
  const inputs = references
    ? [...references.statement, ...references.proof].filter(({ file }) => owned.includes(file))
    : [];
  for (const reported of new Set(unknown)) {
    // Lean references include generated constants. Only declarations spelled out in
    // the producer can be supplied by a checked delivery.
    const named = inputs.filter(
      ({ file, name }) =>
        matchesName(reported, name) && producerNamesIn(file).has(name) && !recipientNamesIn(file).has(name),
    );
    if (!named.length) unmatched.push(reported);
    for (const entry of named) candidates.set(entry.file + '\0' + entry.name, entry);
  }
  if (unmatched.length) {
    // Tactics can use names that disappear from the elaborated proof, such as an unused
    // simp argument. Require the reported token in the checked source and a unique missing match.
    const source = readProducer(delivery.commit, error.declaration.file);
    const { bodyOffset, endOffset } = locateKnowledgeDeclaration(source, error.declaration.name);
    const words = new Set(
      maskLeanCommentsAndStrings(source.slice(bodyOffset, endOffset)).match(
        /[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*/gu,
      ) ?? [],
    );
    for (const reported of unmatched) {
      if (!words.has(reported)) continue;
      const named = owned.flatMap(file =>
        [...producerNamesIn(file)]
          .filter(name => matchesName(reported, name) && !recipientNamesIn(file).has(name))
          .map(name => ({ file, name })),
      );
      const [entry] = named;
      if (entry && named.length === 1) candidates.set(entry.file + '\0' + entry.name, entry);
    }
  }
  const missing = [...candidates.values()];
  if (missing.length) {
    return new MissingAdoptionDependencyError(
      `The recipient is missing ${missing.map(({ file, name }) => `${name} (${file})`).join(', ')}. ` +
        'Adopt the checked delivery for the missing declarations into this workspace, then retry.\n' +
        error.message,
      missing,
      error,
    );
  }
}

/** Every changed declaration must be named and independently checked; metadata never widens source ownership. */
function deliveryPatch(
  problem: DeclarationArtifactIdentity['problem'],
  worktree: string,
  seedCommit: string,
  commit: string,
  declarations: DeclarationSubmission['declarations'],
  readSource = readDeliverySources(worktree, problem.projectRelative),
) {
  if (declarations.some(declaration => !problem.ownedFiles.includes(declaration.file)))
    return fail('declaration_outside_ownership');
  git(worktree, ['merge-base', '--is-ancestor', seedCommit, commit]);
  if (
    problem.ownedFiles.some(
      file => !file.endsWith('.lean') && readSource(seedCommit, file) !== readSource(commit, file),
    )
  )
    return fail('undeclared_source_change');
  const changes = taskChanges(problem, worktree, commit, undefined, { seedCommit }, readSource);
  const changeKey = (file: string, name: string) => `${file}\0${name}`;
  const firstChanges = new Map<string, DeclarationChange>();
  // A declaration can have both a body change and a later reorder entry.
  for (const change of changes) {
    const key = changeKey(change.file, change.name);
    if (!firstChanges.has(key)) firstChanges.set(key, change);
  }
  const keysByFile = new Map<string, ReturnType<typeof leanDeclarationKeys>>();
  const declared = new Set(
    declarations.map(declaration => {
      const source = readSource(commit, declaration.file);
      let location: ReturnType<typeof locateKnowledgeDeclaration>;
      try {
        location = locateKnowledgeDeclaration(source, declaration.name);
      } catch (error) {
        if (error instanceof Error && error.message === 'math_knowledge_declaration_missing_or_ambiguous')
          return fail('declaration_missing');
        throw error;
      }
      let keys = keysByFile.get(declaration.file);
      if (!keys) {
        keys = leanDeclarationKeys(source);
        keysByFile.set(declaration.file, keys);
      }
      const name = keys.get(location.startOffset);
      if (!name) return fail('declaration_missing');
      const key = changeKey(declaration.file, name),
        change = firstChanges.get(key);
      if (declaration.kind === 'definition' && (!change || change.before !== undefined))
        throw new DeclarationSubmissionError('math_agent_team_definition_must_be_new:' + declaration.name);
      if (change?.before && change.before !== change.after) {
        const prior = readSource(seedCommit, declaration.file);
        if (locateKnowledgeDeclaration(prior, declaration.name).kind === 'definition')
          throw new DeclarationSubmissionError('math_agent_team_cannot_replace_definition:' + declaration.name);
      }
      return key;
    }),
  );
  if (
    declared.size !== declarations.length ||
    changes.some(change => !declared.has(changeKey(change.file, change.name)))
  )
    return fail('undeclared_source_change');
  const imports = problem.ownedFiles
    .filter(file => file.endsWith('.lean'))
    .flatMap(file => {
      const before = solverProofImports(problem, readSource(seedCommit, file));
      const after = solverProofImports(problem, readSource(commit, file));
      if (before.some(module => !after.includes(module))) return fail('import_removed');
      return after.filter(module => !before.includes(module)).map(module => ({ file, module }));
    });
  return { changes, imports };
}

function frozenSource(input: CheckInput, worktree: string, commit: string): () => void {
  const { state } = input,
    { problem } = state;
  const identity = canonicalMathJson(identityOf(state));
  return () => {
    input.signal.throwIfAborted();
    input.assertWriterStopped();
    assertSolverSources(problem, worktree);
    if (canonicalMathJson(identityOf(state)) !== identity) return fail('run_identity_changed');
    if (
      git(worktree, ['rev-parse', 'HEAD']) !== commit ||
      git(worktree, [
        'status',
        '--porcelain',
        '--',
        ...problem.ownedFiles.map(file => path.join(problem.projectRelative, file)),
      ])
    )
      return fail('source_changed');
  };
}

/** Called only after the child writer has stopped. No mutable child files become proof evidence. */
export async function checkAgentTeamProofDelivery(
  input: CheckInput & {
    agentId: string;
    worktree: string;
    seedCommit: string;
    declarations: DeclarationSubmission['declarations'];
    provenance?: AgentTeamProofProvenance;
    failureCache?: TeamFailureCache;
    inferredHelperTypes?: string[];
  },
): Promise<AgentTeamProofDelivery> {
  const declarations = teamDeclarationListSchema.parse(input.declarations);
  const agentId = deliverySchema.shape.agentId.parse(input.agentId);
  commitHash.parse(input.seedCommit);
  assertMathCanonicalPath(input.worktree);
  input.signal.throwIfAborted();
  input.assertWriterStopped();
  const { problem } = input.state;
  if (input.worktree === problem.workspace) return fail('worktree_not_isolated');
  const commit = commitSolverSources(problem, input.worktree),
    stable = frozenSource(input, input.worktree, commit);
  stable();
  const patch = deliveryPatch(problem, input.worktree, input.seedCommit, commit, declarations);
  const project = path.join(input.worktree, problem.projectRelative);
  const environmentKey = () => {
    const env = proofReuseEnvironment(project, input.env);
    const tools = env.reusable && env.digest && formalVerificationToolIdentity(project, env.env);
    return tools ? [env.digest, tools] : undefined;
  };
  const environment = input.failureCache && environmentKey();
  const key =
    environment &&
    mathDigest(
      canonicalMathJson({
        ...identityOf(input.state),
        environment,
        declarations,
        inferredHelperTypes: input.inferredHelperTypes,
        // The project trees include trusted local imports, but exclude the worker's top-level research notes.
        project: git(input.worktree, ['rev-parse', commit + ':' + problem.projectRelative]),
        seed: git(input.worktree, ['rev-parse', input.seedCommit + ':' + problem.projectRelative]),
        timeoutMs: Number.isFinite(input.timeoutMs) ? input.timeoutMs : null,
      }),
    );
  const previous = key && input.failureCache?.get(key);
  if (previous)
    throw new ReusedTeamCheckFailure({ commit: previous.commit, agentId: previous.agentId }, previous.error);
  const artifacts = await checkTeamDeclarationArtifacts({
    ...input,
    commit,
    declarations,
    inferredExpectedTypes: new Set(input.inferredHelperTypes),
    assertFrozenSource: stable,
  }).catch(error => {
    if (
      key &&
      input.failureCache &&
      error instanceof DeclarationArtifactCheckError &&
      hasDeterministicLeanFailure(error.verification)
    ) {
      stable();
      if (canonicalMathJson(environmentKey() ?? null) === canonicalMathJson(environment)) {
        if (input.failureCache.size >= 32) input.failureCache.delete(input.failureCache.keys().next().value!);
        input.failureCache.set(key, { commit, agentId, error });
      }
    }
    throw error;
  });
  stable();
  const record: AgentTeamProofDelivery = {
    schema: 'theorem-os.agent-team-proof-delivery.v1',
    id: '',
    ...identityOf(input.state),
    agentId,
    sourceWorktree: input.worktree,
    seedCommit: input.seedCommit,
    commit,
    sourceDigest: ownedSourceDigest(problem, input.worktree, commit),
    declarations,
    artifacts,
    ...patch,
    ...(input.inferredHelperTypes?.length ? { inferredHelperTypes: input.inferredHelperTypes } : {}),
    ...(input.provenance === undefined ? {} : { provenance: provenanceSchema.parse(input.provenance) }),
  };
  const delivery = { ...record, id: recordId(record) };
  validateDelivery(delivery, input.state);
  retainEvidence(input, input.worktree, artifacts, commit);
  persist(input, 'deliveries', delivery, input.worktree);
  stable();
  return delivery;
}

async function finishAdoption(
  input: IntegrationInput,
  adoption: AgentTeamProofAdoption,
): Promise<AgentTeamProofAdoption> {
  const stable = frozenSource(input, input.worktree, adoption.commit);
  stable();
  if (!sameIdentity(adoption, input.state)) return fail('adoption_identity_changed');
  if (ownedSourceDigest(input.state.problem, input.worktree, adoption.commit) !== adoption.sourceDigest)
    return fail('adoption_source_changed');
  persist(input, 'adoptions', adoption, input.worktree);
  stable();
  return adoption;
}

/** A persisted intent may finish only its exact stopped-writer transition, never an unrelated or later HEAD. */
async function resumeAdoption(
  input: IntegrationInput,
  delivery: AgentTeamProofDelivery,
  adoption: AgentTeamProofAdoption,
): Promise<AgentTeamProofAdoption> {
  const { problem } = input.state,
    head = git(input.worktree, ['rev-parse', 'HEAD']);
  if (head !== adoption.beforeCommit && head !== adoption.commit) return fail('source_changed');
  const stable = frozenSource(input, input.worktree, head);
  stable();
  const parents = git(input.worktree, ['rev-list', '--parents', '-n', '1', adoption.commit]).split(' ');
  if (adoption.commit !== adoption.beforeCommit && (parents.length !== 2 || parents[1] !== adoption.beforeCommit))
    return fail('adoption_source_changed');
  const owned = new Set(problem.ownedFiles.map(file => path.join(problem.projectRelative, file)));
  if (
    git(input.worktree, ['diff', '--name-only', adoption.beforeCommit, adoption.commit])
      .split('\n')
      .filter(Boolean)
      .some(file => !owned.has(file))
  )
    return fail('adoption_source_changed');
  // Reconstruct the authorized patch as well as verifying hashes: a different committed tree cannot become a recovered success.
  await withSolverWorktree(input.worktree, adoption.beforeCommit, async checkout => {
    assertSolverSources(problem, checkout);
    applyTaskChanges(problem, checkout, delivery.changes, [...delivery.imports]);
    if (solverSourceDigest(problem, checkout) !== adoption.sourceDigest) return fail('adoption_source_changed');
  });
  await withSolverWorktree(input.worktree, adoption.commit, async checkout => {
    assertSolverSources(problem, checkout);
    if (ownedSourceDigest(problem, checkout, adoption.commit) !== adoption.sourceDigest)
      return fail('adoption_source_changed');
    if (head !== adoption.commit) {
      // A crash before FF has not adopted anything. Check the saved candidate anew before continuing that transition.
      const packages = path.join(input.worktree, problem.projectRelative, '.lake', 'packages');
      if (fs.existsSync(packages)) bindLeanPackages(path.join(checkout, problem.projectRelative), packages);
      const checkoutStable = frozenSource(input, checkout, adoption.commit);
      await checkTeamDeclarationArtifacts({
        ...input,
        worktree: checkout,
        commit: adoption.commit,
        declarations: delivery.declarations,
        inferredExpectedTypes: new Set(delivery.inferredHelperTypes),
        assertFrozenSource: () => {
          stable();
          checkoutStable();
        },
      });
      stable();
      checkoutStable();
    }
  });
  stable();
  if (head !== adoption.commit) git(input.worktree, ['merge', '--ff-only', '--no-edit', adoption.commit]);
  return finishAdoption(input, adoption);
}

/** Stage and recheck off-line, persist the checked intent, then FF. Retrying the same expectedCommit is idempotent. */
export async function integrateAgentTeamProofDelivery(input: IntegrationInput): Promise<AgentTeamProofAdoption> {
  const delivery = validateDelivery(input.delivery, input.state),
    { problem } = input.state;
  commitHash.parse(input.expectedCommit);
  assertMathCanonicalPath(input.worktree);
  input.signal.throwIfAborted();
  input.assertWriterStopped();
  const pending = readIntent(input, delivery);
  const stable = frozenSource(input, input.worktree, input.expectedCommit);
  if (!pending) stable();
  // New deliveries are independent of the mutable member directory. Legacy evidence
  // already in the target repository remains readable without a new source lookup.
  importEvidenceCommit(input, delivery.commit);
  if (pending) importEvidenceCommit(input, pending.commit);
  return withSolverWorktree(input.worktree, delivery.commit, async frozen => {
    assertSolverSources(problem, frozen);
    const readSource = readDeliverySources(frozen, problem.projectRelative);
    if (ownedSourceDigest(problem, frozen, delivery.commit, readSource) !== delivery.sourceDigest)
      return fail('delivery_source_changed');
    const patch = deliveryPatch(
      problem,
      frozen,
      delivery.seedCommit,
      delivery.commit,
      delivery.declarations,
      readSource,
    );
    if (canonicalMathJson(patch) !== canonicalMathJson({ changes: delivery.changes, imports: delivery.imports }))
      return fail('delivery_patch_changed');
    if (pending) return resumeAdoption(input, delivery, pending);
    return withSolverWorktree(input.worktree, input.expectedCommit, async checkout => {
      const packages = path.join(input.worktree, problem.projectRelative, '.lake', 'packages');
      if (fs.existsSync(packages)) bindLeanPackages(path.join(checkout, problem.projectRelative), packages);
      try {
        applyTaskChanges(problem, checkout, patch.changes, patch.imports);
      } catch (error) {
        if (!(error instanceof TaskIntegrationMissingDeclarationError)) throw error;
        const { name, file } = error.declaration;
        const seed = readSource(delivery.seedCommit, file),
          keys = leanDeclarationKeys(seed);
        const declaration = inspectScopedLeanDeclarations(seed).find(item => keys.get(item.startOffset) === name);
        if (error.role === 'anchor' && !declaration) throw error;
        const required = error.role === 'anchor' ? `the declaration anchor ${name}` : name;
        throw new MissingAdoptionDependencyError(
          `${error.message}\nThis patch requires ${required} (${file}) at the delivery's seed revision ${delivery.seedCommit}. ` +
            'Adopt a checked delivery containing that previous declaration, then retry.',
          declaration ? [{ file, name: declaration.qualifiedName }] : [],
          error,
        );
      }
      const commit = commitSolverSources(problem, checkout),
        checkoutStable = frozenSource(input, checkout, commit);
      const assertAdoptionSources = () => {
        stable();
        checkoutStable();
      };
      const artifacts = await checkTeamDeclarationArtifacts({
        ...input,
        worktree: checkout,
        commit,
        declarations: delivery.declarations,
        inferredExpectedTypes: new Set(delivery.inferredHelperTypes),
        assertFrozenSource: assertAdoptionSources,
      }).catch(error => {
        throw (
          missingAdoptionDependency(
            error,
            delivery,
            problem,
            readSource,
            readDeliverySources(checkout, problem.projectRelative),
            commit,
          ) ?? error
        );
      });
      assertAdoptionSources();
      const record: AgentTeamProofAdoption = {
        schema: 'theorem-os.agent-team-proof-adoption.v1',
        id: '',
        ...identityOf(input.state),
        deliveryId: delivery.id,
        beforeCommit: input.expectedCommit,
        commit,
        sourceDigest: ownedSourceDigest(problem, checkout, commit),
        artifacts,
      };
      const adoption = { ...record, id: recordId(record) };
      retainEvidence(input, input.worktree, artifacts, commit);
      persist(
        input,
        'adoption-intents',
        {
          schema: 'theorem-os.agent-team-proof-adoption-intent.v1',
          id: intentId(input, delivery),
          ...identityOf(input.state),
          worktree: input.worktree,
          adoption,
        },
        input.worktree,
      );
      // This is checked adoption evidence, not whole-problem acceptance. Journals stay with the primary.
      assertAdoptionSources();
      git(input.worktree, ['merge', '--ff-only', '--no-edit', commit]);
      return finishAdoption(input, adoption);
    });
  });
}
