import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { canonicalMathProblemStatementPayloads, type MathProblemContract } from '../src/math/contracts';
import { certificateSlotFiles } from '../src/math/certificateSlots';
import { LEAN_EVAL_BENCHMARK_COMMIT } from '../src/math/leanEvalCatalogAdapter';
import { hashMathFormalSourceDeclaration } from '../src/math/leanSource';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { theoryModuleFiles, theoryModuleSource } from '../src/math/theoryModules';
import { taskChanges } from '../src/solver/cooperativeProof';
import type { SolverRunState } from '../src/solver/archive';
import { buildResearchContext } from '../src/solver/modules/context';
import {
  assertSolverSources,
  commitSolverSources,
  git,
  readSolverProblem,
  solverProofImports,
  type SolverProblem,
} from '../src/solver/problem';
import type { CooperativeTask } from '../src/solver/tasks';
import { temporaryDirectory } from './helpers/files';
import { newestLeanBinary } from './helpers/lean';

const lean = newestLeanBinary();
const original = 'namespace Submission\ntheorem bound : 2 * 2 = 4 := by sorry\nend Submission\n';
const [t01, t02] = theoryModuleFiles(2);
const theory = (body: string, imports = '') =>
  `${imports}namespace Submission.Theory\n\n${body}\nend Submission.Theory\n`;
const squares = theory('def Sq.f (n : Nat) : Nat := n * n\n\ntheorem Sq.f_zero : Sq.f 0 = 0 := rfl\n');
const consumer = theory('theorem Sq.f_two : Sq.f 2 = 4 := rfl\n', 'import Submission.Theory.T01\n');
const proved = 'import Submission.Theory.T02\n' + original.replace('by sorry', 'by exact Submission.Theory.Sq.f_two');
const goal: CooperativeTask = {
  id: 'goal',
  kind: 'goal',
  objective: 'Close the bound',
  theoremName: 'Submission.bound',
  proofPath: 'Submission.lean',
  dependsOn: [],
  revision: 0,
};

describe('theory modules in owned slot files', () => {
  let directory: string, workspace: string, project: string, problem: SolverProblem;
  const write = (file: string, source: string) => fs.writeFileSync(path.join(project, file), source);

  beforeEach(() => {
    directory = temporaryDirectory('theory-modules-');
    workspace = path.join(directory, 'public');
    project = path.join(workspace, 'generated', 'p');
    fs.mkdirSync(path.join(project, 'Submission', 'Theory'), { recursive: true });
    for (const [file, source] of [
      ['Submission.lean', original],
      ['Challenge.lean', original],
      ['lean-toolchain', 'leanprover/lean4:v4.35.0-rc3\n'],
      ['lakefile.toml', 'name = "p"\n'],
      [t01, theoryModuleSource()],
      [t02, theoryModuleSource()],
    ])
      write(file!, source!);
    const payload = canonicalMathProblemStatementPayloads({
      informalStatement: 'Bound',
      formalStatement: original,
      assumptions: [],
    });
    const contract: MathProblemContract = {
      problemId: 'p',
      informalStatement: 'Bound',
      formalStatement: original,
      assumptions: [],
      knownTraps: [],
      acceptanceCriteria: ['The bound'],
      officialVerificationCommand: 'lake test',
      statementHash: mathDigest(payload.informal),
      leanStatementHash: mathDigest(payload.lean),
    };
    const receipt = {
      schema: 'deepscientist.mathematics.lean-eval-bootstrap-receipt.v1',
      receiptId: 'fixture',
      problemId: 'p',
      benchmarkCommit: LEAN_EVAL_BENCHMARK_COMMIT,
      catalogHash: 'a'.repeat(64),
      leaderboardSource: 'disabled',
      contract,
      workspaceRoot: workspace,
      projectRoot: project,
      activeProblemPath: path.join(workspace, 'active-problem.json'),
      createdAt: 1,
      trustedFiles: ['Challenge.lean', 'lakefile.toml', 'lean-toolchain'],
      solverOwnedFiles: ['Submission.lean', t01!, t02!],
      theoryModules: 2,
      publicObligations: [
        { name: 'Submission.bound', declarationHash: hashMathFormalSourceDeclaration(original, 'Submission.bound') },
      ],
    };
    fs.writeFileSync(receipt.activeProblemPath, JSON.stringify(receipt));
    git(workspace, ['init', '--quiet']);
    git(workspace, ['add', 'generated']);
    git(workspace, [
      '-c',
      'user.name=Fixture',
      '-c',
      'user.email=fixture@localhost',
      'commit',
      '--no-gpg-sign',
      '--quiet',
      '-m',
      'baseline',
    ]);
    fs.appendFileSync(path.join(workspace, '.git', 'info', 'exclude'), '\n/active-problem.json\n**/.lake/\n');
    problem = readSolverProblem(workspace, receipt.activeProblemPath);
  });
  afterEach(() => fs.rmSync(directory, { recursive: true, force: true }));

  it('keeps the namespace context frozen, allows imports between modules and records their declarations', () => {
    expect(problem.ownedFiles).toEqual(['Submission.lean', t01, t02]);
    expect(problem.declarations[t01!]).toEqual([]);
    expect(solverProofImports(problem, 'import Submission.Theory.T01\nimport Submission.Theory.T99\n')).toEqual([
      'Submission.Theory.T01',
    ]);
    write(t01!, squares);
    write(t02!, consumer);
    write('Submission.lean', proved);
    expect(() => assertSolverSources(problem, workspace)).not.toThrow();
    const commit = commitSolverSources(problem, workspace);

    const changes = taskChanges(problem, workspace, commit, goal, { seedCommit: problem.baseCommit });
    expect(changes.map(change => [change.file, change.name])).toEqual([
      ['Submission.lean', 'bound'],
      [t01, 'Sq.f'],
      [t01, 'Sq.f_zero'],
      [t02, 'Sq.f_two'],
    ]);
    write(t01!, 'import Submission.Theory.T02\n' + squares);
    expect(() => assertSolverSources(problem, workspace)).toThrow('math_local_module_import_cycle');
    for (const changed of [
      'open Nat\n' + squares,
      squares.replace('namespace Submission.Theory', 'namespace Other'),
      theory('namespace Sq\ntheorem g : True := trivial\nend Sq\n'),
    ]) {
      write(t01!, changed);
      expect(() => assertSolverSources(problem, workspace)).toThrow('math_original_context_changed');
    }
  });

  it.skipIf(!lean)(
    'compiles the empty baseline and a theory consumed by the original goal without axioms',
    () => {
      const build = path.join(directory, 'build');
      const run = (file: string, output?: string) =>
        spawnSync(lean!, [...(output ? ['-R', project, '-o', output] : []), file], {
          cwd: project,
          env: { ...process.env, LEAN_PATH: build },
          encoding: 'utf8',
          timeout: 120_000,
        });
      const compile = (file: string) => {
        const output = path.join(build, file.replace(/\.lean$/u, '.olean'));
        fs.mkdirSync(path.dirname(output), { recursive: true });
        const result = run(path.join(project, file), output);
        expect(`${result.stdout}${result.stderr}`).toBe('');
        expect(result.status).toBe(0);
      };
      compile(t01!);
      write(t01!, squares);
      write(t02!, consumer);
      write('Submission.lean', proved);
      for (const file of [t01!, t02!, 'Submission.lean']) compile(file);
      const probe = path.join(directory, 'Probe.lean');
      fs.writeFileSync(probe, 'import Submission\n#print axioms Submission.bound\n');
      const result = run(probe);
      expect(result.stdout).toBe("'Submission.bound' does not depend on any axioms\n");
      expect(result.status).toBe(0);
    },
    300_000,
  );
});

describe('theory module guidance in research prompts', () => {
  const modules = theoryModuleFiles(3);
  const fixture = (owned: readonly string[]) =>
    ({
      projectRelative: '.',
      ownedFiles: owned,
      receiptDigest: 'problem',
      baseCommit: 'fixed-commit',
      targets: [{ proofPath: 'Submission.lean', theoremName: 'Submission.main' }],
      declarations: Object.fromEntries(owned.map(file => [file, []])),
      contract: { formalStatement: 'theorem main : True := by sorry', assumptions: [] },
    }) as unknown as SolverProblem;
  const build = (problem: SolverProblem) =>
    buildResearchContext(problem, {} as SolverRunState, {
      root: '/runtime',
      worktree: '/proof',
      environment: {},
      taskText: 'Prove it',
      retrievalRoot: '/library',
      maxOptionalContextBytes: 0,
      frozenContexts: Object.fromEntries(problem.ownedFiles.map(file => [file, ''])),
    }).instructions;

  it('collapses theory modules and asks for definition sanity lemmas', () => {
    const owned = ['Submission.lean', ...modules, ...certificateSlotFiles(2)].toSorted();
    const worker = build(fixture(owned));
    expect(worker).toContain(
      'Edit only /proof/Submission.lean, the 3 theory modules /proof/Submission/Theory/T01.lean … ' +
        '/proof/Submission/Theory/T03.lean, the 2 certificate modules /proof/Submission/Certificates/Part01.lean … ' +
        '/proof/Submission/Certificates/Part02.lean, /proof/RESEARCH.md.',
    );
    expect(worker).toContain(
      'Submission/Theory/T01.lean … Submission/Theory/T03.lean are owned theory-library modules',
    );
    expect(worker).toContain('a theorem named Foo.bar there is Submission.Theory.Foo.bar');
    expect(worker).toContain('sanity lemma');

    const plain = build(fixture(['Submission.lean']));
    expect(plain).toContain('Edit only /proof/Submission.lean, /proof/RESEARCH.md.');
    expect(plain).not.toContain('theory-library');
    expect(build(fixture(['Submission.lean', modules[0]!]))).toContain(
      'Edit only /proof/Submission.lean, /proof/Submission/Theory/T01.lean, /proof/RESEARCH.md.',
    );
  });
});
