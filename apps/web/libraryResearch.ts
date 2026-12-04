import fs from 'node:fs';
import path from 'node:path';
import { mathDigest, readMathJson, readMathText, writeMathJsonDurable } from '../../src/math/mathRuntimeIo';
import { assertMathCanonicalPath, isMathPathWithin } from '../../src/math/paths';
import { assertAgentTeamProcessesStopped } from '../../src/solver/agentTeam';
import { readSolverRunState, type SolverRunState } from '../../src/solver/archive';
import {
  MAX_CONTINUATION_ATTACHMENT_BYTES,
  MAX_CONTINUATION_ATTACHMENTS,
  MAX_CONTINUATION_TOTAL_BYTES,
  readContinuationInput,
  type ContinuationAttachmentKind,
} from '../../src/solver/continuationInput';
import { requestedLibraryPack, type LibraryAccess, type LibraryRequest } from '../../src/solver/libraryAccess';
import type { LibrarySelection } from '../../src/solver/libraryCatalog';
import { nativeApprovalPlanBrief, planApprovalStatus } from '../../src/solver/planApproval';
import { git, readSolverProblem } from '../../src/solver/problem';
import { aggregateUsage, buildTokenBudget } from '../../src/solver/usageBudget';
import { prepareWebProblem } from './formalizationSeed';
import { summarizeWebLibraryUsage } from './libraryUsage';
import type { WorkerInput } from './shared';

type Seed = ReturnType<typeof prepareWebProblem>;
type Limits = { maxTurns: number; maxRunSeconds: number; maxTotalTokens: number };
export type WebLibraryRound = {
  round: number;
  seed: Seed;
  output: string;
  continuationFile?: string;
  limits: Limits;
  planApproval?: boolean;
  libraryCatalog?: LibraryAccess;
  previousSolverRunId?: string;
  requestedNames?: string[];
};
type Material = {
  kind: ContinuationAttachmentKind;
  text: string;
  provenance: { source?: string; evidence: 'unverified' | 'recorded-not-replayed'; runId?: string; commit?: string };
};
type Attachment = Material & { sha256: string; bytes: number };

function packResearch(materials: Attachment[]): Attachment[] {
  if (materials.length <= MAX_CONTINUATION_ATTACHMENTS) return materials;
  const grouped: Attachment[] = [];
  for (const kind of new Set(materials.map(item => item.kind))) {
    let parts: string[] = [];
    let bytes = 0;
    let first: Attachment | undefined;
    const flush = () => {
      if (parts.length === 1) grouped.push(first!);
      else if (parts.length > 1) {
        const text = parts.join('');
        grouped.push({
          kind,
          text,
          bytes,
          sha256: mathDigest(text),
          provenance: {
            evidence: 'unverified',
            source:
              'Saved library research archive; each entry retains its own provenance and original content digest.',
          },
        });
      }
      parts = [];
      bytes = 0;
      first = undefined;
    };
    for (const item of materials.filter(item => item.kind === kind)) {
      const header = `\n--- Saved material ${item.sha256} ---\nProvenance: ${JSON.stringify(item.provenance)}\n`;
      const partBytes = Buffer.byteLength(header) + item.bytes + 1;
      if (bytes + partBytes > MAX_CONTINUATION_ATTACHMENT_BYTES) flush();
      if (partBytes > MAX_CONTINUATION_ATTACHMENT_BYTES) {
        grouped.push(item);
        continue;
      }
      first ??= item;
      parts.push(header + item.text + '\n');
      bytes += partBytes;
    }
    flush();
  }
  if (
    grouped.length <= MAX_CONTINUATION_ATTACHMENTS &&
    grouped.reduce((total, item) => total + item.bytes, 0) <= MAX_CONTINUATION_TOTAL_BYTES
  )
    return grouped;
  // The initial continuation already fits on its own and precedes collected material.
  return materials.slice(0, MAX_CONTINUATION_ATTACHMENTS);
}

/** Library changes create new receipts. Prior proof work is carried only as advisory reading material. */
function writeResearchContinuation(directory: string, seed: Seed, materials: Attachment[]) {
  if (!materials.length) return;
  const attachments = packResearch(materials).map(({ text, ...item }, index) => {
    const file = `research-${index}.txt`;
    fs.writeFileSync(path.join(directory, file), text, { mode: 0o600, flag: 'wx' });
    return { id: `research-${index}`, path: file, ...item };
  });
  const file = path.join(directory, 'continuation-input.json');
  const identity = {
    taskDigest: mathDigest(readMathText(seed.taskFile)),
    problemReceiptDigest: readSolverProblem(seed.workspaceRoot, seed.activeProblemPath).receiptDigest,
  };
  writeMathJsonDurable(file, { schema: 'theorem-os.continuation-input.v1', ...identity, attachments });
  // Apply the same attachment limits and byte checks as the next solver before publishing the transition.
  readContinuationInput(file, identity);
  return file;
}

function readAdvisoryFile(file: string, maxBytes: number, optional = false) {
  assertMathCanonicalPath(file);
  try {
    return readMathText(file, maxBytes);
  } catch (error) {
    if (
      error instanceof Error &&
      (error.message === 'math_runtime_file_too_large' ||
        (optional && (error as NodeJS.ErrnoException).code === 'ENOENT'))
    )
      return;
    throw error;
  }
}

function roundParticipants(state: SolverRunState) {
  const nativeTeam = state.agentTeam?.transport === 'native-agent-control' ? state.agentTeam : undefined;
  const workers = nativeTeam?.workers ?? state.workers ?? [];
  return {
    native: Boolean(nativeTeam),
    trees: [...new Set([state.worktree, ...workers.map(worker => worker.worktree)])],
    usageRecords: nativeTeam || !workers.length ? [state, ...workers] : workers,
  };
}

function collectResearch(
  state: SolverRunState,
  directory: string,
  participants: ReturnType<typeof roundParticipants>,
  remember: (item: Material) => void,
) {
  if (participants.native) assertAgentTeamProcessesStopped(state);
  const files = state.problem.ownedFiles.filter(file => !state.problem.frozenFiles?.[file]);
  for (const [index, tree] of participants.trees.entries()) {
    if (!isMathPathWithin(directory, tree)) throw new Error('math_library_request_worktree_outside_run');
    assertMathCanonicalPath(tree);
    const member = participants.native && tree !== state.worktree;
    // A native spawn can be recorded before the host creates its worktree.
    if (member && !fs.existsSync(tree)) continue;
    const commit = git(tree, ['rev-parse', 'HEAD']);
    const provenance: Material['provenance'] = {
      source: `Library continuation, worker ${index}; saved draft, not proof evidence`,
      evidence: 'recorded-not-replayed',
      runId: state.runId,
      commit,
    };
    // Writers have all stopped. Keep saved drafts as well as committed work, without copying frozen library modules.
    for (const file of files) {
      const full = path.join(tree, state.problem.projectRelative, file);
      const header = `-- Saved file: ${file}\n`;
      const text = readAdvisoryFile(full, MAX_CONTINUATION_ATTACHMENT_BYTES - Buffer.byteLength(header), member);
      if (text !== undefined) remember({ kind: 'proof-source', text: header + text, provenance });
    }
    const notes = readAdvisoryFile(path.join(tree, 'RESEARCH.md'), MAX_CONTINUATION_ATTACHMENT_BYTES, true);
    if (notes) remember({ kind: 'research-notes', text: notes, provenance });
  }
}

/** Supervise child runs with one total budget and the exact original problem across all library installations. */
export async function runWebLibraryResearch(options: {
  directory: string;
  request: WorkerInput;
  seed: Seed;
  output: string;
  continuationFile?: string;
  libraryCatalog?: LibraryAccess;
  run(round: WebLibraryRound): Promise<void>;
}) {
  const allowance: Limits = {
    maxTurns: options.request.input.maxTurns,
    maxRunSeconds: options.request.input.maxRunSeconds,
    maxTotalTokens: options.request.input.maxTotalTokens ?? 0,
  };
  let current: WebLibraryRound = {
    round: 0,
    seed: options.seed,
    output: options.output,
    continuationFile: options.continuationFile,
    limits: allowance,
    libraryCatalog: options.libraryCatalog,
    planApproval: options.request.input.planApproval,
  };
  const materials: Attachment[] = [];
  if (options.continuationFile) {
    const input = readContinuationInput(options.continuationFile, {
      taskDigest: mathDigest(readMathText(options.seed.taskFile)),
      problemReceiptDigest: readSolverProblem(options.seed.workspaceRoot, options.seed.activeProblemPath).receiptDigest,
    });
    for (const { sha256, bytes, kind, provenance } of input.manifest.attachments)
      materials.push({ sha256, bytes, kind, provenance, text: input.contents.get(sha256)! });
  }
  const materialDigests = new Set(materials.map(item => item.sha256));
  let remainingBytes = MAX_CONTINUATION_TOTAL_BYTES - materials.reduce((total, item) => total + item.bytes, 0);
  const remember = (item: Material) => {
    const bytes = Buffer.byteLength(item.text);
    if (bytes > remainingBytes || bytes > MAX_CONTINUATION_ATTACHMENT_BYTES) return;
    const sha256 = mathDigest(item.text);
    if (materialDigests.has(sha256)) return;
    materialDigests.add(sha256);
    remainingBytes -= bytes;
    materials.push({ ...item, sha256, bytes });
  };
  let turns = 0,
    solveWallMs = 0,
    solveExecutionMs = 0;
  const records: ReturnType<typeof roundParticipants>['usageRecords'][number][] = [];
  const rounds: {
    round: number;
    runId?: string;
    problemReceiptDigest: string;
    previousSolverRunId?: string;
    status: unknown;
    turns: number;
    solveWallMs: number;
    requestedNames?: string[];
    installedModules: string[];
    libraryRequest?: LibraryRequest;
    librarySelection?: LibrarySelection;
  }[] = [];
  for (;;) {
    await options.run(current);
    const raw = readMathJson(current.output) as Record<string, unknown>;
    const problem = readSolverProblem(current.seed.workspaceRoot, current.seed.activeProblemPath);
    const stateFile = `${current.output}.runtime/state.json`;
    const state = fs.existsSync(stateFile) ? readSolverRunState(stateFile) : undefined;
    if (state && (state.runId !== raw.runId || state.problem.receiptDigest !== problem.receiptDigest))
      throw new Error('math_library_request_run_identity_changed');
    const usedTurns =
      typeof raw.turns === 'number' && Number.isSafeInteger(raw.turns) && raw.turns >= 0
        ? raw.turns
        : (state?.turns ?? 0);
    const usedMs =
      typeof raw.solveWallMs === 'number' && Number.isSafeInteger(raw.solveWallMs) && raw.solveWallMs >= 0
        ? raw.solveWallMs
        : state?.solveStartedAt && state.solveFinishedAt
          ? state.solveFinishedAt - state.solveStartedAt
          : 0;
    const executedMs =
      typeof raw.solveExecutionMs === 'number' &&
      Number.isSafeInteger(raw.solveExecutionMs) &&
      raw.solveExecutionMs >= 0
        ? raw.solveExecutionMs
        : Math.max(0, usedMs - (state?.solveWaitingMs ?? 0));
    turns += usedTurns;
    solveWallMs += usedMs;
    solveExecutionMs += executedMs;
    const participants = state && roundParticipants(state);
    if (participants) records.push(...participants.usageRecords);
    rounds.push({
      round: current.round,
      runId: state?.runId,
      problemReceiptDigest: problem.receiptDigest,
      previousSolverRunId: current.previousSolverRunId,
      status: raw.status,
      turns: usedTurns,
      solveWallMs: usedMs,
      requestedNames: current.requestedNames,
      installedModules: Object.keys(problem.frozenFiles ?? {}).sort(),
    });
    const tokenBudget = buildTokenBudget(allowance.maxTotalTokens, records);
    const finish = (result = raw) => {
      const report: Record<string, unknown> = {
        ...result,
        turns,
        solveWallMs,
        solveExecutionMs,
        solveWaitingMs: solveWallMs - solveExecutionMs,
        ...(state ? { usage: aggregateUsage(records), tokenBudget } : {}),
        ...(options.libraryCatalog
          ? { libraryUsage: summarizeWebLibraryUsage(problem, options.libraryCatalog, result, current.round) }
          : {}),
        libraryResearch: { schema: 'theorem-os.library-research.v1', rounds },
      };
      writeMathJsonDurable(path.join(options.directory, 'library-research.json'), report);
      return { seed: current.seed, output: current.output, raw: report };
    };
    if (raw.status !== 'library_requested') return finish();
    if (!options.libraryCatalog || !state || !participants || !state.solveStartedAt || !state.solveFinishedAt)
      throw new Error('math_library_request_run_incomplete');
    const value = raw.libraryRequest as { request?: unknown; worktree?: unknown } | undefined;
    if (
      !value ||
      typeof value.worktree !== 'string' ||
      !participants.trees.includes(value.worktree) ||
      !isMathPathWithin(options.directory, value.worktree)
    )
      throw new Error('math_library_request_worker_changed');
    const initialNativeApproval = options.request.input.nativeTeamCapacity && current.planApproval;
    if (initialNativeApproval) {
      const approved = state.cooperation?.planApproval;
      if (
        planApprovalStatus(state) !== 'approved' ||
        !approved?.approvedId ||
        !approved.approvedVersion ||
        approved.approvedVersion !== state.cooperation?.planVersion
      )
        throw new Error('math_library_request_plan_not_approved');
      const text =
        `This route was approved before proof work began. Continue the research with the installed library.\n` +
        nativeApprovalPlanBrief(state.cooperation.tasks);
      remember({
        kind: 'research-notes',
        text,
        provenance: {
          source: `Approved initial route, version ${approved.approvedVersion}`,
          evidence: 'recorded-not-replayed',
          runId: state.runId,
        },
      });
    }
    const next = requestedLibraryPack(problem, value.request, options.libraryCatalog, value.worktree);
    Object.assign(rounds.at(-1)!, { libraryRequest: next.request, librarySelection: next.selection });
    const limits: Limits = {
      maxTurns: allowance.maxTurns ? Math.max(0, allowance.maxTurns - turns) : 0,
      maxRunSeconds: allowance.maxRunSeconds
        ? Math.max(0, Math.floor(allowance.maxRunSeconds - solveExecutionMs / 1000))
        : 0,
      maxTotalTokens: allowance.maxTotalTokens
        ? Math.max(0, allowance.maxTotalTokens - (tokenBudget.reportedTotalTokens ?? 0))
        : 0,
    };
    // Zero means unlimited to runSolver. Never pass an exhausted finite allowance as zero.
    const reason =
      allowance.maxTurns && !limits.maxTurns
        ? 'math_turn_limit_reached'
        : allowance.maxRunSeconds && !limits.maxRunSeconds
          ? 'math_run_stopped'
          : tokenBudget.reason;
    if (reason) return finish({ ...raw, status: 'limit_reached', run_outcome: 'limit_reached', reason });
    collectResearch(state, options.directory, participants, remember);
    const round = current.round + 1,
      directory = path.join(options.directory, 'rounds', String(round));
    fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
    const seed = prepareWebProblem(directory, options.request, { libraryPack: next.pack });
    const original = readSolverProblem(options.seed.workspaceRoot, options.seed.activeProblemPath);
    const continued = readSolverProblem(seed.workspaceRoot, seed.activeProblemPath);
    if (
      continued.contract.formalStatement !== original.contract.formalStatement ||
      continued.contract.informalStatement !== original.contract.informalStatement ||
      readMathText(seed.taskFile) !== readMathText(options.seed.taskFile)
    )
      throw new Error('math_library_request_original_changed');
    const continuationFile = writeResearchContinuation(directory, seed, materials);
    writeMathJsonDurable(path.join(options.directory, 'library-research.json'), {
      schema: 'theorem-os.library-research.v1',
      rounds,
      turns,
      solveWallMs,
      solveExecutionMs,
      tokenBudget,
      pending: {
        round,
        previousSolverRunId: state.runId,
        problemReceiptDigest: continued.receiptDigest,
        selection: next.selection,
        request: next.request,
      },
    });
    current = {
      round,
      seed,
      output: path.join(directory, 'result.json'),
      limits,
      continuationFile,
      libraryCatalog: options.libraryCatalog,
      previousSolverRunId: state.runId,
      requestedNames: next.request.names,
      planApproval: initialNativeApproval ? false : current.planApproval,
    };
  }
}
