import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { bootstrapLeanTask } from '../src/math/leanTask';
import { inspectLeanDeclarationRegions } from '../src/math/leanSource';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import {
  COMPACT_CONTEXT_SOURCE_BYTES,
  compileResearchContext,
  DEFAULT_TASK_CONTEXT_BYTES,
  frozenSourceContext,
  type ResearchContextInput,
} from '../src/solver/contextCompiler';
import { committedSource, readSolverProblem, type SolverProblem } from '../src/solver/problem';
import { temporaryDirectory } from './helpers/files';

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});
const order = (message: string) => JSON.parse(message.split('Frozen declaration order by file:\n')[1].split('\n')[0]);
const sources = (message: string) =>
  JSON.parse(message.split('Frozen source context and immutable retrieval references:\n')[1].split('\n')[0]);
function fixture(source: string) {
  const root = temporaryDirectory('context-declaration-order-');
  roots.push(root);
  const receipt = bootstrapLeanTask(path.join(root, 'workspace'), {
    source,
    task: 'Prove the frozen target with its exact hypotheses.',
  });
  const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
  const frozen = committedSource(problem.workspace, problem.baseCommit, `${problem.projectRelative}/Submission.lean`);
  const context = frozenSourceContext(problem, 'Submission.lean', frozen);
  const input = (): ResearchContextInput => ({
    problem,
    instructions: 'Preserve every mathematical interface and assumption.',
    taskText: 'Prove the frozen target.',
    frozenContexts: { 'Submission.lean': context },
    maxOptionalContextBytes: 0,
  });
  return { root, problem, frozen, context, input };
}
const small =
  'namespace Frozen\nvariable (n : Nat)\ndef fixed : Nat := 7\n' +
  'theorem target (h : 0 < n) : n = n := by sorry\nend Frozen\n';
const largeSource = () => {
  const definitions = Array.from(
    { length: 1135 },
    (_, index) => `def prerequisite_obligation_ordered_exact_name_${index.toString().padStart(4, '0')} : Nat := 7\n`,
  ).join('');
  const body = small.replace('def fixed : Nat := 7\n', definitions),
    bytes = 474 * 1024;
  return '/- ' + 'x'.repeat(bytes - Buffer.byteLength(body) - 7) + ' -/\n' + body;
};

describe('frozen declaration order references', () => {
  it('fits a large frozen context under the unchanged default budget', () => {
    const f = fixture(largeSource());
    const context = compileResearchContext(f.input());
    expect(context.manifest.maxBytes).toBe(512 * 1024);
    expect(context.manifest.usedBytes).toBeLessThanOrEqual(DEFAULT_TASK_CONTEXT_BYTES);
    const declarationOrder = order(context.message)['Submission.lean'];
    expect(declarationOrder).toMatchObject({
      encoding: 'frozen-declaration-order-v1',
      declarationCount: 1136,
      commit: f.problem.baseCommit,
      path: `${f.problem.projectRelative}/Submission.lean`,
    });
    expect(sources(context.message).files[0].context).toBe(f.context);
    expect(context.message).toContain('theorem target (h : 0 < n) : n = n');
    expect(context.manifest.included.find(item => item.id === 'declaration-order')).toMatchObject({ required: true });
    // Reintroducing the old duplicate list would exceed this same hard boundary.
    const oldNames = JSON.stringify({
      'Submission.lean': f.problem.declarations['Submission.lean'].map(item => item.name),
    });
    expect(
      context.manifest.mandatoryBytes +
        Buffer.byteLength(oldNames) -
        Buffer.byteLength(JSON.stringify(order(context.message))),
    ).toBeGreaterThan(DEFAULT_TASK_CONTEXT_BYTES);
  });

  it('retrieves the full ordered names from the immutable file and checks the exact count and digest', () => {
    const source = largeSource().replace(
      'variable (n : Nat)',
      'namespace First\ndef repeated : Nat := 1\nend First\nnamespace Second\ndef repeated : Nat := 2\nend Second\nvariable (n : Nat)',
    );
    const f = fixture(source),
      context = compileResearchContext(f.input()),
      reference = order(context.message)['Submission.lean'];
    const retrieved = committedSource(f.problem.workspace, reference.commit, reference.path);
    const names = inspectLeanDeclarationRegions(retrieved).map(item => item.name);
    expect(retrieved).toBe(f.frozen);
    expect(names.filter(name => name === 'repeated')).toHaveLength(2);
    expect(names).toHaveLength(reference.declarationCount);
    expect(mathDigest(canonicalMathJson(names))).toBe(reference.orderDigest);
    const reordered = [...names].reverse();
    expect(mathDigest(canonicalMathJson(reordered))).not.toBe(reference.orderDigest);
    expect(reference.retrieval).toContain('Missing or mismatched source is unavailable');
  });

  it('keeps the complete short-source name list without adding reference metadata', () => {
    const f = fixture(small),
      context = compileResearchContext(f.input());
    expect(order(context.message)).toEqual({ 'Submission.lean': ['fixed', 'target'] });
    expect(context.message).not.toContain('frozen-declaration-order-v1');
  });

  it.each([COMPACT_CONTEXT_SOURCE_BYTES, COMPACT_CONTEXT_SOURCE_BYTES + 1])(
    'switches only above the existing %i-byte source-context boundary',
    bytes => {
      const f = fixture(small),
        supplied = f.context + ' '.repeat(bytes - Buffer.byteLength(f.context));
      const context = compileResearchContext({ ...f.input(), frozenContexts: { 'Submission.lean': supplied } });
      const result = order(context.message)['Submission.lean'];
      if (bytes === COMPACT_CONTEXT_SOURCE_BYTES) expect(result).toEqual(['fixed', 'target']);
      else expect(result).toMatchObject({ encoding: 'frozen-declaration-order-v1', declarationCount: 2 });
      expect(sources(context.message).files[0].context).toBe(supplied);
    },
  );

  it('does not turn missing frozen sources into references', () => {
    const f = fixture(largeSource());
    expect(() => compileResearchContext({ ...f.input(), frozenContexts: {} })).toThrow(
      'math_context_missing_required:frozen-context:Submission.lean',
    );
  });

  it('does not inline the frozen library declaration inventory when another source uses an order reference', () => {
    const f = fixture(largeSource()),
      library = 'Submission/Library/Fixed.lean';
    const problem = {
      ...f.problem,
      ownedFiles: [...f.problem.ownedFiles, library],
      frozenFiles: { [library]: 'library-digest' },
      declarations: {
        ...f.problem.declarations,
        [library]: [{ name: 'library_private_name', header: 'library_private_name : True' }],
      },
    } as SolverProblem;
    const context = compileResearchContext({ ...f.input(), problem });
    expect(order(context.message)).not.toHaveProperty(library);
    expect(sources(context.message).libraryFiles).toEqual([
      expect.objectContaining({
        path: `${f.problem.projectRelative}/${library}`,
        digest: 'library-digest',
        declarationCount: 1,
      }),
    ]);
    expect(context.message).not.toContain('library_private_name');
  });
});
