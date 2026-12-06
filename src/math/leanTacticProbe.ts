import fs from 'node:fs';
import path from 'node:path';
import { assertSolverProjectSources, type SolverSourceConstraints } from '../solver/problem';
import { mathConstructionHeader, assertMathConstructionSources } from './mathConstructionSources';
import { inspectLeanProjectionDeclarations } from './leanSource';
import {
  isSimpleLeanName,
  leanNameWithoutRoot,
  maskLeanCommentsAndStrings,
  MAX_LEAN_EXPECTED_TYPE_BYTES,
} from './leanSyntax';
import { limitMathOutput } from './mathProcess';
import { resolveMathematicsRuntimeEnvironment } from './mathRuntimeEnvironment';
import { readMathText } from './mathRuntimeIo';
import { scheduleMathTimeout } from './mathTimers';
import { openPantographSession, PANTOGRAPH_MANIFEST_ENV, readPantographBackend } from './pantographSession';
import { assertMathCanonicalPath, repositoryRelativePath } from './paths';

const suggestions = ['simp', 'rfl', 'omega', 'decide', 'aesop', 'linarith', 'ring', 'exact?', 'apply?', 'grind'];
const maxBranches = 32;
const maxSteps = 32;
const maxTacticBytes = 12_000;
// Keep proof scripts intact. The separate display budget below applies to backend diagnostics.
const maxProofBytes = 32_000;
const forbidden =
  /(?<![\p{L}\p{M}\p{N}_'])(sorry|sorryAx|admit|native_decide|axiom|unsafe|implemented_by|extern|trustCompiler|ofReduceBool|ofReduceNat|skipKernelTC|addDecl|addAndCompile|run_cmd|run_elab|run_meta|run_tac|by_elab)(?![\p{L}\p{M}\p{N}_'])|#eval\b|\+\s*native\b/u;

export type LeanTacticProbeInput = {
  projectRoot: string;
  file: string;
  declaration?: string;
  goal?: string;
  context?: string;
  branches?: { name?: string; tactics: string[] }[];
  suggest?: boolean;
  timeoutMs?: number;
  signal?: AbortSignal;
  env?: NodeJS.ProcessEnv;
};

type ProbeError = { code: string; message: string; recovery?: string };
type ProbeStep = { tactic?: string; remainingGoals?: string[]; messages?: string[]; error?: string };
type ProbeBranch = {
  name?: string;
  classification: 'closed' | 'progressed' | 'failed' | 'rejected' | 'timeout' | 'cancelled';
  steps: ProbeStep[];
  proofScript?: string;
  error?: string;
};
export type LeanTacticProbeResult = {
  advisory: true;
  classification:
    'closed' | 'progressed' | 'failed' | 'timeout' | 'cancelled' | 'usage' | 'source' | 'backend-unavailable' | 'error';
  initialGoals?: string[];
  branches: ProbeBranch[];
  error?: ProbeError;
  truncated?: true;
};

const bytes = (value: string) => Buffer.byteLength(value);
const asRecord = (value: unknown) =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : undefined;
const text = (value: unknown) => (typeof value === 'string' ? value : undefined);
const pretty = (value: unknown) => text(asRecord(value)?.pp) ?? text(value);
const errorMessage = (error: unknown) => (error instanceof Error ? error.message : String(error));
const stateId = (value: unknown): value is number =>
  typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
const proofScript = (tactics: readonly string[]) =>
  'by\n' +
  tactics
    .map(tactic =>
      tactic
        .split('\n')
        .map(line => '  ' + line)
        .join('\n'),
    )
    .join('\n');

function branchesFor(input: LeanTacticProbeInput) {
  const explicit = input.branches ?? [];
  if (
    !Array.isArray(explicit) ||
    explicit.length > maxBranches ||
    explicit.some(
      branch =>
        !branch ||
        (branch.name !== undefined && (typeof branch.name !== 'string' || bytes(branch.name) > 128)) ||
        !Array.isArray(branch.tactics) ||
        !branch.tactics.length ||
        branch.tactics.length > maxSteps ||
        branch.tactics.some(tactic => typeof tactic !== 'string' || !tactic.trim() || bytes(tactic) > maxTacticBytes),
    )
  )
    throw new Error('Use at most 32 branches, with 1–32 nonempty tactics of at most 12000 bytes each per branch.');
  const branches = explicit.map(branch => ({
    name: branch.name,
    tactics: branch.tactics.map(tactic => tactic.trim()),
  }));
  if (input.suggest) {
    const singles = new Set(branches.filter(branch => branch.tactics.length === 1).map(branch => branch.tactics[0]));
    for (const tactic of suggestions)
      if (branches.length < maxBranches && !singles.has(tactic)) branches.push({ name: tactic, tactics: [tactic] });
  }
  if (!branches.length) throw new Error('Supply at least one tactic branch or use --suggest.');
  const scripts = branches.map(branch => [branch.name, proofScript(branch.tactics)]);
  if (bytes(JSON.stringify(scripts)) > maxProofBytes)
    throw new Error('The combined tactic scripts and branch names exceed the 32000 byte limit.');
  return branches;
}

function readSource(input: LeanTacticProbeInput) {
  const project = fs.realpathSync(input.projectRoot);
  if (!repositoryRelativePath(input.file) || !input.file.endsWith('.lean'))
    throw new Error('--file must be a project-relative .lean path without traversal segments.');
  const file = path.join(project, input.file);
  assertMathCanonicalPath(file);
  const constraints = path.join(project, '.lake/source-constraints.json');
  assertMathCanonicalPath(constraints);
  if (fs.existsSync(constraints))
    assertSolverProjectSources(JSON.parse(readMathText(constraints, 4_000_000)) as SolverSourceConstraints, project);
  const source = readMathText(file, 4_000_000);
  assertMathConstructionSources(project, [input.file]);
  return { project, source };
}

// The source index starts at the declaration keyword. Detach modifiers and
// attributes that belong to the omitted declaration, including multiline attributes.
function beforeDeclaration(source: string, start: number) {
  const prefix = source.slice(0, start);
  const clean = maskLeanCommentsAndStrings(prefix);
  const trailing = clean.match(
    /(?:^|\n)[ \t]*(?:@\[(?:[^\[\]]|\[[^\[\]]*\])*\]\s*|(?:private|protected|public|noncomputable|unsafe|partial|nonrec|meta|local|scoped)\s+)+$/u,
  );
  return prefix.slice(0, trailing?.index ?? clean.trimEnd().length);
}

function targetFor(input: LeanTacticProbeInput, source: string) {
  const targetName = input.declaration ?? input.context;
  if (!targetName) {
    const { directivesEnd, imports } = mathConstructionHeader(source);
    return { prefix: source.slice(0, imports.at(-1)?.end ?? directivesEnd), start: { expr: input.goal } };
  }
  const declarations = inspectLeanProjectionDeclarations(source);
  const requested = leanNameWithoutRoot(targetName);
  const target =
    declarations.find(region => region.qualifiedName === requested) ??
    (targetName === requested ? declarations.find(region => region.name === targetName) : undefined);
  if (!target) throw new Error(`Lean declaration was not found: ${targetName}`);

  let prefix = beforeDeclaration(source, target.startOffset);
  for (const region of declarations.slice(0, declarations.indexOf(target)).reverse()) {
    if (
      region.endOffset <= target.startOffset &&
      /^(?:theorem|lemma)\b/u.test(source.slice(region.startOffset, region.bodyOffset)) &&
      source.slice(region.bodyOffset - 2, region.bodyOffset) === ':='
    )
      prefix = prefix.slice(0, region.bodyOffset) + ' by sorry\n' + prefix.slice(region.endOffset);
  }
  // Preserve a final command-local open or option at the probe point.
  const scoped = maskLeanCommentsAndStrings(prefix).match(/(?:^|\n)[ \t]*(?:open|set_option)\b[^\n]*[ \t]+\bin\s*$/u);
  if (scoped) prefix = prefix.slice(0, scoped.index! + scoped[0].lastIndexOf('in')) + '\n';
  if (!input.declaration) return { prefix, start: { expr: input.goal } };

  // Elaborate exactly the original signature to let Lean bind section variables,
  // implicit arguments and universe parameters. Give the type carrier a separate
  // name so it cannot stand in for the original declaration in the probe.
  const signatureEnd = target.bodyOffset - (source.slice(target.bodyOffset - 2, target.bodyOffset) === ':=' ? 2 : 0);
  const signature = source.slice(target.parametersOffset, signatureEnd).trimEnd();
  if (!signature.trim()) throw new Error('The declaration needs an explicit type. Use --goal with its type instead.');
  // Lean's lemma search skips internal names. In module files the carrier
  // needs explicit public visibility so copyFrom can look it up by name.
  let carrier = '_theoremosTacticProbeTarget';
  while (source.includes(carrier)) carrier += '_';
  const visibility = /^module(?:\s|$)/u.test(maskLeanCommentsAndStrings(prefix).trimStart()) ? 'public ' : '';
  return {
    prefix: `${prefix}\n${visibility}noncomputable def _root_.${carrier}${signature} := by sorry\n`,
    start: { copyFrom: carrier },
    carrier,
  };
}

function formatGoal(value: unknown) {
  const goal = asRecord(value);
  if (!goal) return pretty(value) ?? '(goal unavailable)';
  // Each field comes from the pinned protocol's pretty-printed expressions.
  const context = (Array.isArray(goal.vars) ? goal.vars.slice(0, 24) : []).flatMap(value => {
    const variable = asRecord(value);
    const name = text(variable?.userName);
    const type = pretty(variable?.type);
    if (!name || !type) return [];
    const assignment = pretty(variable?.value);
    return [
      `${limitMathOutput(name, 160, 'head')} : ${limitMathOutput(type, 800, 'head')}${assignment ? ' := ' + limitMathOutput(assignment, 400, 'head') : ''}`,
    ];
  });
  return [...context, `⊢ ${pretty(goal.target) ?? '(target unavailable)'}`].join('\n');
}

const info = (value: unknown) => {
  const message = asRecord(value);
  return text(message?.data) ?? text(message?.message) ?? text(value);
};

/** Run independent, advisory tactic branches against one immutable Pantograph root. */
export async function runLeanTacticProbe(input: LeanTacticProbeInput): Promise<LeanTacticProbeResult> {
  const result: LeanTacticProbeResult = { advisory: true, classification: 'failed', branches: [] };
  let displayBytes = 24_000;
  const fail = (classification: LeanTacticProbeResult['classification'], error: ProbeError) =>
    Object.assign(result, {
      classification,
      error: { ...error, message: limitMathOutput(error.message, 2000, 'head') },
    });
  const display = (value: string, cap: number) => {
    let rendered = limitMathOutput(value, cap, 'head');
    if (bytes(JSON.stringify(rendered)) > displayBytes)
      rendered = limitMathOutput(rendered, Math.max(0, Math.floor((displayBytes - 2) / 6)), 'head');
    if (rendered !== value) result.truncated = true;
    if (rendered) displayBytes -= bytes(JSON.stringify(rendered));
    return rendered || undefined;
  };
  const goals = (values: unknown[]) => {
    if (values.length > 12) result.truncated = true;
    return values.slice(0, 12).flatMap(value => {
      const rendered = display(formatGoal(value), 1800);
      return rendered ? [rendered] : [];
    });
  };

  const timeoutMs = input.timeoutMs ?? 30_000;
  let branches;
  try {
    if (
      !Number.isSafeInteger(timeoutMs) ||
      timeoutMs < 1 ||
      timeoutMs > 300_000 ||
      (input.declaration === undefined) === (input.goal === undefined) ||
      (input.context !== undefined && input.goal === undefined) ||
      [input.declaration, input.context].some(
        name => name !== undefined && (!isSimpleLeanName(name) || bytes(name) > 1000),
      ) ||
      (input.goal !== undefined && (!input.goal.trim() || bytes(input.goal) > MAX_LEAN_EXPECTED_TYPE_BYTES))
    )
      throw new Error(
        'Supply --declaration NAME or --goal TYPE with optional --context NAME, and a timeout up to 300 seconds.',
      );
    branches = branchesFor(input);
  } catch (error) {
    return fail('usage', { code: 'lean_tactic_probe_usage', message: errorMessage(error) });
  }

  const deadlineAt = Date.now() + timeoutMs;
  const monotonicDeadline = performance.now() + timeoutMs;
  const timer = new AbortController();
  const signal = input.signal ? AbortSignal.any([input.signal, timer.signal]) : timer.signal;
  const cancelTimer = scheduleMathTimeout(() => timer.abort(new Error('proof_search_deadline')), timeoutMs);
  const guard = () => {
    if (performance.now() >= monotonicDeadline) timer.abort(new Error('proof_search_deadline'));
    signal.throwIfAborted();
  };
  const interruption = (error: unknown) =>
    input.signal?.aborted
      ? 'cancelled'
      : timer.signal.aborted ||
          performance.now() >= monotonicDeadline ||
          errorMessage(error) === 'proof_search_deadline'
        ? 'timeout'
        : undefined;
  let session: Awaited<ReturnType<typeof openPantographSession>> | undefined;
  let stage: 'source' | 'backend' | 'prefix' | 'goal' | 'tactic' = 'source';
  let current: ProbeBranch | undefined;
  try {
    guard();
    const { project, source } = readSource(input);
    stage = 'backend';
    const env = resolveMathematicsRuntimeEnvironment(input.env ?? process.env);
    const backend = readPantographBackend(env);
    if (!backend)
      return fail('backend-unavailable', {
        code: 'pantograph_backend_unavailable',
        message: 'Pantograph is not configured for this environment.',
        recovery: `Use check-lean, or run in an isolated worker with a verified ${PANTOGRAPH_MANIFEST_ENV}.`,
      });
    stage = 'source';
    const target = targetFor(input, source);
    if (input.goal !== undefined && forbidden.test(maskLeanCommentsAndStrings(input.goal)))
      throw new Error('The goal type contains a forbidden Lean construct.');
    stage = 'backend';
    guard();
    session = await openPantographSession({ project, backend, env, signal, deadlineAt });
    await session.request('options.set', {
      printJsonPretty: false,
      automaticMode: true,
      noRepeat: false,
      ...(target.carrier && { printExprAST: true }),
    });
    stage = 'prefix';
    const frontend = await session.request('frontend.process', {
      file: target.prefix,
      readHeader: true,
      inheritEnv: true,
      newConstants: false,
    });
    if (!Array.isArray(frontend.units)) throw new Error('Pantograph returned an invalid prefix response.');
    for (const unit of frontend.units) {
      const messages = asRecord(unit)?.messages;
      if (!Array.isArray(messages)) throw new Error('Pantograph returned an invalid compilation unit.');
      const error = messages.find(message => asRecord(message)?.severity === 'error');
      if (error) throw new Error(info(error) ?? 'Lean could not elaborate the file prefix.');
    }

    stage = 'goal';
    guard();
    const initial = await session.request('goal.start', target.start);
    if (!stateId(initial.stateId)) throw new Error('Pantograph did not return a root state ID.');
    const rootStateId = initial.stateId;
    const print = (stateId: number) => session!.request('goal.print', { stateId, rootExpr: true, goals: true });
    const root = Array.isArray(initial.goals) ? initial : await print(rootStateId);
    if (!Array.isArray(root.goals) || !root.goals.length) throw new Error('Pantograph did not return an initial goal.');
    result.initialGoals = goals(root.goals);

    stage = 'tactic';
    for (const branch of branches) {
      guard();
      current = { name: branch.name, classification: 'failed', steps: [] };
      result.branches.push(current);
      const illegal = branch.tactics.map(tactic => forbidden.exec(maskLeanCommentsAndStrings(tactic))).find(Boolean);
      if (illegal) {
        current.classification = 'rejected';
        current.error = `Forbidden Lean construct: ${illegal[0]}`;
        continue;
      }
      let id = rootStateId;
      const executed: string[] = [];
      for (const tactic of branch.tactics) {
        guard();
        const step: ProbeStep = {};
        // Include the JSON keys and separators in the detail budget.
        if (displayBytes >= 80) {
          displayBytes -= 80;
          step.tactic = display(tactic, 600);
          current.steps.push(step);
        } else {
          displayBytes = 0;
          result.truncated = true;
        }
        let response;
        try {
          response = await session.request('goal.tactic', { stateId: id, goalId: 0, tactic });
        } catch (error) {
          if (!errorMessage(error).startsWith('proof_search_backend_error: ') || interruption(error)) throw error;
          step.error = display(errorMessage(error), 1600);
          current.classification = 'failed';
          break;
        }
        const messages = Array.isArray(response.messages) ? response.messages : [];
        if (messages.length > 8) result.truncated = true;
        step.messages = messages.slice(0, 8).flatMap(message => {
          const rendered = display(info(message) ?? '', 1600);
          return rendered ? [rendered] : [];
        });
        if (response.hasSorry === true || response.hasUnsafe === true) {
          current.classification = 'rejected';
          current.error = 'Pantograph reported sorry or unsafe code in the tactic result.';
          break;
        }
        const tacticError =
          text(response.parseError) ?? info(messages.find(message => asRecord(message)?.severity === 'error'));
        if (!stateId(response.nextStateId) || tacticError) {
          step.error = display(tacticError ?? 'Lean did not produce a new goal state.', 1600);
          current.classification = 'failed';
          break;
        }
        id = response.nextStateId;
        executed.push(tactic);
        const view = Array.isArray(response.goals) ? response : await print(id);
        if (!Array.isArray(view.goals)) throw new Error('Pantograph did not return remaining goals.');
        step.remainingGoals = goals(view.goals);
        if (view.rootHasSorry === true || view.rootHasUnsafe === true) {
          current.classification = 'rejected';
          current.error = 'Pantograph reported sorry or unsafe code in the proof.';
          break;
        }
        if (view.goals.length > 0) {
          current.classification = 'progressed';
          continue;
        }

        const closed = view === response ? await print(id) : view;
        const referencesCarrier = target.carrier
          ? (text(asRecord(closed.root)?.sexp) ?? pretty(closed.root))?.includes(target.carrier)
          : false;
        if (
          !Array.isArray(closed.goals) ||
          closed.goals.length !== 0 ||
          closed.root == null ||
          closed.rootHasSorry !== false ||
          closed.rootHasUnsafe !== false ||
          closed.rootHasMVar !== false ||
          referencesCarrier
        ) {
          current.classification = 'rejected';
          current.error = referencesCarrier
            ? 'The proof depends on the temporary declaration used to obtain the goal type.'
            : 'Pantograph could not confirm a complete root proof free of sorry, unsafe code, and metavariables.';
        } else {
          current.classification = 'closed';
          current.proofScript = proofScript(executed);
        }
        break;
      }
      current = undefined;
    }
    result.classification = result.branches.some(branch => branch.classification === 'closed')
      ? 'closed'
      : result.branches.some(branch => branch.classification === 'progressed')
        ? 'progressed'
        : 'failed';
    return result;
  } catch (error) {
    const stopped = interruption(error);
    if (stopped) {
      if (current) current.classification = stopped;
      return fail(stopped, {
        code: `lean_tactic_probe_${stopped}`,
        message: stopped === 'timeout' ? 'The tactic probe reached its deadline.' : 'The tactic probe was cancelled.',
      });
    }
    if (current) current.classification = 'failed';
    return fail(stage === 'source' ? 'source' : 'error', {
      code: `lean_tactic_probe_${stage}_failed`,
      message: errorMessage(error),
    });
  } finally {
    cancelTimer();
    await session?.close().catch(error => {
      fail('error', { code: 'lean_tactic_probe_cleanup_failed', message: errorMessage(error) });
    });
  }
}
