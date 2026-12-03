import { nativeProcess } from '../src/math/nativeProcess';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { gunzipSync } from 'node:zlib';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  assertFormalizationEvidence,
  formalizationDigest,
  formalizationReviewInput,
  prepareFormalization,
  readFormalizationArtifact,
} from '../src/math/formalization';
import { defaultFormalizationWorkflow } from '../src/math/formalizationWorkflow';
import type { FormalizationPlan } from '../src/math/formalizationPlan';
import type { FormalizationFidelity } from '../src/math/formalizationFidelity';
import {
  assertFormalizationReferenceResult,
  type FormalizationReferenceInput,
  type FormalizationReferenceResult,
} from '../src/math/formalizationReference';
import {
  assertStructuredSemanticReview,
  formalizationReviewInstructions,
  type StructuredReviewInput,
} from '../src/math/formalizationSemanticReview';
import { getStructuredFormalizationReviewOutputSchema } from '../src/math/formalizationRoleContract';
import { canonicalMathJson, mathDigest, readMathText } from '../src/math/mathRuntimeIo';
import type { MathAgentOptions, MathAgentSession } from '../src/runtime/codexSession';
import { readFormalizationState, runFormalization } from '../src/solver/formalization';
import { checkFormalizationFidelity, shareFormalizationFidelityComparisons } from '../src/solver/formalizationFidelity';
import {
  buildFixture,
  candidateFixture,
  fixtureStatement,
  semanticReviewFixture,
  syntheticElaboration,
} from './helpers/formalizationFixture';

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});
const author = { model: 'preset-author', effort: 'none', profile: '/preset-author', executable: '/no-model' };
const negativeSource = 'theorem addition (n : Nat) : n + 1 = n + 1 := by sorry\n';
function fixture(policy = true, parallel = true, maxRounds = 1) {
  const parent = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'fidelity-workflow-')));
  roots.push(parent);
  const { root, manifest } = buildFixture(parent),
    directory = path.join(parent, 'run');
  const workflow = defaultFormalizationWorkflow(author);
  if (parallel) workflow.reviewScheduling = 'parallel';
  const request = prepareFormalization(directory, {
    problemId: 'synthetic_addition',
    statement: fixtureStatement,
    environment: 'standard',
    execution: 'replay',
    ...author,
    workflow,
    buildManifestRef: manifest,
    maxRounds,
    maxRunSeconds: 0,
    maxTurnSeconds: 0,
    maxCompileSeconds: 0,
    maxTotalTokens: 0,
    ...(policy ? { fidelityPolicy: 'task-preserving-v1' } : {}),
  });
  return { root, directory, request };
}
function plan(statement: string): FormalizationPlan {
  return {
    schema: 'theorem-os.formalization-plan.v1',
    taskKind: 'prove',
    spans: [{ id: 'source', start: 0, end: statement.length, text: statement }],
    objects: [{ id: 'natural-number', spanIds: ['source'], description: 'Every natural number n.', leanType: 'Nat' }],
    assumptions: [],
    definitions: [],
    unresolved: [],
    conclusions: [
      {
        id: 'zero-identity',
        spanIds: ['source'],
        mathematics: 'For every natural n, n + 0 = n.',
        targetNames: ['addition'],
        assumptionIds: [],
      },
    ],
  };
}
function fidelity(input: StructuredReviewInput, source = input.observation.snapshot!.source): FormalizationFidelity {
  return {
    policy: 'task-preserving-v1',
    targets: input.observation.snapshot!.targets.map(target => ({
      targetName: target.name,
      originalFragment: input.original,
      sourceClaim: input.original,
      candidateClaim: 'For every natural n, n + 0 = n.',
      hypothesisScope: 'Only the natural-number domain is assumed.',
      quantifierOrder: 'The natural number is universally quantified.',
      binderIds: target.context.bindings!.binders.map(binder => binder.id),
      conclusionDependencies: target.context.bindings!.conclusionDependencies,
    })),
    sourceContract: {
      source,
      pairs: input.observation.snapshot!.targets.map(target => ({
        candidateTarget: target.name,
        referenceTarget: target.name,
      })),
    },
  };
}
function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>(done => {
    resolve = done;
  });
  return { promise, resolve };
}
function preset(
  options: {
    beforeRun?: (role: string, input: any) => Promise<void>;
    beforeClose?: (role: string) => Promise<void>;
    unknownReviewer?: string;
    contractSource?: string;
  } = {},
) {
  let sequence = 0;
  const seen: { role: string; input: any; instructions: string; schemaText: string; inputText: string }[] = [];
  const closed: string[] = [];
  const open = async (config: MathAgentOptions): Promise<MathAgentSession> => {
    const number = ++sequence,
      role = path.basename(config.workspace);
    let closePromise: Promise<void> | undefined;
    return {
      threadId: 'fidelity-thread-' + number,
      interrupt: async () => {},
      close: () =>
        (closePromise ??= (async () => {
          await options.beforeClose?.(role);
          closed.push(role);
        })()),
      run: async (_message, _id, workspace, onStarted) => {
        onStarted('fidelity-turn-' + number);
        config.onUsage({ totalTokens: 1 });
        const inputText = readMathText(path.join(workspace, 'INPUT.json'));
        const input = JSON.parse(inputText);
        seen.push({
          role,
          input,
          inputText,
          instructions: config.instructions,
          schemaText: readMathText(path.join(workspace, 'OUTPUT.schema.json')),
        });
        await options.beforeRun?.(role, input);
        let output: unknown;
        if (role.startsWith('plan-')) output = plan(input.statement);
        else if (role === 'generate') output = candidateFixture(input.statement);
        else if (role === 'backtranslate')
          output = {
            snapshotDigest: input.snapshotDigest,
            mathematics: 'The natural zero identity.',
            assumptions: [],
            definitions: [],
            targets: input.targets.map((target: { name: string }) => ({
              name: target.name,
              mathematics: 'For every n, n + 0 = n.',
            })),
          };
        else {
          const verdict = role === options.unknownReviewer ? 'unknown' : 'approved';
          const review = semanticReviewFixture(input, verdict);
          if (input.fidelityPolicy) review.fidelity = fidelity(input, options.contractSource);
          output = review;
        }
        fs.writeFileSync(path.join(workspace, 'OUTPUT.json'), JSON.stringify(output));
        return 'completed';
      },
    };
  };
  return { open, seen, closed };
}
const elaborate: NonNullable<Parameters<typeof runFormalization>[2]>['elaborate'] = async (
  _directory,
  source,
  environment,
  options,
) => syntheticElaboration(source, environment, options);

// These are exact current-protocol receipts from two real sandboxed Lean 4.36 standard-library
// comparisons, generated by the real comparator without models on 2026-11-29 (the Lean 4.33 receipts
// of 2026-10-25 remain in formalizationFidelityEvaluation.test.ts). The compilation/session adapter
// above is synthetic; no model-accuracy claim is made.
function receiptFixture() {
  const bytes = gunzipSync(
    fs.readFileSync(new URL('./fixtures/formalization-fidelity-v1-lean4.36.json.gz', import.meta.url)),
  );
  expect(mathDigest(bytes)).toBe('16e0736d92ec72d743051d940fe433b3261a1773fef589a81b49e558d575e60f');
  return JSON.parse(bytes.toString('utf8')) as {
    input: FormalizationReferenceInput;
    positive: FormalizationReferenceResult;
    negativeInput: FormalizationReferenceInput;
    negative: FormalizationReferenceResult;
  };
}
function comparisonAdapter(negative = false) {
  const saved = receiptFixture(),
    calls: FormalizationReferenceInput[] = [];
  const input = negative ? saved.negativeInput : saved.input,
    receipt = negative ? saved.negative : saved.positive;
  assertFormalizationReferenceResult(input, receipt);
  const compare: NonNullable<Parameters<typeof runFormalization>[2]>['compareReference'] = async (
    _directory,
    current,
  ) => {
    // Exact input equality is required. No saved response is adapted to a new input.
    expect(current).toEqual(input);
    calls.push(current);
    return structuredClone(receipt);
  };
  return { compare, calls };
}

describe('round-local host fidelity comparison sharing', () => {
  const limits = { env: {}, timeoutMs: 1000 };

  it('joins identical in-flight work and reuses the authentic receipt without sharing mutable results', async () => {
    const saved = receiptFixture(),
      release = deferred();
    const compare = vi.fn(async () => {
      await release.promise;
      return structuredClone(saved.positive);
    });
    const shared = shareFormalizationFidelityComparisons({ env: {} }, compare);
    const first = shared('/first-attempt', saved.input, limits);
    const second = shared('/second-attempt', structuredClone(saved.input), limits);
    expect(compare).toHaveBeenCalledOnce();
    release.resolve();
    const [a, b] = await Promise.all([first, second]);
    expect(a).toEqual(saved.positive);
    expect(b).toEqual(saved.positive);
    expect(a).not.toBe(b);
    assertFormalizationReferenceResult(saved.input, a);
    assertFormalizationReferenceResult(saved.input, b);
    a.files[0]!.text += '\n-- caller-local mutation\n';
    expect(await shared('/third-attempt', saved.input, { ...limits, timeoutMs: 500 })).toEqual(saved.positive);
    expect(compare).toHaveBeenCalledOnce();
    expect(compare).toHaveBeenCalledWith('/first-attempt', saved.input, { env: {}, timeoutMs: 1000 });
  });

  it('keeps distinct complete inputs separate even when the candidate source is identical', async () => {
    const saved = receiptFixture();
    expect(saved.input.candidateSource).toBe(saved.negativeInput.candidateSource);
    const compare = vi.fn(async (_directory: string, input: FormalizationReferenceInput) =>
      structuredClone(canonicalMathJson(input) === canonicalMathJson(saved.input) ? saved.positive : saved.negative),
    );
    const shared = shareFormalizationFidelityComparisons({ env: {} }, compare);
    const [positive, negative] = await Promise.all([
      shared('/positive', saved.input, limits),
      shared('/negative', saved.negativeInput, limits),
    ]);
    expect(compare).toHaveBeenCalledTimes(2);
    assertFormalizationReferenceResult(saved.input, positive);
    assertFormalizationReferenceResult(saved.negativeInput, negative);
  });

  it('does not retain an unresolved completed comparison', async () => {
    const saved = receiptFixture(),
      compare = vi.fn(async () => structuredClone(saved.negative));
    const shared = shareFormalizationFidelityComparisons({ env: {} }, compare);
    await shared('/first', saved.negativeInput, limits);
    await shared('/retry', saved.negativeInput, limits);
    expect(compare).toHaveBeenCalledTimes(2);
  });

  it.each(['formalization_reference_aborted', 'formalization_reference_toolchain_unavailable'])(
    'does not retain an unavailable receipt (%s)',
    async reason => {
      const saved = receiptFixture(),
        unavailable = structuredClone(saved.positive);
      if (!('check' in unavailable)) throw new Error('Expected a current-protocol receipt.');
      unavailable.status = 'not-established';
      unavailable.check = 'unavailable';
      unavailable.reason = reason;
      unavailable.evidence = undefined;
      unavailable.pairs = unavailable.pairs.map(pair => ({
        ...pair,
        candidateToReference: { status: 'not-established', reason },
        referenceToCandidate: { status: 'not-established', reason },
      }));
      assertFormalizationReferenceResult(saved.input, unavailable);
      const compare = vi.fn(async () => structuredClone(unavailable));
      const shared = shareFormalizationFidelityComparisons({ env: {} }, compare);
      await shared('/first', saved.input, limits);
      await shared('/retry', saved.input, limits);
      expect(compare).toHaveBeenCalledTimes(2);
    },
  );

  it.each(['rejected', 'synchronous-throw', 'invalid'] as const)(
    'evicts %s work so the same obligation can retry',
    async failure => {
      const saved = receiptFixture();
      const compare = vi.fn(async () => structuredClone(saved.positive));
      if (failure === 'synchronous-throw')
        compare.mockImplementationOnce(() => {
          throw new Error('disposable_comparison_failure');
        });
      else
        compare.mockImplementationOnce(async () => {
          if (failure === 'rejected') throw new Error('disposable_comparison_failure');
          return { ...structuredClone(saved.positive), inputDigest: '0'.repeat(64) };
        });
      const shared = shareFormalizationFidelityComparisons({ env: {} }, compare);
      await expect(shared('/first', saved.input, limits)).rejects.toThrow(
        failure === 'invalid' ? 'formalization_reference_evidence_invalid' : 'disposable_comparison_failure',
      );
      expect(await shared('/retry', saved.input, limits)).toEqual(saved.positive);
      expect(compare).toHaveBeenCalledTimes(2);
    },
  );

  it('rejects joined results on lease cancellation and never reuses a cached receipt after cancellation', async () => {
    const saved = receiptFixture(),
      release = deferred(),
      controller = new AbortController();
    const compare = vi.fn(async () => {
      await release.promise;
      return structuredClone(saved.positive);
    });
    const shared = shareFormalizationFidelityComparisons({ env: {}, signal: controller.signal }, compare);
    const first = shared('/first', saved.input, limits),
      second = shared('/second', saved.input, limits);
    controller.abort();
    release.resolve();
    const settled = await Promise.allSettled([first, second]);
    expect(settled.map(result => result.status)).toEqual(['rejected', 'rejected']);
    await expect(shared('/after-abort', saved.input, limits)).rejects.toThrow(/aborted/u);
    expect(compare).toHaveBeenCalledOnce();
    const next = new AbortController(),
      retry = shareFormalizationFidelityComparisons({ env: {}, signal: next.signal }, compare);
    expect(await retry('/new-lease', saved.input, limits)).toEqual(saved.positive);
    next.abort();
    await expect(retry('/cached-after-abort', saved.input, limits)).rejects.toThrow(/aborted/u);
    expect(compare).toHaveBeenCalledTimes(2);
  });

  it('does not carry successful work into a new round or run', async () => {
    const saved = receiptFixture(),
      compare = vi.fn(async () => structuredClone(saved.positive));
    for (const directory of ['/round-one', '/round-two']) {
      const shared = shareFormalizationFidelityComparisons({ env: {} }, compare);
      expect(await shared(directory, saved.input, limits)).toEqual(saved.positive);
    }
    expect(compare).toHaveBeenCalledTimes(2);
  });
});

describe('frozen fidelity policy and parallel formalization workflow', () => {
  it('requires fidelity only for opted-in inputs and preserves legacy input, output, schema and instructions', () => {
    const f = fixture(false, false),
      candidate = candidateFixture();
    const snapshot = syntheticElaboration(candidate.source, 'standard', {
      detailedContext: true,
      semanticContext: true,
      structureContext: true,
    }).snapshot;
    const translation = {
      snapshotDigest: formalizationDigest(snapshot),
      mathematics: fixtureStatement,
      assumptions: [],
      definitions: [],
      targets: [{ name: 'addition', mathematics: fixtureStatement }],
    };
    const legacy = formalizationReviewInput(f.request, candidate, snapshot, translation);
    const oldInputText = canonicalMathJson(legacy),
      oldReview = semanticReviewFixture(legacy);
    const oldOutputText = canonicalMathJson(oldReview),
      oldSchema = getStructuredFormalizationReviewOutputSchema(legacy);
    expect(canonicalMathJson(assertStructuredSemanticReview(legacy, oldReview))).toBe(oldOutputText);
    expect(canonicalMathJson(legacy)).toBe(oldInputText);
    expect(legacy).not.toHaveProperty('fidelityPolicy');
    expect(oldReview).not.toHaveProperty('fidelity');
    expect(oldSchema.required).not.toContain('fidelity');
    // Normalize only input-bound identity constants to freeze the old schema bytes.
    oldSchema.properties!.caseId = { const: 'case_' + 'a'.repeat(64) };
    oldSchema.properties!.inputDigest = { const: 'b'.repeat(64) };
    expect(mathDigest(canonicalMathJson(oldSchema))).toBe(
      '84772942f1c05965472bd77c882a13a795146b1b2b6175407d7cc540c1a374f9',
    );
    expect(mathDigest(formalizationReviewInstructions('review', true, true))).toBe(
      '668e8a831b5502519b1f768b7f7740b10dffee08b85df72cfbdb2163731bf600',
    );
    const current: StructuredReviewInput = { ...legacy, fidelityPolicy: 'task-preserving-v1' };
    const newReview = semanticReviewFixture(current);
    expect(() => assertStructuredSemanticReview(current, newReview)).toThrow();
    newReview.fidelity = fidelity(current);
    expect(assertStructuredSemanticReview(current, newReview)).toEqual(newReview);
    expect(getStructuredFormalizationReviewOutputSchema(current).required).toContain('fidelity');
    const unsolicited = { ...oldReview, fidelity: fidelity(current) };
    expect(() => assertStructuredSemanticReview(legacy, unsolicited)).toThrow();
  });

  it('starts both reviewers before release and assembles reverse completions in configured order', async () => {
    const f = fixture(),
      first = deferred(),
      second = deferred(),
      adapter = comparisonAdapter();
    const agent = preset({
      beforeRun: async role => {
        if (role === 'compare-reviewer-1') await first.promise;
        if (role === 'compare-reviewer-2') await second.promise;
      },
    });
    let settled = false;
    const running = runFormalization(f.directory, f.root, {
      openSession: agent.open,
      elaborate,
      compareReference: adapter.compare,
    }).finally(() => {
      settled = true;
    });
    try {
      await expect.poll(() => agent.seen.filter(item => item.role.startsWith('compare-')).length).toBe(2);
      expect(agent.closed.filter(role => role.startsWith('compare-'))).toEqual([]);
      second.resolve();
      await expect.poll(() => agent.closed.includes('compare-reviewer-2')).toBe(true);
      expect(settled).toBe(false);
      first.resolve();
      expect(await running).toMatchObject({ status: 'approved', modelInvoked: false, firstCandidateApproved: true });
      const evidence = readFormalizationArtifact(path.join(f.directory, 'artifact'));
      expect(evidence.workflow!.reviews.map(item => item.reviewerId)).toEqual(['reviewer-1', 'reviewer-2']);
      expect(evidence.sessions.filter(item => item.role === 'compare').map(item => item.reviewerId)).toEqual([
        'reviewer-1',
        'reviewer-2',
      ]);
      expect(agent.closed.filter(role => role.startsWith('compare-'))).toEqual([
        'compare-reviewer-2',
        'compare-reviewer-1',
      ]);
      expect(adapter.calls).toHaveLength(1);
      expect(evidence.workflow!.reviews[0]!.correspondence).toEqual(evidence.workflow!.reviews[1]!.correspondence);
      const round = fs.readdirSync(f.directory).find(name => name.startsWith('round-'))!;
      for (const reviewer of ['reviewer-1', 'reviewer-2']) {
        const receipt = path.join(f.directory, round, 'fidelity-' + reviewer, 'comparison.json');
        expect(fs.lstatSync(receipt).mode & 0o222).toBe(0);
        expect(JSON.parse(readMathText(receipt))).toEqual(evidence.workflow!.reviews[0]!.correspondence);
      }
      const reviews = agent.seen.filter(item => item.role.startsWith('compare-'));
      expect(reviews.every(item => item.input.fidelityPolicy === 'task-preserving-v1')).toBe(true);
      expect(reviews.every(item => JSON.parse(item.schemaText).required.includes('fidelity'))).toBe(true);
      expect(reviews.every(item => !('reviews' in item.input) && !('verdict' in item.input))).toBe(true);
      expect(new Set(evidence.sessions.map(item => item.threadId)).size).toBe(5);
      expect(agent.closed).toHaveLength(5);
      expect(
        agent.seen.every(item =>
          item.instructions.includes('Mathlib is unavailable and /opt/lean-packages is not mounted.'),
        ),
      ).toBe(true);
      expect(
        agent.seen.every(
          item => !item.instructions.includes('pinned Mathlib and dependencies are in /opt/lean-packages'),
        ),
      ).toBe(true);
      expect(agent.seen.find(item => item.role.startsWith('plan-'))!.instructions).toContain(
        'Inspect declaration types only when necessary',
      );
      expect(agent.seen.find(item => item.role === 'generate')!.instructions).toContain(
        'do not compile extra scratch copies merely to duplicate that host check.',
      );
      expect(agent.seen.find(item => item.role === 'generate')!.instructions).not.toContain('Mathlib.Data.Real.Basic');
      if (nativeProcess) expect(nativeProcess.validateFormalizationEvidence(evidence)).toBe(true);
      expect(() => assertFormalizationEvidence(evidence)).not.toThrow();
    } finally {
      first.resolve();
      second.resolve();
      await running;
    }
  });

  it('joins a still-closing reviewer after the other fails before ending the round', async () => {
    const f = fixture(),
      releaseFailure = deferred(),
      releaseClose = deferred(),
      closeStarted = deferred();
    const agent = preset({
      unknownReviewer: 'compare-reviewer-2',
      beforeRun: async role => {
        if (role === 'compare-reviewer-1') {
          await releaseFailure.promise;
          throw new Error('disposable_reviewer_failure');
        }
      },
      beforeClose: async role => {
        if (role === 'compare-reviewer-2') {
          closeStarted.resolve();
          await releaseClose.promise;
        }
      },
    });
    let settled = false;
    const running = runFormalization(f.directory, f.root, {
      openSession: agent.open,
      elaborate,
      compareReference: async () => {
        throw new Error('Unresolved review must not run correspondence.');
      },
    }).finally(() => {
      settled = true;
    });
    try {
      await expect.poll(() => agent.seen.filter(item => item.role.startsWith('compare-')).length).toBe(2);
      await closeStarted.promise;
      releaseFailure.resolve();
      await expect.poll(() => agent.closed.includes('compare-reviewer-1')).toBe(true);
      expect(settled).toBe(false);
      expect(agent.closed).not.toContain('compare-reviewer-2');
      releaseClose.resolve();
      expect(await running).toMatchObject({ status: 'exhausted', error: 'disposable_reviewer_failure' });
      expect(agent.closed).toHaveLength(5);
      expect(agent.closed).toContain('compare-reviewer-2');
      expect(readFormalizationState(f.directory).activeSince).toBeUndefined();
      expect(fs.existsSync(path.join(f.directory, 'artifact'))).toBe(false);
    } finally {
      releaseFailure.resolve();
      releaseClose.resolve();
      await running;
    }
  });

  it('keeps approved model reviews unresolved when complete correspondence is not established', async () => {
    // Sequential reviewers also prove that an unresolved result is not retained for the next caller or round.
    const f = fixture(true, false, 2),
      agent = preset({ contractSource: negativeSource }),
      adapter = comparisonAdapter(true);
    const result = await runFormalization(f.directory, f.root, {
      openSession: agent.open,
      elaborate,
      compareReference: adapter.compare,
    });
    expect(result).toMatchObject({ status: 'exhausted', candidatesTried: 2, firstCandidateApproved: false });
    expect(result.error).toContain('formalization_fidelity_not_established');
    expect(result.error).toContain('not proof of inequivalence');
    expect(adapter.calls).toHaveLength(4);
    const state = readFormalizationState(f.directory);
    expect(state.rejectedCandidates ?? []).toEqual([]);
    const rounds = fs.readdirSync(f.directory).filter(name => name.startsWith('round-'));
    expect(rounds).toHaveLength(2);
    for (const round of rounds) {
      const saved = JSON.parse(readMathText(path.join(f.directory, round, 'reviews.json')));
      expect(saved.decision.verdict).toBe('approved');
      expect(saved.reviews.map((item: any) => item.review.verdict)).toEqual(['approved', 'approved']);
      expect(saved.reviews.every((item: any) => item.correspondence.status === 'not-established')).toBe(true);
      expect(
        saved.reviews.every((item: any) => Object.values(item.review.checks).every(value => value === 'faithful')),
      ).toBe(true);
    }
    expect(fs.existsSync(path.join(f.directory, 'artifact'))).toBe(false);
    expect(fs.existsSync(path.join(f.directory, 'workspace'))).toBe(false);
    expect(agent.closed).toHaveLength(10);
  });

  it('revalidates persisted correspondence against generated sources despite recomputed local digests', async () => {
    const f = fixture(),
      agent = preset(),
      adapter = comparisonAdapter();
    expect(
      await runFormalization(f.directory, f.root, {
        openSession: agent.open,
        elaborate,
        compareReference: adapter.compare,
      }),
    ).toMatchObject({ status: 'approved' });
    const evidence = readFormalizationArtifact(path.join(f.directory, 'artifact'));
    const modified = structuredClone(evidence),
      correspondence = modified.workflow!.reviews[0]!.correspondence!;
    const query = correspondence.files.find(file => file.file === 'ReferenceComparison.lean')!;
    query.text += '\n-- changed query\n';
    query.sha256 = mathDigest(query.text);
    expect(() => assertFormalizationEvidence(modified)).toThrow('formalization_reference_evidence_invalid');

    const changedClaim = structuredClone(evidence),
      sourceReview = changedClaim.workflow!.reviews[0]!.review;
    if (!('fidelity' in sourceReview) || !sourceReview.fidelity) throw new Error('Missing fixture fidelity.');
    sourceReview.fidelity.sourceContract!.source = negativeSource;
    changedClaim.review = sourceReview;
    changedClaim.sessions[3]!.outputDigest = formalizationDigest(sourceReview);
    expect(() => assertFormalizationEvidence(changedClaim)).toThrow('formalization_reference_evidence_invalid');

    const round = fs.readdirSync(f.directory).find(name => name.startsWith('round-'))!;
    const directory = path.join(f.directory, round, 'fidelity-reviewer-1'),
      file = path.join(directory, 'comparison.json');
    fs.chmodSync(file, 0o600);
    fs.writeFileSync(file, canonicalMathJson(correspondence));
    fs.chmodSync(file, 0o400);
    const reviewedInput = agent.seen.find(item => item.role === 'compare-reviewer-1')!.input;
    const review = evidence.workflow!.reviews[0]!.review;
    if (!('schema' in review)) throw new Error('Missing structured review.');
    await expect(
      checkFormalizationFidelity(directory, reviewedInput, review, {
        env: {},
        timeoutMs: 0,
        restoreOnly: true,
        compareReference: async () => {
          throw new Error('Must validate saved evidence without recomparing.');
        },
      }),
    ).rejects.toThrow('formalization_reference_evidence_invalid');
  });
});

vi.mock('../src/math/nativeProcess', async importOriginal => {
  const path = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!path) return importOriginal();
  const handle = { exports: {} };
  process.dlopen(handle, path);
  return { nativeProcess: handle.exports };
});
