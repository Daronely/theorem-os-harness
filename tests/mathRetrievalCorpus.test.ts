import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  assertMathRetrievalCorpus,
  createMathRetrievalCorpus,
  searchMathRetrievalCorpus,
  searchMathRetrievalCorpusBatch,
} from '../src/math/mathRetrievalCorpus';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { nativeProcess } from '../src/math/nativeProcess';
import * as verifier from '../src/math/leanSource';
import * as installedPackageSearch from '../src/math/installedPackageSearch';
import * as additiveIndex from '../src/math/mathlibAdditiveIndex';
import { goalPremiseKeys, matchedGoalPremises } from '../src/math/leanGoalPremises';
import { writeWorkerProject } from '../src/solver/workerProject';

vi.mock('../src/math/nativeProcess', async importOriginal => {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return importOriginal();
  const handle = { exports: {} };
  process.dlopen(handle, addon);
  return { nativeProcess: { ...handle.exports } };
});

describe('frozen Lean declaration lookup', () => {
  let root: string;
  let source: string;
  beforeEach(() => {
    root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'math-retrieval-')));
    source = path.join(root, '.lake/packages/mathlib/Mathlib/Algebra/Order/Archimedean.lean');
    fs.mkdirSync(path.dirname(source), { recursive: true });
    fs.writeFileSync(path.join(root, '.lake/packages/mathlib/lakefile.toml'), 'name = "mathlib"\n');
    fs.writeFileSync(path.join(root, 'lean-toolchain'), 'leanprover/lean4:v4.31.0');
    fs.writeFileSync(
      path.join(root, 'lake-manifest.json'),
      JSON.stringify({
        packages: [{ name: 'mathlib', rev: 'a'.repeat(40), url: 'https://github.com/leanprover-community/mathlib4' }],
      }),
    );
    fs.writeFileSync(
      source,
      'namespace Order\n/- lemma exists_lt_nsmul_fake : True := by trivial -/\n' +
        'lemma exists_lt_nsmul (a b : Nat) : Exists (fun n : Nat => a < n * b) := by sorry\n' +
        'lemma helper (exists_lt_nsmul : True) : True := by sorry\nend Order\n',
    );
    const excluded = path.join(root, '.lake/packages/mathlib/tests/Answer.lean');
    fs.mkdirSync(path.dirname(excluded));
    fs.writeFileSync(excluded, 'lemma exists_lt_nsmul_solution : True := by trivial');
  });
  afterEach(() => {
    vi.restoreAllMocks();
    fs.rmSync(root, { recursive: true, force: true });
    fs.rmSync(`${root}.cache`, { recursive: true, force: true });
  });

  // The injected mutation hooks target the asynchronous TypeScript capture.
  it.skipIf(Boolean(nativeProcess)).each(['source text', 'package revision', 'file selection'])(
    'rejects changes to %s between corpus captures',
    async change => {
      const capture = installedPackageSearch.captureInstalledLeanSources;
      vi.spyOn(installedPackageSearch, 'captureInstalledLeanSources').mockImplementationOnce(async (...args) => {
        const sources = await capture(...args);
        if (change === 'source text') fs.appendFileSync(source, '\nlemma changed : True := by trivial');
        else if (change === 'package revision') {
          const manifest = path.join(root, 'lake-manifest.json');
          fs.writeFileSync(manifest, fs.readFileSync(manifest, 'utf8').replace('a'.repeat(40), 'b'.repeat(40)));
        } else fs.writeFileSync(path.join(path.dirname(source), 'Added.lean'), 'lemma added : True := by trivial');
        return sources;
      });
      await expect(createMathRetrievalCorpus(root, ['mathlib'])).rejects.toThrow('math_corpus_capture_changed');
    },
  );

  it.each([false, true])(
    'bounds concurrent source reads and closes every handle (invalid UTF-8: %s)',
    async invalid => {
      for (let index = 0; index < 24; index++) {
        fs.writeFileSync(
          path.join(path.dirname(source), `Batch${String(index).padStart(2, '0')}.lean`),
          invalid && index === 0 ? Buffer.from([0xff]) : 'lemma batch_helper : True := by trivial',
        );
      }
      const open = fs.promises.open.bind(fs.promises);
      let active = 0,
        peak = 0;
      vi.spyOn(fs.promises, 'open').mockImplementation(async (file, flags, mode) => {
        active++;
        peak = Math.max(peak, active);
        try {
          const handle = await open(file, flags, mode);
          const close = handle.close.bind(handle);
          vi.spyOn(handle, 'close').mockImplementation(async () => {
            try {
              await close();
            } finally {
              active--;
            }
          });
          return handle;
        } catch (error) {
          active--;
          throw error;
        }
      });
      const captured = installedPackageSearch.captureInstalledLeanSources(root, ['mathlib']);
      if (invalid) await expect(captured).rejects.toThrow();
      else {
        const sources = await captured;
        expect(sources).toHaveLength(25);
        expect(sources.map(item => item.sourceFile)).toEqual(sources.map(item => item.sourceFile).toSorted());
      }
      expect(peak).toBeGreaterThan(1);
      expect(peak).toBeLessThanOrEqual(16);
      expect(active).toBe(0);
    },
  );

  it('recognizes every declaration keyword while preserving Unicode boundaries and binder defaults', () => {
    const declarations = verifier.inspectLeanDeclarations(
      [
        '/- theorem hidden : True := /- lemma nested : True := -/ trivial -/',
        'def αlemma : String := "theorem fake : Nat := 0"',
        'abbrev abbreviated : Nat := 0',
        'opaque hiddenValue : Nat := 0',
        'instance namedInstance : Inhabited Nat := ⟨0⟩',
        "theorem theorem' (n : Nat := 0) : n = n := by rfl",
        "lemma result' : True := by trivial",
        'def 𐐀def : Nat := 0',
      ].join('\n'),
    );
    expect(declarations.map(({ name, kind }) => [name, kind])).toEqual([
      ['αlemma', 'definition'],
      ['abbreviated', 'definition'],
      ['hiddenValue', 'definition'],
      ['namedInstance', 'instance'],
      ["theorem'", 'theorem'],
      ["result'", 'theorem'],
      ['𐐀def', 'definition'],
    ]);
    expect(declarations[4].declarationType).toBe("theorem' (n : Nat := 0) : n = n");
  });

  it('ranks exact names above signature matches and excludes comments and solution/test paths', async () => {
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const result = searchMathRetrievalCorpus(root, corpus, 'exists_lt_nsmul');
    expect(result.results.map(item => item.name)).toEqual(['exists_lt_nsmul', 'helper']);
    expect(result.results[0]).toMatchObject({
      sourceModule: 'Mathlib.Algebra.Order.Archimedean',
      qualifiedName: 'Order.exists_lt_nsmul',
      sourceLine: 3,
      sourceHeader: 'exists_lt_nsmul (a b : Nat) : Exists (fun n : Nat => a < n * b)',
    });
    expect(result.results[0].sourceHeader).not.toContain('sorry');
    expect(searchMathRetrievalCorpus(root, corpus, 'Archimedean nsmul').results).toHaveLength(2);
    expect(searchMathRetrievalCorpus(root, corpus, 'not_found').results).toEqual([]);
  });

  it('finds qualified names even when their namespace is absent from the header and module', async () => {
    fs.writeFileSync(source, 'namespace Real\nlemma sqrt_nonneg (x : Nat) : 0 ≤ x := by sorry\nend Real\n');
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const result = searchMathRetrievalCorpus(root, corpus, 'Real.sqrt_nonneg');
    expect(result.results).toHaveLength(1);
    expect(result.results[0]).toMatchObject({ name: 'sqrt_nonneg', qualifiedName: 'Real.sqrt_nonneg', sourceLine: 2 });
  });

  it('resolves bilingual theorem aliases by the declared name and module in the pinned library', async () => {
    const target = path.join(root, '.lake/packages/mathlib/Mathlib/LinearAlgebra/Matrix/Charpoly/Basic.lean');
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(
      target,
      'namespace NotMatrix\nlemma aeval_self_charpoly : True := by trivial\nend NotMatrix\n' +
        'namespace Matrix\nlemma aeval_self_charpoly (M : Matrix n n R) : aeval M M.charpoly = 0 := by sorry\nend Matrix',
    );
    fs.writeFileSync(source, 'namespace Matrix\nlemma aeval_self_charpoly : True := by trivial\nend Matrix');
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const queries = ['Cayley–Hamilton theorem', '凯莱–哈密顿定理', '矩阵满足自己的特征多项式'];
    for (const result of searchMathRetrievalCorpusBatch(root, corpus, queries).queries)
      expect(result.results.map(item => [item.qualifiedName, item.sourceModule])).toEqual([
        ['Matrix.aeval_self_charpoly', 'Mathlib.LinearAlgebra.Matrix.Charpoly.Basic'],
      ]);
    fs.appendFileSync(source, '\n-- unrelated source changed');
    expect(() => searchMathRetrievalCorpus(root, corpus, queries[1])).toThrow('math_corpus_source_changed');
  });

  it('retrieves from attached declaration docs, excluding detached comments, strings and proof bodies', async () => {
    fs.writeFileSync(
      source,
      [
        '/-- Circular convolution operator. -/',
        '@[simp]',
        'lemma cycle_combine : True := by trivial',
        'lemma noise : True := by',
        '  -- Circular convolution operator.',
        '  trivial',
        'def message : String := "/-- Circular convolution operator. -/"',
        '/-- Circular convolution operator. -/',
        'open Nat',
        'lemma unrelated : True := by trivial',
        '/- Circular convolution operator. -/',
        'lemma another : True := by trivial',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const lookup = searchMathRetrievalCorpus(root, corpus, 'the operator for circular convolution');
    expect(lookup.results.map(item => item.name)).toEqual(['cycle_combine']);
    expect(lookup.results[0].sourceHeader).toBe('cycle_combine : True');
  });

  it('matches bilingual concepts in theorem names and types without requiring a doc comment', async () => {
    fs.writeFileSync(
      source,
      [
        'theorem isClosed_closure (s : Set X) : IsClosed (closure s) := by sorry',
        'theorem isClosed_ball (s : Set X) : IsClosed s := by sorry',
        'theorem closure_eq (s : Set X) : closure s = s := by sorry',
        "theorem IsCompact.image (hs : IsCompact s) (hf : Continuous f) : IsCompact (f '' s) := by sorry",
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const queries = [
      '一个集合取闭包之后得到的是闭集',
      'taking the closure of a set produces a closed set',
      '连续映射把紧集变成紧集',
      'the image of a compact set under a continuous map is compact',
      '连续函数的复合一定有界',
      'isClosed_ball',
    ];
    const results = searchMathRetrievalCorpusBatch(root, corpus, queries).queries;
    expect(results.map(result => result.results[0]?.qualifiedName)).toEqual([
      'isClosed_closure',
      'isClosed_closure',
      'IsCompact.image',
      'IsCompact.image',
      undefined,
      'isClosed_ball',
    ]);
  });

  it('uses the described order of summands even when names and hypotheses give no ordering clue', async () => {
    fs.writeFileSync(
      source,
      [
        'theorem aa (x : ℝ) (h : √x = ‖x‖) : ‖x‖ + √x = x := by sorry',
        'theorem zz (x : ℝ) (h : √x = ‖x‖) : √x + ‖x‖ = x := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const queries = [
      '平方根与范数相加等于原数',
      'the norm plus the square root equals the number',
      '原数等于平方根与范数之和',
    ];
    const [forward, reverse, rhsOnly] = searchMathRetrievalCorpusBatch(root, corpus, queries, 2).queries;
    expect(forward.results.map(item => item.name)).toEqual(['zz', 'aa']);
    expect(reverse.results.map(item => item.name)).toEqual(['aa', 'zz']);
    expect(rhsOnly.results).toHaveLength(2);
    expect(rhsOnly.results[0].score).toEqual(rhsOnly.results[1].score);
  });

  it('selects the requested subset operand from the conclusion independently of names or binder order', async () => {
    fs.writeFileSync(
      source,
      [
        'theorem aa (t s : Set α) : t ⊇ s ∩ t := by sorry',
        'theorem zz (t s : Set α) : s ∩ t ⊆ s := by sorry',
        'theorem hh (t s : Set α) (h : s ∩ t ⊆ s) : t ⊆ t := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const queries = ['两个集合的交集包含于第一个集合', 'the intersection of two sets is contained in the second set'];
    const result = searchMathRetrievalCorpusBatch(root, corpus, queries, 1);
    expect(result.queries.map(item => item.results[0]?.name)).toEqual(['zz', 'aa']);
  });

  it('ranks the requested conclusion and almost-everywhere relation above neighboring declarations', async () => {
    fs.writeFileSync(
      source,
      [
        'theorem isClosed_closure : IsClosed (closure s) := by sorry',
        'theorem closure_subset_iff_isClosed : closure s ⊆ s ↔ IsClosed s := by sorry',
        'theorem closure_eq_iff_isClosed : closure s = s ↔ IsClosed s := by sorry',
        'theorem integral_mono_ae (h : f ≤ᵐ[μ] g) : (∫ x, f x ∂μ) ≤ ∫ x, g x ∂μ := by sorry',
        'theorem integral_interchange (h : ∀ᵐ x ∂μ, Continuous (f x)) : (∫ x, f x ∂μ) = ∫ x, g x ∂μ := by sorry',
        'theorem integral_congr_ae (h : f =ᵐ[μ] g) : (∫ x, f x ∂μ) = ∫ x, g x ∂μ := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const queries = [
      'the closure of a set equals the set if and only if the set is closed',
      '两个函数几乎处处相等时它们的积分相等',
    ];
    const result = searchMathRetrievalCorpusBatch(root, corpus, queries, 1);
    expect(result.queries.map(item => item.results[0]?.qualifiedName)).toEqual([
      'closure_eq_iff_isClosed',
      'integral_congr_ae',
    ]);
  });

  it('finds anchored goal candidates independently of keywords and keeps exact identifiers first', async () => {
    fs.writeFileSync(
      source,
      [
        'namespace Real',
        'theorem unrelated : False := by sorry',
        'theorem sqrt_nearby (x : ℝ) : 0 ≤ √x + 1 := by sorry',
        'theorem sqrt_nonneg (x : ℝ) : 0 ≤ √x := by sorry',
        'theorem wrong_direction (x : ℝ) : 0 = √x := by sorry',
        'end Real',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const goal = 'argument : ℝ\n⊢ 0 ≤ Real.sqrt argument';
    for (const query of ['', 'phrase absent from every source']) {
      const result = searchMathRetrievalCorpus(root, corpus, query, 15, goal);
      expect(result.results.map(item => item.qualifiedName)).toEqual(['Real.sqrt_nonneg', 'Real.sqrt_nearby']);
    }
    expect(searchMathRetrievalCorpus(root, corpus, 'wrong direction', 1, goal).results[0].qualifiedName).toBe(
      'Real.sqrt_nonneg',
    );
    expect(searchMathRetrievalCorpus(root, corpus, 'Real.unrelated', 15, goal).results[0].qualifiedName).toBe(
      'Real.unrelated',
    );
    expect(searchMathRetrievalCorpus(root, corpus, '', 15, 'x y : ℝ\n⊢ x = y').results).toEqual([]);
  });

  it('ranks a pasted Lean reference as an identifier and keeps the original query', async () => {
    fs.writeFileSync(
      source,
      ["theorem step' : True := trivial", 'namespace Other', "theorem step' : True := trivial", 'end Other'].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const query = "#check @_root_.step'";
    const result = searchMathRetrievalCorpus(root, corpus, query, 5);
    expect(result.query).toBe(query);
    expect(result.results[0]?.qualifiedName).toBe("step'");
    expect(result.results.find(hit => hit.qualifiedName === "Other.step'")?.score).toBeLessThan(10_000);
    expect(searchMathRetrievalCorpus(root, corpus, "#check @Other.step' x", 5).results).toEqual([]);
  });

  it('recalls both spellings of the same comparison without swapping the inequality itself', async () => {
    fs.writeFileSync(
      source,
      [
        'variable {E : Type*} (x : E)',
        'theorem bound_le : 0 ≤ ‖x‖ := by sorry',
        'theorem bound_ge : ‖x‖ ≥ 0 := by sorry',
        'theorem opposite : ‖x‖ ≤ 0 := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    for (const goal of ['0 ≤ ‖a‖', '‖a‖ ≥ 0', '0 <= ‖a‖', '‖a‖ >= 0']) {
      const { results } = searchMathRetrievalCorpus(root, corpus, '', 5, `E : Type\na : E\n⊢ ${goal}`);
      expect(results.map(result => result.name).sort()).toEqual(['bound_ge', 'bound_le']);
      expect(results.every(result => result.application === undefined)).toBe(true);
    }
  });

  it('marks reversed equalities and equivalences with their Lean application direction', async () => {
    fs.writeFileSync(
      source,
      [
        'namespace Real',
        'theorem exp_log {x : ℝ} (h : 0 < x) : exp (log x) = x := by sorry',
        'theorem log_eq_log {x y : ℝ} (h : 0 < x) (hy : y = x) : log x = log y := by sorry',
        'end Real',
        'theorem Set.mem_union (s t : Set α) (x : α) : x ∈ s ∪ t ↔ x ∈ s ∨ x ∈ t := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const top = (goal: string) => searchMathRetrievalCorpus(root, corpus, '', 1, goal).results[0];
    const realContext = 'a b : ℝ\nh : 0 < a + b\n⊢ ';
    expect(top(realContext + 'a + b = Real.exp (Real.log (a + b))')).toMatchObject({
      qualifiedName: 'Real.exp_log',
      application: 'symm',
    });
    const forward = top(realContext + 'Real.exp (Real.log (a + b)) = a + b');
    expect(forward?.qualifiedName).toBe('Real.exp_log');
    expect(forward).not.toHaveProperty('application');
    expect(top('a b : ℝ\nh : 0 < b\nha : a = b\n⊢ Real.log a = Real.log b')).toMatchObject({
      qualifiedName: 'Real.log_eq_log',
      application: 'symm',
    });
    expect(top('x : α\na b : Set α\n⊢ x ∈ a ∨ x ∈ b ↔ x ∈ a ∪ b')).toMatchObject({
      qualifiedName: 'Set.mem_union',
      application: 'symm',
    });
  });

  it('retrieves a qualified short constant even when the source uses its unqualified name', async () => {
    fs.writeFileSync(
      source,
      [
        'namespace Real',
        'theorem exp_pos (x : ℝ) : 0 < exp x := by sorry',
        'theorem exp_wrong (x : ℝ) : exp x < 0 := by sorry',
        'end Real',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const { results } = searchMathRetrievalCorpus(root, corpus, '', 5, 'a : ℝ\n⊢ Real.exp a > 0');
    expect(results[0]?.qualifiedName).toBe('Real.exp_pos');
  });

  it('preserves the complement operator when set variables are renamed', async () => {
    fs.writeFileSync(
      source,
      [
        'variable {s : Set α} {x : α}',
        'theorem once : x ∈ sᶜ ↔ x ∉ s := by sorry',
        'theorem twice : x ∈ sᶜᶜ ↔ x ∈ s := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const names = (goal: string) =>
      searchMathRetrievalCorpus(root, corpus, '', 5, `A : Set α\ny : α\n⊢ ${goal}`).results.map(hit => hit.name);
    expect(names('y ∈ Aᶜ ↔ y ∉ A')).toEqual(['once']);
    expect(names('y ∈ Aᶜᶜ ↔ y ∈ A')).toEqual(['twice']);
    expect(names('y ∈ A ↔ y ∉ A')).toEqual([]);
  });

  it('distinguishes function order and an unapplied composition passed as an argument', async () => {
    fs.writeFileSync(
      source,
      [
        'namespace Sample',
        'theorem a_backward (x : ℝ) : second (first x) = x := by sorry',
        'theorem z_forward (x : ℝ) : first (second x) = x := by sorry',
        'theorem higher (op : (ℝ → ℝ) → ℝ → ℝ) (x : ℝ) : op (first ∘ second) x = x := by sorry',
        'end Sample',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const firstHit = (target: string) =>
      searchMathRetrievalCorpus(root, corpus, '', 1, `a b : ℝ\nh : (ℝ → ℝ) → ℝ → ℝ\n⊢ ${target}`).results[0];
    expect(firstHit('(Sample.first ∘ Sample.second) a = a')?.name).toBe('z_forward');
    expect(firstHit('(Sample.second ∘ Sample.first) a = a')?.name).toBe('a_backward');
    expect(firstHit('a + b = (Sample.first ∘ Sample.second) (a + b)')).toMatchObject({
      name: 'z_forward',
      application: 'symm',
    });
    expect(firstHit('h (Sample.first ∘ Sample.second) a = a')?.name).toBe('higher');
  });

  it('recalls absolute values across spellings and keeps their operands grouped', async () => {
    fs.writeFileSync(
      source,
      [
        'theorem named (x y : ℝ) : abs (x * y) = abs x * abs y := by sorry',
        'theorem bars (x y : ℝ) : |x * y| = |x| * |y| := by sorry',
        'theorem normed (x y : ℝ) : ‖x * y‖ = ‖x‖ * ‖y‖ := by sorry',
        'theorem localFn (abs : ℝ → ℝ) (x y : ℝ) : abs (x * y) = abs x * abs y := by sorry',
        'theorem grouped (x : ℝ) : |x ^ 2| = x ^ 2 := by sorry',
        'namespace Other',
        'def abs (x : ℝ) := x * x',
        'theorem _root_.otherSquare (x : ℝ) : abs (x ^ 2) = x ^ 2 := by sorry',
        'theorem explicitRoot (x : ℝ) : _root_.abs (x ^ 2) = x ^ 2 := by sorry',
        'end Other',
        'theorem afterNamespace (x : ℝ) : abs (x ^ 2) = x ^ 2 := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const search = (goal: string, extra = '') =>
      searchMathRetrievalCorpus(root, corpus, '', 8, `a b : ℝ\n${extra}⊢ ${goal}`).results;
    for (const goal of ['abs (a * b) = |a| * abs b', '|a * b| = |a| * |b|'])
      expect(
        search(goal)
          .map(hit => hit.name)
          .sort(),
      ).toEqual(['bars', 'named']);
    expect(search('abs a * |b| = |a * b|').map(hit => hit.application)).toEqual(['symm', 'symm']);
    expect(
      search('abs (a ^ 2) = a ^ 2')
        .map(hit => hit.name)
        .sort(),
    ).toEqual(['afterNamespace', 'explicitRoot', 'grouped']);
    for (const goal of [
      'abs a ^ 2 = a ^ 2',
      'f abs a = a ^ 2',
      'a ∣ b',
      '{x | x = a} = {x | x = b}',
      '(match a with | x => x) = (match b with | y => y)',
    ])
      expect(search(goal)).toEqual([]);
    expect(search('abs (a * b) = abs a * abs b', 'abs : ℝ → ℝ\n')).toEqual([]);
    expect(search('‖a * b‖ = ‖a‖ * ‖b‖').map(hit => hit.name)).toEqual(['normed']);
  });

  it('aligns set image names and notation without conflating other operations', async () => {
    fs.writeFileSync(
      source,
      [
        'theorem named (f : α → β) : Set.image f ∅ = ∅ := by sorry',
        "theorem written (f : α → β) : f '' ∅ = ∅ := by sorry",
        "theorem inverse (f : α → β) : f ⁻¹' ∅ = ∅ := by sorry",
        'theorem finite (f : α → β) : Finset.image f ∅ = ∅ := by sorry',
        "theorem primed (f'' : α → β) : f'' ∅ = ∅ := by sorry",
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const search = (goal: string) => searchMathRetrievalCorpus(root, corpus, '', 5, `g : α → β\n⊢ ${goal}`).results;
    for (const goal of ["g '' ∅ = ∅", 'Set.image g ∅ = ∅'])
      expect(
        search(goal)
          .map(hit => hit.name)
          .sort(),
      ).toEqual(['named', 'written']);
    expect(search('Set.preimage g ∅ = ∅').map(hit => hit.name)).toEqual(['inverse']);
    for (const goal of ['Set.image g = ∅', 'Set.image g ∅ x = ∅', 'Finset.image g ∅ = ∅'])
      expect(search(goal).some(hit => hit.name === 'written' && hit.score >= 1500)).toBe(false);
  });

  it('normalizes inclusion in either spelling without reversing its meaning or changing strictness', async () => {
    fs.writeFileSync(
      source,
      [
        'variable {s t : Set α}',
        'theorem forward : s ∩ t ⊆ s := by sorry',
        'theorem reverse_spelling : s ⊇ s ∩ t := by sorry',
        'theorem opposite : s ⊆ s ∩ t := by sorry',
        'theorem strict (h : s ∩ t ≠ s) : s ∩ t ⊂ s := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    for (const goal of ['a ⊇ a ∩ b', 'a ∩ b ⊆ a', 'a ⊃ a ∩ b']) {
      const { results } = searchMathRetrievalCorpus(root, corpus, '', 5, `a b : Set α\n⊢ ${goal}`);
      expect(results.map(hit => hit.name).sort()).toEqual(
        goal.includes('⊃') ? ['strict'] : ['forward', 'reverse_spelling'],
      );
      expect(results.every(hit => hit.application === undefined)).toBe(true);
    }
    const locals = new Map([
      ['a', '$0'],
      ['b', '$1'],
    ]);
    const available = goalPremiseKeys('h : b ⊃ a', locals);
    for (const [premise, count] of [
      ['a ⊂ b', 1],
      ['b ⊂ a', 0],
      ['a ⊆ b', 0],
    ] as const) {
      expect(matchedGoalPremises(`candidate (h : ${premise}) : a ≠ b`, locals, available)).toBe(count);
    }
  });

  it('recalls a theorem for compound arguments and checks repeated occurrences of the same parameter', async () => {
    fs.writeFileSync(
      source,
      ['variable {E : Type*} (a b : E)', 'theorem triangle : ‖a + b‖ ≤ ‖a‖ + ‖b‖ := by sorry'].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const matches = (conclusion: string) =>
      searchMathRetrievalCorpus(root, corpus, '', 5, `E : Type\nx y z : E\n⊢ ${conclusion}`).results.map(
        result => result.name,
      );
    expect(matches('‖(x - y) + z‖ ≤ ‖x - y‖ + ‖z‖')).toEqual(['triangle']);
    expect(matches('‖(x - y) + z‖ ≤ ‖y - x‖ + ‖z‖')).toEqual([]);
  });

  it('ranks a specialized theorem by which operand satisfies its premise', async () => {
    fs.writeFileSync(
      source,
      [
        'namespace Real',
        'theorem left {a : ℝ} (ha : 0 ≤ a) (b : ℝ) : √(a * b) = √a * √b := by sorry',
        'theorem right (a) {b : ℝ} (hb : 0 ≤ b) : √(a * b) = √a * √b := by sorry',
        'end Real',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const rank = (hypothesis: string) =>
      searchMathRetrievalCorpus(
        root,
        corpus,
        '',
        5,
        `x y z t : ℝ\nh : ${hypothesis}\n⊢ √((x + y) * (z + t)) = √(x + y) * √(z + t)`,
      ).results.map(result => result.name);
    expect(rank('0 ≤ z + t').slice(0, 2)).toEqual(['right', 'left']);
    expect(rank('0 ≤ (x + y)').slice(0, 2)).toEqual(['left', 'right']);
    expect(rank('z + t >= 0').slice(0, 2)).toEqual(['right', 'left']);
  });

  it('uses facts projected from a conjunction only when they follow from the hypothesis', () => {
    const locals = new Map([['x', '$0']]);
    const matches = (hypothesis: string, premise = '0 < x') =>
      matchedGoalPremises(`lemmaName (h : ${premise}) : x = x`, locals, goalPremiseKeys(`h : ${hypothesis}`, locals));
    expect(matches('x < 1 ∧ (x > 0 ∧ x ≠ 2)')).toBe(1);
    expect(matches('0 < x ∧ x < 1', '0 < x ∧ x < 1')).toBe(1);
    for (const h of [
      '0 < x ∨ x < 1',
      'p → 0 < x ∧ x < 1',
      'p ∨ 0 < x ∧ x < 1',
      '∀ n, 0 < x ∧ n < x',
      '¬ (0 < x ∧ x < 1)',
      'x < 0 ∧ x < 1',
      'x >= 0',
    ]) {
      expect(matches(h), h).toBe(0);
    }
  });

  it('finds a notation-only goal using multiline variables and ranks concrete type mismatches lower', async () => {
    fs.writeFileSync(
      source,
      [
        'namespace MeasureTheory',
        'variable {α F : Type*} [OuterMeasureClass F α]',
        '  {μ : F} {s t : Set α}',
        'open scoped ENNReal',
        'theorem measure_union_le : μ (s ∪ t) ≤ μ s + μ t := by sorry',
        'theorem finite_measure_union_le (m : FiniteMeasure α) : m (s ∪ t) ≤ m s + m t := by sorry',
        'end MeasureTheory',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const goal =
      'α : Type\ninst : MeasurableSpace α\na b : Set α\nν : MeasureTheory.Measure α\n⊢ ν (a ∪ b) ≤ ν a + ν b';
    const { results } = searchMathRetrievalCorpus(root, corpus, '', 5, goal);
    expect(results.map(item => item.name)).toEqual(['measure_union_le', 'finite_measure_union_le']);
    expect(results[0].sourceContext).toBe(
      'variable {α F : Type*} [OuterMeasureClass F α]\n  {μ : F} {s t : Set α}\nopen scoped ENNReal',
    );
  });

  it('ignores parentheses around whole comparison operands but keeps nested operators grouped', async () => {
    fs.writeFileSync(
      source,
      [
        'theorem grouped (s t u : Set α) : ((s ∩ (t ∪ u))) ⊆ (s) := by sorry',
        'theorem other (s t u : Set α) : s ∩ t ∪ u ⊆ s := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const names = (target: string) =>
      searchMathRetrievalCorpus(root, corpus, '', 5, `a b c : Set α\n⊢ ${target}`).results.map(hit => hit.name);
    expect(names('a ∩ (b ∪ c) ⊆ a')).toEqual(['grouped']);
    expect(names('(a) ⊇ ((a ∩ (b ∪ c)))')).toEqual(['grouped']);
    expect(names('(a ∩ b ∪ c) ⊆ (a)')).toEqual(['other']);
  });

  it('matches redundant set intersection parentheses and keeps grouping that changes meaning', async () => {
    fs.writeFileSync(
      source,
      [
        'variable {s t u : Set α}',
        'theorem inter_union : s ∩ (t ∪ u) = s ∩ t ∪ s ∩ u := by sorry',
        'theorem different : s ∩ (t ∪ u) = s ∩ (t ∪ s) ∩ u := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const goal = 'a b c : Set α\n⊢ a ∩ (b ∪ c) = (a ∩ b) ∪ (a ∩ c)';
    expect(searchMathRetrievalCorpus(root, corpus, '', 5, goal).results.map(item => item.name)).toEqual([
      'inter_union',
    ]);
  });

  it('matches renamed integral indices without treating an outside variable as bound by the integral', async () => {
    fs.writeFileSync(
      source,
      [
        'variable {μ : Measure α}',
        'theorem integral_comm (f : α → ℝ) (a : ℝ) : (∫ t, f t ∂μ) + a = a + ∫ t, f t ∂μ := by sorry',
        'theorem different (f : α → ℝ) (a b : ℝ) : (∫ t, f t ∂μ) + a = b + ∫ t, f t ∂μ := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const goal = 'ν : Measure α\ng : α → ℝ\nx : ℝ\n⊢ (∫ x, g x ∂ν) + x = x + ∫ z, g z ∂ν';
    expect(searchMathRetrievalCorpus(root, corpus, '', 5, goal).results.map(item => item.name)).toEqual([
      'integral_comm',
    ]);
  });

  // This fixture substitutes its invented Mathlib snapshot through a TS module spy.
  it.skipIf(Boolean(nativeProcess))(
    'searches the additive statement and reports the original file location for a generated theorem',
    async () => {
      const module = 'Mathlib.Algebra.Order.Archimedean';
      const original = 'lemma norm_mul_le (a b : G) : ‖a * b‖ ≤ ‖a‖ + ‖b‖ := by sorry';
      const generatedType = '∀ {E : Type u} [inst : SeminormedAddGroup E] (a b : E), ‖a + b‖ ≤ ‖a‖ + ‖b‖';
      fs.writeFileSync(source, original);
      vi.spyOn(additiveIndex, 'mathlibAdditiveTheorems').mockImplementation((_revision, actualModule, hash) =>
        actualModule === module && hash === mathDigest(original)
          ? [{ from: 'norm_mul_le', name: 'norm_add_le', type: generatedType }]
          : undefined,
      );
      const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
      const name = searchMathRetrievalCorpus(root, corpus, 'norm_add_le', 1).results[0];
      const goal = 'E : Type u\ninst : SeminormedAddGroup E\nx y : E\n⊢ ‖x + y‖ ≤ ‖x‖ + ‖y‖';
      const byGoal = searchMathRetrievalCorpus(root, corpus, '', 1, goal).results[0];
      expect(name).toMatchObject({
        qualifiedName: 'norm_add_le',
        sourceModule: module,
        sourceLine: 1,
        sourceHeader: 'norm_mul_le (a b : G) : ‖a * b‖ ≤ ‖a‖ + ‖b‖',
        generation: { from: 'norm_mul_le', type: generatedType, typeTruncated: false },
      });
      expect(byGoal?.generation).toEqual(name.generation);
    },
  );

  it('matches renamed sum indices while preserving the summation set and free variables', async () => {
    fs.writeFileSync(
      source,
      [
        'variable {s t : Finset ℕ} {f : ℕ → ℕ} {n : ℕ}',
        'theorem sum_mul : (∑ i ∈ s, f i) * f n = ∑ i ∈ s, f i * f n := by sorry',
        'theorem other_set : (∑ i ∈ s, f i) * f n = ∑ i ∈ t, f i * f n := by sorry',
        'theorem captured_index : (∑ i ∈ s, f i) * f n = ∑ i ∈ s, f i * f i := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const goal = 'u : Finset ℕ\ng : ℕ → ℕ\nx : ℕ\n⊢ (∑ x ∈ u, g x) * g x = ∑ y ∈ u, g y * g x';
    expect(searchMathRetrievalCorpus(root, corpus, '', 5, goal).results.map(item => item.name)).toEqual(['sum_mul']);
  });

  it.each([
    ['(hz : ∀ i ∈ s, f i = 0) : ∑ i ∈ s, f i = ∑ i ∈ t, f i'],
    [': ∀ (hz : ∀ i ∈ s, f i = 0), ∑ i ∈ s, f i = ∑ i ∈ t, f i'],
    [': (∀ i ∈ s, f i = 0) → ∑ i ∈ s, f i = ∑ i ∈ t, f i'],
  ])(
    'ranks the theorem with an available premise ahead of an identical conclusion with a different premise (%s)',
    async usableHeader => {
      fs.writeFileSync(
        source,
        [
          'variable {s t : Finset ℕ} {f : ℕ → ℕ}',
          'variable (unused : ∀ i ∈ s, f i = 0)',
          'theorem a_other (hz : ∀ i ∈ t, f i = 0) : ∑ i ∈ s, f i = ∑ i ∈ t, f i := by sorry',
          `theorem z_available ${usableHeader} := by sorry`,
        ].join('\n'),
      );
      const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
      const context = 'a b : Finset ℕ\ng : ℕ → ℕ\n';
      const conclusion = '⊢ ∑ k ∈ a, g k = ∑ k ∈ b, g k';
      const rank = (premise: string) =>
        searchMathRetrievalCorpus(root, corpus, '', 5, context + premise + conclusion).results.map(item => item.name);
      expect(rank('h : ∀ j ∈ a,\n  g j = 0\n')).toEqual(['z_available', 'a_other']);
      expect(rank('h : ∀ j ∈ b, g j = 0\n')).toEqual(['a_other', 'z_available']);
    },
  );

  it('prefers a parametric inverse theorem for a goal over an abstract group', async () => {
    fs.writeFileSync(
      source,
      [
        'variable {G : Type*} [DivisionMonoid G]',
        'theorem general (a b : G) : (a * b)⁻¹ = b⁻¹ * a⁻¹ := by sorry',
        'theorem concrete (a b : Matrix n n ℚ) : (a * b)⁻¹ = b⁻¹ * a⁻¹ := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const goal = 'E : Type\ninst : Group E\nx y : E\n⊢ (x * y)⁻¹ = y⁻¹ * x⁻¹';
    expect(searchMathRetrievalCorpus(root, corpus, '', 5, goal).results.map(item => item.name)).toEqual([
      'general',
      'concrete',
    ]);
  });

  it('does not invent named declarations from deriving instance or consume the next theorem', async () => {
    fs.writeFileSync(
      source,
      [
        'deriving instance Infinite for FreeRing, FreeCommRing',
        'namespace Derived',
        'theorem retained : True := by trivial',
        'deriving /- a multiline command -/',
        '  instance Nontrivial, Add, Sub',
        '  for ENat',
        'theorem nextRetained (n : Nat := 0) : n = n := by rfl',
        'end Derived',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    expect(searchMathRetrievalCorpus(root, corpus, 'Infinite').results).toEqual([]);
    expect(searchMathRetrievalCorpus(root, corpus, 'Nontrivial').results).toEqual([]);
    expect(searchMathRetrievalCorpus(root, corpus, 'Derived.retained').results[0]).toMatchObject({
      qualifiedName: 'Derived.retained',
      sourceLine: 3,
      sourceHeader: 'retained : True',
    });
    expect(searchMathRetrievalCorpus(root, corpus, 'Derived.nextRetained').results).toEqual([
      expect.objectContaining({
        qualifiedName: 'Derived.nextRetained',
        sourceLine: 7,
        sourceHeader: 'nextRetained (n : Nat := 0) : n = n',
      }),
    ]);
  });

  it('preserves ordinary named instances and deriving text inside comments or string values', async () => {
    fs.writeFileSync(
      source,
      [
        '/- deriving instance hidden for Type -/',
        'def text : String := "deriving instance pretend for String"',
        'instance named : Inhabited Nat := ⟨0⟩',
        'theorem after : True := by trivial',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const matches = searchMathRetrievalCorpus(root, corpus, 'named').results;
    expect(matches).toEqual([
      expect.objectContaining({
        name: 'named',
        sourceLine: 3,
        sourceHeader: 'named : Inhabited Nat',
        kind: 'instance',
      }),
    ]);
    expect(searchMathRetrievalCorpus(root, corpus, 'after').results).toEqual([
      expect.objectContaining({ name: 'after', sourceLine: 4, sourceHeader: 'after : True' }),
    ]);
  });

  it('ranks by the goal conclusion and types independently of local variable names', async () => {
    fs.writeFileSync(
      source,
      [
        'lemma bound_a_nat (x y : Nat) (h : x ≤ y) : x ≤ y := by sorry',
        'lemma bound_b_eq (x y : Real) (h : x = y) : x = y := by sorry',
        'lemma bound_c_real (x y : Real) (h : x ≤ y) : x ≤ y := by sorry',
        'lemma bound_d_exists (x y : Real) : ∃ z : Real, z ≤ y := by sorry',
        'lemma bound_z_helper (x y : Real) (bound_b_eq : True) : x ≤ y := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const goal = 'u v : ℝ\nh : u ≤ v\n⊢ u ≤ v';
    expect(searchMathRetrievalCorpus(root, corpus, 'bound').results[0].name).toBe('bound_a_nat');
    const ranked = searchMathRetrievalCorpus(root, corpus, 'bound', 15, goal);
    expect(ranked.results[0].name).toBe('bound_c_real');
    expect(
      searchMathRetrievalCorpus(root, corpus, 'bound', 15, 'left right : ℝ\nhyp : left ≤ right\n⊢ left ≤ right'),
    ).toEqual(ranked);
    expect(searchMathRetrievalCorpusBatch(root, corpus, ['bound', 'bound_b_eq'], 15, goal).queries[0]).toEqual(ranked);
    expect(searchMathRetrievalCorpus(root, corpus, 'bound_b_eq', 15, goal).results[0].name).toBe('bound_b_eq');
    for (const invalid of ['', ' ', 'x\0y', 'α'.repeat(8001)])
      expect(() => searchMathRetrievalCorpus(root, corpus, 'bound', 15, invalid)).toThrow('math_search_invalid_goal');
    fs.appendFileSync(source, '\n-- changed');
    expect(() => searchMathRetrievalCorpus(root, corpus, 'bound', 15, goal)).toThrow('math_corpus_source_changed');
  });

  it.each(['u v : ℝ\n⊢ u ≤ v', 'u v : ℝ\n⊢ ((u ≤ v))', '⊢ ∀ (u v : ℝ), (u ≤ v)', 'u v : ℝ\n⊢ True → (u ≤ v)'])(
    'ranks the conclusion independently of existential hypotheses and outer wrappers: %s',
    async goal => {
      fs.writeFileSync(
        source,
        [
          'variable (w : Real) (h : ∃ n : Nat, n = n)',
          'lemma compare_a_exists : ∃ n : Nat, n = n := by sorry',
          'lemma compare_b_order (x y : Real) : ((x ≤ y)) := by sorry',
          'lemma compare_c_eq (x y : Real) : x = y := by sorry',
        ].join('\n'),
      );
      const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
      expect(searchMathRetrievalCorpus(root, corpus, 'compare', 15, goal).results[0].name).toBe('compare_b_order');
    },
  );

  it.each([
    ['∃ witness : Nat, witness = witness → witness = witness', 'choice_b_exists'],
    ['∀ (witness : Nat), witness = witness', 'choice_a_eq'],
    ['¬ (u = v)', 'choice_c_not'],
    ['u = v ↔ u ≤ v', 'choice_d_iff'],
  ])('recognizes a wrapped quantified or logical conclusion: %s', async (target, expected) => {
    fs.writeFileSync(
      source,
      [
        'lemma choice_a_eq (x y : Nat) : x = y := by sorry',
        'lemma choice_b_exists : (∃ n : Nat, n = n → n = n) := by sorry',
        'lemma choice_c_not (x y : Nat) : (¬ (x = y)) := by sorry',
        'lemma choice_d_iff (x y : Nat) : (x = y ↔ x ≤ y) := by sorry',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    expect(searchMathRetrievalCorpus(root, corpus, 'choice', 15, `u v : Nat\n⊢ (${target})`).results[0].name).toBe(
      expected,
    );
  });

  it('tracks nested namespaces, sections and root names while ignoring scope commands in comments and strings', async () => {
    const lines = [
      'namespace A.B -- comment',
      'section Local',
      'noncomputable section',
      'public section',
      '/- namespace Hidden\n/- nested -/ end Hidden -/',
      'namespace Ξ',
      'def message : String := "namespace Fake\nend Ξ"',
      'lemma step : True := by trivial',
      'lemma _root_.Global.step : True := by trivial',
      'end Ξ',
      'end',
      'end',
      'end Local',
      'lemma step : True := by trivial',
      'end A.B',
      'namespace Other',
      'lemma step : True := by trivial',
      'end Other',
      'lemma top : True := by trivial',
    ];
    const contents = lines.join('\r\n');
    fs.writeFileSync(source, contents);
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const nested = searchMathRetrievalCorpus(root, corpus, 'A.B.Ξ.step');
    expect(nested.results).toHaveLength(1);
    expect(nested.results[0].sourceLine).toBe(contents.slice(0, contents.indexOf('lemma step')).split('\n').length);
    for (const name of ['A.B.step', 'Global.step', 'Other.step', 'top']) {
      const result = searchMathRetrievalCorpus(root, corpus, name);
      expect(result.results[0].qualifiedName).toBe(name);
    }
    expect(searchMathRetrievalCorpus(root, corpus, 'Fake.step').results).toEqual([]);
    expect(searchMathRetrievalCorpus(root, corpus, 'Hidden.step').results).toEqual([]);
  });

  it('fails closed when any frozen source changes, even an unrelated declaration', async () => {
    const other = path.join(path.dirname(source), 'Other.lean');
    fs.writeFileSync(other, 'lemma unrelated : True := by trivial');
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    fs.appendFileSync(other, '\n-- changed');
    expect(() => searchMathRetrievalCorpus(root, corpus, 'exists_lt_nsmul')).toThrow('math_corpus_source_changed');
  });

  it('validates UTF-8 when no source output is requested', async () => {
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const bytes = Buffer.from([0xff]);
    fs.writeFileSync(source, bytes);
    corpus.sources[0].identity = { ...corpus.sources[0].identity, bytes: bytes.length, sha256: mathDigest(bytes) };
    expect(() => assertMathRetrievalCorpus(root, corpus)).toThrow(TypeError);
  });

  it('skips parsing unrelated sources while still verifying their frozen content', async () => {
    const unrelated = 'lemma unrelated : True := by trivial';
    const other = path.join(path.dirname(source), 'Other.lean');
    fs.writeFileSync(other, unrelated);
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const inspect = vi.spyOn(verifier, 'inspectLeanDeclarations');
    const reads = vi.spyOn(fs, 'openSync');
    expect(searchMathRetrievalCorpus(root, corpus, 'Order.exists_lt_nsmul').results[0].qualifiedName).toBe(
      'Order.exists_lt_nsmul',
    );
    if (!nativeProcess) expect(inspect).toHaveBeenCalledTimes(1);
    if (!nativeProcess) expect(inspect).not.toHaveBeenCalledWith(unrelated);
    if (!nativeProcess) expect(reads.mock.calls.some(call => call[0] === other)).toBe(true);
    fs.appendFileSync(other, '\n-- changed');
    expect(() => searchMathRetrievalCorpus(root, corpus, 'Order.exists_lt_nsmul')).toThrow(
      'math_corpus_source_changed',
    );
  });

  it('returns active variable and open context, excluding ended sections and comments', async () => {
    fs.writeFileSync(
      source,
      'open scoped BigOperators\nnamespace Finset\nvariable {α : Type*}\nsection Local\n' +
        'variable [OrderedAddCommMonoid α]\nvariable (f :\n  α → α)\n' +
        '/- variable (fake : False) -/\nlemma sum_bound : True := by trivial\nend Local\n' +
        'lemma outside : True := by trivial\nend Finset\nlemma global : True := by trivial\n',
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const local = searchMathRetrievalCorpus(root, corpus, 'Finset.sum_bound').results[0];
    expect(local.sourceContext).toContain('open scoped BigOperators');
    expect(local.sourceContext).toContain('variable {α : Type*}');
    expect(local.sourceContext).toContain('variable [OrderedAddCommMonoid α]');
    expect(local.sourceContext).toContain('α → α)');
    expect(local.sourceContext).not.toContain('fake');
    const outside = searchMathRetrievalCorpus(root, corpus, 'Finset.outside').results[0];
    expect(outside.sourceContext).toContain('variable {α : Type*}');
    expect(outside.sourceContext).not.toContain('OrderedAddCommMonoid');
    expect(searchMathRetrievalCorpus(root, corpus, 'global').results[0].sourceContext).toBe('open scoped BigOperators');
  });

  it('finds inherited section assumptions and ranks explicit header matches first', async () => {
    fs.writeFileSync(
      source,
      [
        'namespace Bounds',
        'section Ordered',
        'variable {α : Type*}',
        'variable [LinearOrderedRing α]',
        'lemma inherited_bound (x y : α) : x ≤ y → x ≤ y := by sorry',
        'end Ordered',
        'lemma explicit_bound {α : Type*} [LinearOrderedRing α] (x y : α) : x ≤ y → x ≤ y := by sorry',
        '/- variable [LinearOrderedRing Fake] -/',
        'lemma outside_bound : True := by trivial',
        'lemma body_bound : True := by',
        '  -- LinearOrderedRing appears only in the proof',
        '  trivial',
        'end Bounds',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const queries = ['LinearOrderedRing bound', 'LinearOrderedRing inherited_bound'];
    const batch = searchMathRetrievalCorpusBatch(root, corpus, queries);
    expect(batch.queries[0].results.map(item => item.name)).toEqual(['explicit_bound', 'inherited_bound']);
    expect(batch.queries[1].results[0]).toMatchObject({
      qualifiedName: 'Bounds.inherited_bound',
      sourceContext: 'variable {α : Type*}\nvariable [LinearOrderedRing α]',
    });
    expect(batch.queries).toEqual(queries.map(query => searchMathRetrievalCorpus(root, corpus, query)));
    expect(
      searchMathRetrievalCorpus(root, corpus, 'LinearOrderedRing bound', 15, 'u v : Real\n⊢ u ≤ v').totalMatches,
    ).toBe(2);
  });

  it('finds scoped notation context without leaking ended scopes into later declarations', async () => {
    fs.writeFileSync(
      source,
      [
        'section Sums',
        'open scoped BigOperators',
        'lemma inside_sum : True := by trivial',
        'end Sums',
        'lemma outside_sum : True := by trivial',
      ].join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    expect(searchMathRetrievalCorpus(root, corpus, 'BigOperators sum').results.map(item => item.name)).toEqual([
      'inside_sum',
    ]);
  });

  it('shares source verification across queries while keeping single-query results and bounds', async () => {
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const queries = ['exists_lt_nsmul', 'Order.helper', 'not_found', '  ORDER.EXISTS_LT_NSMUL  ', 'exists_lt_nsmul'];
    const expected = queries.map(query => searchMathRetrievalCorpus(root, corpus, query));
    const reads = vi.spyOn(fs, 'openSync');
    const result = searchMathRetrievalCorpusBatch(root, corpus, queries);
    expect(result.queries).toEqual(expected);
    expect(result.queries[0].results[0]).not.toBe(result.queries[4].results[0]);
    if (!nativeProcess) expect(reads.mock.calls.filter(call => call[0] === source)).toHaveLength(1);
    for (const queries of [[], Array(9).fill('helper')])
      expect(() => searchMathRetrievalCorpusBatch(root, corpus, queries)).toThrow('math_search_invalid_queries');
    expect(() => searchMathRetrievalCorpusBatch(root, corpus, ['helper', '---'])).toThrow('math_search_invalid_query');
  });

  it('reuses authenticated declaration hints across processes and rebuilds altered caches', async () => {
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const cache = {
      directory: path.join(root, 'index'),
      implementation: mathDigest('fixture-parser'),
      secret: 'fixture-key',
    };
    const inspect = vi.spyOn(verifier, 'inspectLeanDeclarations');
    const lookup = () => searchMathRetrievalCorpus(root, corpus, 'exists_lt_nsmul', 15, undefined, cache);
    const expected = lookup();
    if (!nativeProcess) expect(inspect).toHaveBeenCalledOnce();
    inspect.mockClear();
    expect(lookup()).toEqual(expected);
    if (!nativeProcess) expect(inspect).not.toHaveBeenCalled();
    const file = path.join(cache.directory, fs.readdirSync(cache.directory)[0]);
    const stat = fs.statSync(file);
    const corpusFile = path.join(root, 'corpus.json');
    fs.writeFileSync(corpusFile, JSON.stringify(corpus));
    const script = `import fs from 'node:fs'; import { searchMathRetrievalCorpus } from './src/math/mathRetrievalCorpus.ts';
      const [root, file, cache] = process.argv.slice(1);
      console.log(JSON.stringify(searchMathRetrievalCorpus(root, JSON.parse(fs.readFileSync(file, 'utf8')), 'exists_lt_nsmul', 15, undefined, JSON.parse(cache))));`;
    const child = spawnSync('bun', ['-e', script, root, corpusFile, JSON.stringify(cache)], {
      encoding: 'utf8',
      timeout: 10_000,
      maxBuffer: 32_000,
    });
    expect(child.status, child.stderr).toBe(0);
    expect(JSON.parse(child.stdout)).toEqual(expected);
    expect(fs.statSync(file)).toMatchObject({ ino: stat.ino, mtimeMs: stat.mtimeMs });
    const changed = JSON.parse(fs.readFileSync(file, 'utf8'));
    changed.payload = changed.payload.replaceAll('exists_lt_nsmul', 'forged_name');
    fs.writeFileSync(file, JSON.stringify(changed));
    expect(lookup()).toEqual(expected);
    if (!nativeProcess) expect(inspect).toHaveBeenCalledOnce();
    inspect.mockClear();
    expect(
      searchMathRetrievalCorpus(root, corpus, 'exists_lt_nsmul', 15, undefined, {
        ...cache,
        implementation: mathDigest('updated-parser'),
      }),
    ).toEqual(expected);
    if (!nativeProcess) expect(inspect).toHaveBeenCalledOnce();
    fs.appendFileSync(source, '\n-- changed');
    expect(lookup).toThrow('math_corpus_source_changed');
  });

  it('caps the entire batch in bytes and marks shortened variable context', async () => {
    fs.writeFileSync(
      source,
      `variable (${Array(1000).fill('α').join(' ')} : Type)\n` +
        Array.from({ length: 50 }, (_, index) => `lemma bounded_${index} : True := by sorry`).join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const batch = searchMathRetrievalCorpusBatch(root, corpus, Array(8).fill('bounded'), 64);
    expect(batch.queries.every(query => query.truncated && query.totalMatches === 50)).toBe(true);
    expect(batch.queries[0].results[0].contextTruncated).toBe(true);
    expect(Buffer.byteLength(JSON.stringify(batch))).toBeLessThanOrEqual(24_000);
  });

  it('keeps late exact matches and lexical order across large candidate pools', async () => {
    const names = Array.from({ length: 160 }, (_, index) => `needle_${String(index).padStart(3, '0')}`);
    fs.writeFileSync(
      source,
      names
        .toReversed()
        .map(name => `lemma ${name} : True := by trivial`)
        .join('\n'),
    );
    fs.writeFileSync(
      path.join(path.dirname(source), 'ZLast.lean'),
      'lemma needle : True := by trivial\nlemma helper (needle : True) : True := by trivial',
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const expected = ['needle', ...names, 'helper'];
    for (const limit of [1, 15, 64]) {
      for (const goal of [undefined, '⊢ True']) {
        const result = searchMathRetrievalCorpus(root, corpus, 'needle', limit, goal);
        expect(result.totalMatches).toBe(expected.length);
        expect(result.results.map(item => item.name)).toEqual(expected.slice(0, result.results.length));
        expect(result.results.length).toBeGreaterThan(0);
        expect(result.results.length).toBeLessThanOrEqual(limit);
        expect(result.truncated).toBe(true);
      }
    }
    const batch = searchMathRetrievalCorpusBatch(root, corpus, Array(8).fill('needle'), 64);
    for (const result of batch.queries) {
      expect(result.totalMatches).toBe(expected.length);
      expect(result.results.map(item => item.name)).toEqual(expected.slice(0, result.results.length));
    }
    expect(Buffer.byteLength(JSON.stringify(batch))).toBeLessThanOrEqual(24_000);
  });

  it('preserves module ordering and the earliest declarations when ranking keys tie', async () => {
    const names = Array.from({ length: 100 }, (_, index) => `Scope_${index}`);
    fs.writeFileSync(
      source,
      names.map(name => `namespace ${name}\nlemma shared : True := by trivial\nend ${name}`).join('\n'),
    );
    fs.writeFileSync(
      path.join(path.dirname(source), 'AFirst.lean'),
      'namespace First\nlemma shared : True := by trivial\nend First',
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const expected = ['First.shared', ...names.map(name => `${name}.shared`)];
    for (const limit of [1, 15, 64]) {
      const result = searchMathRetrievalCorpus(root, corpus, 'shared', limit);
      expect(result.totalMatches).toBe(expected.length);
      expect(result.results.map(item => item.qualifiedName)).toEqual(expected.slice(0, result.results.length));
    }
  });

  it('preserves the frozen identity when packages move into a linked shared cache', async () => {
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const packages = path.join(root, '.lake/packages');
    const cache = `${root}.cache`;
    fs.renameSync(packages, cache);
    fs.symlinkSync(cache, packages, 'dir');
    expect(await createMathRetrievalCorpus(root, ['mathlib'])).toEqual(corpus);
    const result = searchMathRetrievalCorpus(root, corpus, 'exists_lt_nsmul');
    expect(result.results[0].sourceFile).toBe('.lake/packages/mathlib/Mathlib/Algebra/Order/Archimedean.lean');
    fs.appendFileSync(path.join(cache, 'mathlib/Mathlib/Algebra/Order/Archimedean.lean'), '\n-- changed');
    expect(() => searchMathRetrievalCorpus(root, corpus, 'exists_lt_nsmul')).toThrow('math_corpus_source_changed');
  });

  it('still rejects links inside a package, even when the linked content has the same hash', async () => {
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const external = path.join(root, 'external.lean');
    fs.renameSync(source, external);
    fs.symlinkSync(external, source);
    expect(() => searchMathRetrievalCorpus(root, corpus, 'exists_lt_nsmul')).toThrow('math_corpus_symlink');
  });

  it('bounds query, result count and serialized output while marking shortened headers', async () => {
    fs.writeFileSync(
      source,
      Array.from(
        { length: 50 },
        (_, index) => `lemma bounded_${index} (x : Nat) : ${'And True '.repeat(150)}True := by sorry`,
      ).join('\n'),
    );
    const corpus = await createMathRetrievalCorpus(root, ['mathlib']);
    const result = searchMathRetrievalCorpus(root, corpus, 'bounded', 64);
    expect(result.totalMatches).toBe(50);
    expect(result.truncated).toBe(true);
    expect(result.results.length).toBeGreaterThan(0);
    expect(result.results[0].headerTruncated).toBe(true);
    expect(Buffer.byteLength(JSON.stringify(result))).toBeLessThanOrEqual(24_000);
    expect(searchMathRetrievalCorpus(root, corpus, 'bounded', 1).results).toHaveLength(1);
    for (const limit of [0, 65, 1.5])
      expect(() => searchMathRetrievalCorpus(root, corpus, 'bounded', limit)).toThrow('math_search_invalid_limit');
    for (const query of ['', '---', 'a'.repeat(257)])
      expect(() => searchMathRetrievalCorpus(root, corpus, query)).toThrow('math_search_invalid_query');
  });

  it('exposes lookup through the CLI and rejects a changed corpus identity', async () => {
    const corpus = path.join(root, 'corpus.json');
    fs.writeFileSync(corpus, JSON.stringify(await createMathRetrievalCorpus(root, ['mathlib'])));
    const args = [
      path.resolve('bin/math.ts'),
      'search-lean',
      '--workspace',
      root,
      '--corpus',
      corpus,
      '--query',
      'exists_lt_nsmul',
      '--sha256',
      mathDigest(fs.readFileSync(corpus)),
    ];
    const options = {
      encoding: 'utf8' as const,
      timeout: 10_000,
      maxBuffer: 32_000,
      env: { ...process.env, DEEPSCIENTIST_FINANCE_RECEIPT_SECRET: 'fixture-cli-index' },
    };
    const result = spawnSync('bun', args, options);
    expect(result.status).toBe(0);
    expect(JSON.parse(result.stdout).results[0]).toMatchObject({
      name: 'exists_lt_nsmul',
      qualifiedName: 'Order.exists_lt_nsmul',
      sourceLine: 3,
    });
    const index = path.join(root, 'retrieval-index');
    const cached = fs.existsSync(index)
      ? fs.readdirSync(index).map(name => ({ file: path.join(index, name), stat: fs.statSync(path.join(index, name)) }))
      : [];
    if (['out/main/agent-tools/search-lean.mjs', 'out/main/search-lean.js'].some(file => fs.existsSync(file)))
      expect(cached).toHaveLength(1);
    const batch = spawnSync('bun', [...args, '--query', 'Order.helper'], options);
    expect(batch.status).toBe(0);
    expect(JSON.parse(batch.stdout).queries.map((query: { query: string }) => query.query)).toEqual([
      'exists_lt_nsmul',
      'Order.helper',
    ]);
    for (const { file, stat } of cached)
      expect(fs.statSync(file)).toMatchObject({ ino: stat.ino, mtimeMs: stat.mtimeMs });
    const goal = 'a b : Nat\n⊢ ∃ n : Nat, a < n * b';
    const ranked = spawnSync('bun', [...args, '--goal', goal], {
      encoding: 'utf8',
      timeout: 10_000,
      maxBuffer: 32_000,
    });
    expect(ranked.status).toBe(0);
    expect(JSON.parse(ranked.stdout)).toEqual(
      searchMathRetrievalCorpus(root, JSON.parse(fs.readFileSync(corpus, 'utf8')), 'exists_lt_nsmul', 15, goal),
    );
    fs.appendFileSync(corpus, '\n');
    const changed = spawnSync('bun', args, { encoding: 'utf8', timeout: 10_000, maxBuffer: 32_000 });
    expect(changed.status).toBe(1);
    expect(changed.stdout).toBe('');
    expect(changed.stderr).toContain('math_corpus_identity_changed');
  });

  it('defaults to the nested worker project and its local corpus', async () => {
    const project = path.join(root, 'generated/problem');
    fs.mkdirSync(project, { recursive: true });
    for (const file of ['.lake', 'lean-toolchain', 'lake-manifest.json'])
      fs.renameSync(path.join(root, file), path.join(project, file));
    writeWorkerProject(root, 'generated/problem');
    const corpus = path.join(project, '.lake/retrieval-corpus.json');
    fs.writeFileSync(corpus, JSON.stringify(await createMathRetrievalCorpus(project, ['mathlib'])));
    const args = [path.resolve('scripts/mathematics/searchLean.ts'), '--query', 'exists_lt_nsmul'];
    const env = {
      ...process.env,
      DEEPSCIENTIST_MATH_ENV_FILE: path.join(root, 'absent.env'),
      DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS: undefined,
      DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256: undefined,
    };
    const options = { cwd: root, env, encoding: 'utf8' as const, timeout: 10_000 };
    const result = spawnSync('bun', args, options);
    expect(result.status, result.stderr).toBe(0);
    expect(JSON.parse(result.stdout).results[0].qualifiedName).toBe('Order.exists_lt_nsmul');

    const missing = path.join(root, 'missing-corpus.json');
    const explicit = spawnSync('bun', [...args, '--corpus', missing], options);
    expect(explicit.status).toBe(1);
    expect(explicit.stderr).toContain('missing-corpus.json');
    const configured = spawnSync('bun', args, {
      ...options,
      env: { ...env, DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS: missing },
    });
    expect(configured.status).toBe(1);
    expect(configured.stderr).toContain('missing-corpus.json');

    const outside = spawnSync('bun', args, { ...options, cwd: project });
    expect(outside.status).toBe(1);
    expect(outside.stderr).toContain('--workspace, --corpus and at least one --query or --goal are required');
  });
});
