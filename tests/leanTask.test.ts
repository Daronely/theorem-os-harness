import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  bootstrapLeanTask,
  readLeanTaskReceipt,
  LEAN_TASK_DECLARATIONS_MAX,
  LEAN_TASK_SOURCE_MAX_BYTES,
} from '../src/math/leanTask';
import { LOCAL_EXAMPLE_TOOLCHAIN } from '../src/math/localExample';
import {
  getLeanTaskEnvironment,
  recordedLeanTaskEnvironment,
  type LeanTaskEnvironment,
} from '../src/math/leanTaskEnvironment';
import { canonicalMathProblemStatementPayloads } from '../src/math/contracts';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { LIBRARY_PACK_SCHEMA, libraryPackDigest, parseLibraryPack } from '../src/math/libraryPacks';
import { assertSolverSources, git, readSolverProblem } from '../src/solver/problem';
import { newestLeanBinary } from './helpers/lean';

const source = [
  'namespace User',
  '',
  'def marker : Nat := 0',
  '',
  'theorem left (n : Nat) : n + 0 = n := by sorry',
  '',
  'namespace Nested',
  '',
  'lemma right (n : Nat) : 0 + n = n := by sorry',
  '',
  'end Nested',
  'end User',
  '',
].join('\n');
const task = 'Prove both addition identities.';
const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});
function rootDirectory() {
  const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-lean-task-')));
  roots.push(root);
  return root;
}
function fixture(environment?: LeanTaskEnvironment) {
  const root = rootDirectory();
  const receipt = bootstrapLeanTask(path.join(root, 'workspace'), { source, task, environment });
  const submission = path.join(receipt.projectRoot, 'Submission.lean');
  return { root, receipt, submission };
}
const libraryModule = 'Submission/Library/TheoremOS/Arith.lean';
const librarySource = 'namespace TheoremOS\n\ntheorem add_zero_right (n : Nat) : n + 0 = n := rfl\n\nend TheoremOS\n';
const libraryPack = (modules: Record<string, string> = { [libraryModule]: librarySource }) =>
  parseLibraryPack({
    schema: LIBRARY_PACK_SCHEMA,
    modules: Object.entries(modules).map(([file, text]) => ({
      file,
      source: text,
      origin: {
        kind: 'upstream',
        repository: 'theorem-os-library',
        commit: 'a'.repeat(40),
        file: 'TheoremOSLib/Arith.lean',
      },
    })),
  });
function saveReceipt(receipt: ReturnType<typeof bootstrapLeanTask>, changes: Record<string, unknown>) {
  fs.writeFileSync(receipt.activeProblemPath, JSON.stringify({ ...receipt, ...changes }));
}
function legacyDefaultWhereFixture() {
  const input = [
    'namespace User',
    'class Witness where',
    '  marker : Nat := 7',
    'instance defaulted : Witness where',
    'def helper : Nat := 7',
    'theorem goal : helper = 7 := by sorry',
    'end User',
    '',
  ].join('\n');
  const receipt = bootstrapLeanTask(path.join(rootDirectory(), 'workspace'), { source: input, task });
  const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
  // The old lexer swallowed this complete def as part of the preceding instance.
  const header = 'defaulted : Witness where def helper : Nat';
  const legacyReceipt = {
    ...receipt,
    declarations: [
      { name: 'User.defaulted', kind: 'instance' as const, declarationHash: mathDigest(header) },
      receipt.declarations.find(item => item.name === 'User.goal')!,
    ],
  };
  const context = [
    'namespace User',
    'class Witness where',
    'marker : Nat := 7',
    header,
    'goal : helper = 7',
    'end User',
  ].join('\n');
  const legacyProblem = {
    ...problem,
    receiptDigest: mathDigest(canonicalMathJson(legacyReceipt)),
    declarations: {
      'Submission.lean': [
        { name: 'defaulted', header, body: mathDigest('7') },
        { name: 'goal', header: 'goal : helper = 7' },
      ],
    },
    sourceContexts: { 'Submission.lean': context },
    sourceStructure: { 'Submission.lean': mathDigest(context) },
  };
  return {
    input,
    receipt,
    legacyReceipt,
    legacyProblem,
    submission: path.join(receipt.projectRoot, 'Submission.lean'),
  };
}

describe('user-provided Lean task bootstrap', () => {
  it('accepts replacing a flush-left proof body while preserving the next command and frozen definition', () => {
    const input = [
      'namespace User',
      'def marker : Nat :=',
      '7',
      'theorem goal : marker = 7 :=',
      '/- body can follow a comment -/',
      'sorry',
      'set_option pp.universes true',
      'end User',
      '',
    ].join('\n');
    const receipt = bootstrapLeanTask(path.join(rootDirectory(), 'workspace'), { source: input, task });
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    const submission = path.join(receipt.projectRoot, 'Submission.lean');
    const solved = input.replace('/- body can follow a comment -/\nsorry', 'rfl');
    for (const candidate of [
      solved,
      solved.replace(':=\nrfl', ':=\nby\n  rfl'),
      solved.replace(':=\nrfl', ':= by rfl'),
    ]) {
      fs.writeFileSync(submission, candidate);
      expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
      // Resume reconstructs these constraints from the verified, committed seed.
      expect(readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath).receiptDigest).toBe(
        problem.receiptDigest,
      );
    }
    fs.writeFileSync(submission, solved.replace('pp.universes true', 'pp.universes false'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_original_context_changed');
    fs.writeFileSync(submission, solved.replace(':=\n7', ':=\n8'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_original_declaration_changed');
    fs.writeFileSync(submission, solved.replace('goal : marker = 7', 'goal : 7 = 7'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_original_declaration_changed');
  });

  it('bootstraps and rereads the target after a named where instance with default fields', () => {
    const input = [
      'namespace User',
      'class Witness where',
      '  marker : Nat := 7',
      'instance defaulted : Witness where',
      'theorem goal : True := by sorry',
      'end User',
      '',
    ].join('\n');
    const receipt = bootstrapLeanTask(path.join(rootDirectory(), 'workspace'), { source: input, task });
    expect(receipt.publicObligations.map(item => item.name)).toEqual(['User.goal']);
    expect(receipt.declarations.map(item => [item.name, item.kind])).toEqual([
      ['User.defaulted', 'instance'],
      ['User.goal', 'theorem'],
    ]);
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(receipt);
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    expect(problem.targets.map(item => item.theoremName)).toEqual(['User.goal']);
    const submission = path.join(receipt.projectRoot, 'Submission.lean');
    fs.writeFileSync(submission, input.replace('by sorry', 'by have _ : Witness := inferInstance; trivial'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
    expect(() => readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath)).not.toThrow();
  });

  it.skipIf(!newestLeanBinary())('compiles a named instance using its default where fields without axioms', () => {
    const input = [
      'namespace User',
      'class Witness where',
      '  marker : Nat := 7',
      'instance defaulted : Witness where',
      'theorem goal : True := by have _ : Witness := inferInstance; trivial',
      'end User',
      '#print axioms User.goal',
      '',
    ].join('\n');
    const file = path.join(rootDirectory(), 'DefaultWhere.lean');
    fs.writeFileSync(file, input);
    const checked = spawnSync(newestLeanBinary()!, [file], { encoding: 'utf8', timeout: 20_000 });
    expect(checked.error).toBeUndefined();
    expect(checked.status, `${checked.stdout}${checked.stderr}`).toBe(0);
    expect(`${checked.stdout}${checked.stderr}`).not.toContain('sorryAx');
    expect(checked.stdout).toContain("'User.goal' does not depend on any axioms");
  });

  it('retains legacy nonempty where receipt hashes and frozen declaration bodies', () => {
    const input = [
      'namespace User',
      'class Witness where',
      '  marker : Nat := 7',
      'instance populated : Witness where',
      '  marker := 9',
      'theorem goal : True := by sorry',
      'end User',
      '',
    ].join('\n');
    const receipt = bootstrapLeanTask(path.join(rootDirectory(), 'workspace'), { source: input, task });
    const legacyHeader = 'populated : Witness where marker';
    const legacyHash = mathDigest(legacyHeader);
    expect(receipt.declarations.find(item => item.name === 'User.populated')?.declarationHash).toBe(legacyHash);
    // Reread the stored receipt with its historical hash rather than accepting a newly derived identity.
    saveReceipt(receipt, {
      declarations: receipt.declarations.map(item =>
        item.name === 'User.populated' ? { ...item, declarationHash: legacyHash } : item,
      ),
    });
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(receipt);
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    expect(problem.declarations['Submission.lean']).toContainEqual({
      name: 'populated',
      header: legacyHeader,
      body: mathDigest('9'),
    });
    const submission = path.join(receipt.projectRoot, 'Submission.lean');
    fs.writeFileSync(submission, input.replace('by sorry', 'by trivial'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
    fs.writeFileSync(submission, input.replace('marker := 9', 'marker := 10'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_original_declaration_changed');
  });

  it('rereads an exact legacy receipt whose empty where instance swallowed a complete definition', () => {
    const { receipt, legacyReceipt, legacyProblem } = legacyDefaultWhereFixture();
    expect(receipt.declarations.map(item => item.name)).toEqual(['User.defaulted', 'User.helper', 'User.goal']);
    saveReceipt(legacyReceipt, {});
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(legacyReceipt);
    const reread = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    expect(reread.targets.map(item => item.theoremName)).toEqual(['User.goal']);
    expect(reread).toMatchObject({
      receiptDigest: legacyProblem.receiptDigest,
      declarations: legacyProblem.declarations,
      sourceContexts: legacyProblem.sourceContexts,
      sourceStructure: legacyProblem.sourceStructure,
    });
    saveReceipt(legacyReceipt, {
      declarations: legacyReceipt.declarations.map(item =>
        item.name === 'User.defaulted'
          ? { ...item, declarationHash: mathDigest('defaulted : Witness where def helper : Bool') }
          : item,
      ),
    });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_identity_changed');
  });

  it('keeps an exact legacy empty where checkpoint frozen across a proof repair', () => {
    const { input, receipt, legacyProblem, submission } = legacyDefaultWhereFixture();
    expect(() => assertSolverSources(legacyProblem, receipt.workspaceRoot)).not.toThrow();
    fs.writeFileSync(submission, input.replace('by sorry', 'by rfl'));
    expect(() => assertSolverSources(legacyProblem, receipt.workspaceRoot)).not.toThrow();
    fs.writeFileSync(submission, input.replace('def helper : Nat := 7', 'def helper : Nat := 8'));
    expect(() => assertSolverSources(legacyProblem, receipt.workspaceRoot)).toThrow(
      'math_original_declaration_changed',
    );
    fs.writeFileSync(submission, input);
    const forged = {
      ...legacyProblem,
      declarations: {
        'Submission.lean': legacyProblem.declarations['Submission.lean'].map(item =>
          item.name === 'defaulted' ? { ...item, header: 'defaulted : Witness where def helper : Bool' } : item,
        ),
      },
    };
    expect(() => assertSolverSources(forged, receipt.workspaceRoot)).toThrow('math_original_declaration_changed');
  });

  it('freezes punctuation variants without mistaking keyword-shaped names for commands', () => {
    const input = `namespace User
def lemma? : True := True.intro
def theorem! : True := lemma?
theorem goal? : True := theorem!
theorem goal : True := by sorry
theorem goal! : True := by sorry
end User
`;
    const receipt = bootstrapLeanTask(path.join(rootDirectory(), 'workspace'), { source: input, task });
    expect(receipt.publicObligations.map(item => item.name)).toEqual(['User.goal?', 'User.goal', 'User.goal!']);
    expect(receipt.declarations.map(item => item.name)).toEqual([
      'User.lemma?',
      'User.theorem!',
      'User.goal?',
      'User.goal',
      'User.goal!',
    ]);
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(receipt);
  });

  it('freezes all named theorem and lemma targets, definitions, namespaces and a package-free toolchain', () => {
    const { receipt } = fixture();
    const reread = readLeanTaskReceipt(receipt.activeProblemPath);
    expect(reread).toEqual(receipt);
    expect(receipt.kind).toBe('lean-task');
    expect(receipt.environment).toBe('standard');
    expect(receipt.environmentDigest).toBe(getLeanTaskEnvironment('standard').dependencyDigest);
    expect(receipt.projectRoot).toBe(path.join(receipt.workspaceRoot, 'generated/problem'));
    expect(receipt.publicObligations.map(item => item.name)).toEqual(['User.left', 'User.Nested.right']);
    expect(receipt.declarations.map(item => [item.name, item.kind])).toEqual([
      ['User.marker', 'definition'],
      ['User.left', 'theorem'],
      ['User.Nested.right', 'theorem'],
    ]);
    expect(receipt.solverOwnedFiles).toEqual(['Submission.lean']);
    expect(fs.readFileSync(path.join(receipt.projectRoot, 'lean-toolchain'), 'utf8')).toBe(
      `${LOCAL_EXAMPLE_TOOLCHAIN}\n`,
    );
    expect(JSON.parse(fs.readFileSync(path.join(receipt.projectRoot, 'lake-manifest.json'), 'utf8')).packages).toEqual(
      [],
    );
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    expect(problem.kind).toBe('lean-task');
    expect(problem.leanTaskEnvironment).toBe('standard');
    expect(problem.baseCommit).toBe(receipt.baseCommit);
    expect(problem.targets.map(item => item.theoremName)).toEqual(['User.left', 'User.Nested.right']);
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
  });

  it('does not execute source commands while preparing a task', () => {
    const root = rootDirectory();
    const sentinel = path.join(root, 'executed');
    const untrusted = `#eval IO.FS.writeFile ${JSON.stringify(sentinel)} "executed"\n\ntheorem proof : True := by sorry\n`;
    const receipt = bootstrapLeanTask(path.join(root, 'workspace'), { source: untrusted, task });
    expect(fs.existsSync(sentinel)).toBe(false);
    expect(readLeanTaskReceipt(receipt.activeProblemPath).contract.formalStatement).toBe(untrusted);
  });

  it('prepares Mathlib tasks with every dependency pinned in the trusted runtime environment', () => {
    const root = rootDirectory();
    const input = `import Mathlib\n\n${source}`;
    const receipt = bootstrapLeanTask(path.join(root, 'workspace'), { source: input, task, environment: 'mathlib' });
    const environment = getLeanTaskEnvironment('mathlib');
    const manifest = JSON.parse(fs.readFileSync(path.join(receipt.projectRoot, 'lake-manifest.json'), 'utf8'));
    expect(receipt.environment).toBe('mathlib');
    expect(receipt.environmentDigest).toBe(environment.dependencyDigest);
    expect(environment.mathlibRevision).toBe('fc4f59e577feb1a4956671bc04ac18aaaf8cd842');
    expect(environment.toolchain).toBe(LOCAL_EXAMPLE_TOOLCHAIN);
    expect(manifest.packages).toHaveLength(9);
    expect(manifest.packages.find((item: { name: string }) => item.name === 'mathlib')).toMatchObject({
      type: 'git',
      url: 'https://github.com/leanprover-community/mathlib4.git',
      rev: environment.mathlibRevision,
      inputRev: environment.mathlibRevision,
      inherited: false,
    });
    expect(manifest.packages.every((item: { rev: string }) => /^[0-9a-f]{40}$/u.test(item.rev))).toBe(true);
    expect(manifest.packages.filter((item: { inherited: boolean }) => item.inherited)).toHaveLength(8);
    for (const [relative, contents] of Object.entries(environment.files))
      expect(fs.readFileSync(path.join(receipt.projectRoot, relative), 'utf8')).toBe(contents);
    expect(fs.existsSync(path.join(receipt.projectRoot, '.lake/packages'))).toBe(false);
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(receipt);
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    expect(problem.contract.formalStatement).toBe(input);
    expect(problem.leanTaskEnvironment).toBe('mathlib');
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
  });

  it('prepares an explicitly selected source-era Mathlib task with replayable frozen dependencies', () => {
    const { receipt } = fixture('mathlib-4.8');
    const environment = getLeanTaskEnvironment('mathlib-4.8');
    expect(receipt.environment).toBe('mathlib-4.8');
    expect(receipt.toolchain).toBe('leanprover/lean4:v4.8.0');
    expect(receipt.environmentDigest).toBe(environment.dependencyDigest);
    for (const [relative, contents] of Object.entries(environment.files))
      expect(fs.readFileSync(path.join(receipt.projectRoot, relative), 'utf8')).toBe(contents);
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(receipt);
    expect(() =>
      assertSolverSources(readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath), receipt.workspaceRoot),
    ).not.toThrow();
  });

  it.each(['standard', 'mathlib', 'mathlib-4.8', 'openai-math'] as const)(
    'binds %s receipt selection and digest to the committed environment',
    environment => {
      const { receipt } = fixture(environment);
      const replacement = environment === 'standard' ? 'mathlib' : 'standard';
      saveReceipt(receipt, {
        environment: replacement,
        environmentDigest: getLeanTaskEnvironment(replacement).dependencyDigest,
        toolchain: getLeanTaskEnvironment(replacement).toolchain,
      });
      expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_environment_changed');
      saveReceipt(receipt, { environmentDigest: '0'.repeat(64) });
      expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_environment_changed');
    },
  );

  it('keeps the OpenAI challenge toolchain and dependency identities frozen', () => {
    const { receipt } = fixture('openai-math');
    const environment = getLeanTaskEnvironment('openai-math');
    expect(environment.toolchain).toBe('leanprover/lean4:v4.34.1');
    expect(environment.mathlibRevision).toBe('d13f23b723b8a846827a245b89c10fc7d3f11612');
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(receipt);
    const manifestFile = path.join(receipt.projectRoot, 'lake-manifest.json');
    const manifest = JSON.parse(fs.readFileSync(manifestFile, 'utf8'));
    manifest.packages.find((item: { name: string }) => item.name === 'mathlib').rev = '0'.repeat(40);
    fs.writeFileSync(manifestFile, JSON.stringify(manifest));
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_protected_file_changed');
  });

  it('allows designated construction holes while protecting other definitions and target types', () => {
    const root = rootDirectory();
    const sourceWithConstruction = 'def fixed : Nat := 1\n\nnamespace User\ndef witness : Nat := by sorry\nend User\n';
    const receipt = bootstrapLeanTask(path.join(root, 'workspace'), {
      source: sourceWithConstruction,
      task: 'Construct the required witness.',
      environment: 'openai-math',
      definitionTargets: ['User.witness'],
    });
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    expect(problem.targets.map(item => item.theoremName)).toEqual(['User.witness']);
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(receipt);
    const submission = path.join(receipt.projectRoot, 'Submission.lean');
    fs.writeFileSync(submission, sourceWithConstruction.replace('by sorry', '2'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
    fs.writeFileSync(submission, sourceWithConstruction.replace('fixed : Nat := 1', 'fixed : Nat := 2'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_original_declaration_changed');
    fs.writeFileSync(submission, sourceWithConstruction.replace('witness : Nat', 'witness : Bool'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_original_declaration_changed');
    saveReceipt(receipt, { publicObligations: [] });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_identity_changed');
  });

  it('rejects replacing pinned Mathlib dependencies while preserving their config paths', () => {
    const { receipt } = fixture('mathlib');
    const manifestFile = path.join(receipt.projectRoot, 'lake-manifest.json');
    const manifest = JSON.parse(fs.readFileSync(manifestFile, 'utf8'));
    manifest.packages[0].rev = '0'.repeat(40);
    fs.writeFileSync(manifestFile, JSON.stringify(manifest));
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow(
      'lean_task_protected_file_changed:lake-manifest.json',
    );
  });

  it('reads a frozen Mathlib 4.33 receipt using its original dependency bytes', () => {
    const { receipt } = fixture('mathlib');
    const environment = recordedLeanTaskEnvironment(
      'mathlib',
      'c3ba186edb3024032ca0d87fa85b0eaa4f62c5d71588936132acebc12625c7db',
    )!;
    for (const [file, bytes] of Object.entries(environment.files))
      fs.writeFileSync(path.join(receipt.projectRoot, file), bytes);
    const message =
      'TheoremOS Lean task seed\n\n' +
      canonicalMathJson({
        schema: 'theorem-os.lean-task-seed.v1',
        sourceHash: mathDigest(source),
        task,
        environment: environment.id,
        environmentDigest: environment.dependencyDigest,
      });
    git(receipt.workspaceRoot, ['add', '--', 'generated']);
    git(receipt.workspaceRoot, [
      '-c',
      'user.name=Test',
      '-c',
      'user.email=test@localhost',
      'commit',
      '--amend',
      '--no-gpg-sign',
      '--quiet',
      '--cleanup=verbatim',
      '-m',
      message,
    ]);
    const historical = {
      ...receipt,
      environmentDigest: environment.dependencyDigest,
      toolchain: environment.toolchain,
      baseCommit: git(receipt.workspaceRoot, ['rev-parse', 'HEAD']),
    };
    saveReceipt(receipt, historical);
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(historical);
    fs.writeFileSync(
      path.join(receipt.projectRoot, 'lake-manifest.json'),
      getLeanTaskEnvironment('mathlib').files['lake-manifest.json']!,
    );
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow(
      'lean_task_protected_file_changed:lake-manifest.json',
    );
  });

  it('keeps legacy standard-library receipts verifiable against their original seed bytes', () => {
    const { receipt } = fixture();
    const message =
      'TheoremOS Lean task seed\n\n' +
      JSON.stringify({ schema: 'theorem-os.lean-task-seed.v1', sourceHash: mathDigest(source), task });
    git(receipt.workspaceRoot, [
      '-c',
      'user.name=Test',
      '-c',
      'user.email=test@localhost',
      'commit',
      '--amend',
      '--no-gpg-sign',
      '--quiet',
      '--cleanup=verbatim',
      '-m',
      message,
    ]);
    const { environment: _environment, environmentDigest: _digest, ...legacy } = receipt;
    legacy.baseCommit = git(receipt.workspaceRoot, ['rev-parse', 'HEAD']);
    fs.writeFileSync(receipt.activeProblemPath, JSON.stringify(legacy));
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(legacy);
    expect(() => readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath)).not.toThrow();
  });

  it('does not let a new receipt drop or change its environment binding', () => {
    const { receipt } = fixture();
    const { environment: _environment, environmentDigest: _digest, ...unbound } = receipt;
    fs.writeFileSync(receipt.activeProblemPath, JSON.stringify(unbound));
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_environment_changed');
    saveReceipt(receipt, { environmentDigest: '0'.repeat(64) });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_environment_changed');
    saveReceipt(receipt, { environment: 'mathlib' });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_environment_changed');
    saveReceipt(receipt, { toolchain: 'leanprover/lean4:v1.0.0' });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_environment_changed');
  });

  it('rejects caller-controlled dependency URLs and manifests before creating a workspace', () => {
    for (const extra of [
      { environment: 'custom' },
      { repositoryUrl: 'https://example.com/mathlib.git' },
      { manifest: { packages: [] } },
      { toolchain: 'leanprover/lean4:v1.0.0' },
    ]) {
      const workspace = path.join(rootDirectory(), 'workspace');
      expect(() => bootstrapLeanTask(workspace, { source, task, ...extra } as never)).toThrow();
      expect(fs.existsSync(workspace)).toBe(false);
    }
  });

  it.each([
    ['', task],
    ['def marker : Nat := 0\n', task],
    ['-- theorem hidden : True := by sorry\n', task],
    ['example : True := by sorry\n', task],
    ['theorem unfinished : True', task],
    [source, '  '],
    [`${source}\0`, task],
    [`${source}\ud800`, task],
    [' '.repeat(LEAN_TASK_SOURCE_MAX_BYTES + 1), task],
    ['namespace A\ntheorem same : True := by sorry\nend A\nnamespace B\nlemma same : True := by sorry\nend B\n', task],
  ])('rejects invalid, missing or ambiguous declarations without creating a workspace', (text, description) => {
    const workspace = path.join(rootDirectory(), 'workspace');
    expect(() => bootstrapLeanTask(workspace, { source: text, task: description })).toThrow();
    expect(fs.existsSync(workspace)).toBe(false);
  });

  it('prepares a statement above the earlier 128 KiB and 256-declaration limits and stops at 1024 declarations', () => {
    const large = (count: number) =>
      [
        `/- ${'x'.repeat(140 * 1024)} -/`,
        'namespace Large',
        ...Array.from({ length: count - 1 }, (_, index) => `def value${index} : Nat := ${index}`),
        'theorem goal : value0 = 0 := by sorry',
        'end Large',
        '',
      ].join('\n');
    const accepted = large(LEAN_TASK_DECLARATIONS_MAX);
    expect(Buffer.byteLength(accepted)).toBeGreaterThan(128 * 1024);
    const receipt = bootstrapLeanTask(path.join(rootDirectory(), 'workspace'), { source: accepted, task });
    expect(readLeanTaskReceipt(receipt.activeProblemPath).declarations).toHaveLength(LEAN_TASK_DECLARATIONS_MAX);
    expect(
      readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath).targets.map(target => target.theoremName),
    ).toEqual(['Large.goal']);
    const workspace = path.join(rootDirectory(), 'workspace');
    expect(() => bootstrapLeanTask(workspace, { source: large(LEAN_TASK_DECLARATIONS_MAX + 1), task })).toThrow(
      'lean_task_declarations_limit',
    );
    expect(fs.existsSync(workspace)).toBe(false);
  });

  it('refuses an existing or symlinked workspace', () => {
    const { root, receipt } = fixture();
    expect(() => bootstrapLeanTask(receipt.workspaceRoot, { source, task })).toThrow('already exists');
    const alias = path.join(root, 'alias');
    fs.symlinkSync(root, alias, 'dir');
    expect(() => bootstrapLeanTask(path.join(alias, 'workspace-2'), { source, task })).toThrow('math_path_invalid');
  });

  it.each([
    'workspaceRoot',
    'projectRoot',
    'activeProblemPath',
    'trustedFiles',
    'solverOwnedFiles',
    'publicObligations',
    'declarations',
  ])('rejects a changed receipt %s', key => {
    const { receipt } = fixture();
    saveReceipt(receipt, {
      [key]: key.endsWith('Root') || key.endsWith('Path') ? path.dirname(receipt.workspaceRoot) : [],
    });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_identity_changed');
  });

  it('rejects a modified statement or task even when replacement hashes are recomputed', () => {
    const { receipt } = fixture();
    const formalStatement = source.replace('n + 0 = n', 'True');
    const informalStatement = 'Prove a different and easier statement.';
    const payloads = canonicalMathProblemStatementPayloads({ informalStatement, formalStatement, assumptions: [] });
    saveReceipt(receipt, {
      contract: {
        ...receipt.contract,
        formalStatement,
        informalStatement,
        statementHash: mathDigest(payloads.informal),
        leanStatementHash: mathDigest(payloads.lean),
      },
    });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_identity_changed');
  });

  it.each(['Challenge.lean', 'lean-toolchain', 'lakefile.toml', 'lake-manifest.json'])(
    'rejects a changed protected file %s',
    relative => {
      const { receipt } = fixture();
      fs.appendFileSync(path.join(receipt.projectRoot, relative), '\n');
      expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow(
        `lean_task_protected_file_changed:${relative}`,
      );
    },
  );

  it('rejects symlinked protected files, solver files and receipts', () => {
    const { root, receipt, submission } = fixture();
    const original = path.join(root, 'original.lean');
    fs.writeFileSync(original, source);
    fs.unlinkSync(submission);
    fs.symlinkSync(original, submission);
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('math_path_invalid');
    fs.unlinkSync(submission);
    fs.writeFileSync(submission, source);
    const challenge = path.join(receipt.projectRoot, 'Challenge.lean');
    fs.unlinkSync(challenge);
    fs.symlinkSync(original, challenge);
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('math_path_invalid');
    const alias = path.join(root, 'receipt.json');
    fs.symlinkSync(receipt.activeProblemPath, alias);
    expect(() => readLeanTaskReceipt(alias)).toThrow('math_path_invalid');
  });

  it('rejects a newer commit substituted for the existing seed commit', () => {
    const { receipt, submission } = fixture();
    fs.writeFileSync(submission, source.replaceAll('by sorry', 'by rfl'));
    git(receipt.workspaceRoot, ['add', '--', 'generated/problem/Submission.lean']);
    git(receipt.workspaceRoot, [
      '-c',
      'user.name=Test',
      '-c',
      'user.email=test@localhost',
      'commit',
      '--no-gpg-sign',
      '--quiet',
      '-m',
      'Candidate proof',
    ]);
    expect(readLeanTaskReceipt(receipt.activeProblemPath).baseCommit).toBe(receipt.baseCommit);
    saveReceipt(receipt, { baseCommit: git(receipt.workspaceRoot, ['rev-parse', 'HEAD']) });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_identity_changed');
  });

  it('allows proof bodies to change and keeps source guards anchored to the seed on reread', () => {
    const { receipt, submission } = fixture();
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    fs.writeFileSync(submission, source.replace('by sorry', 'by rfl').replace('by sorry', 'by exact Nat.zero_add n'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
    expect(() => readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath)).not.toThrow();
    fs.writeFileSync(submission, source.replace('n + 0 = n', 'True'));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_original_declaration_changed');
    expect(() => readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath)).toThrow(
      'math_problem_target_file_ambiguous',
    );
  });

  it('installs a frozen library pack as solver-owned seed files that proofs import but never edit', () => {
    const root = rootDirectory(),
      pack = libraryPack();
    const receipt = bootstrapLeanTask(path.join(root, 'workspace'), { source, task, libraryPack: pack });
    expect(receipt.solverOwnedFiles).toEqual(['Submission.lean', libraryModule]);
    expect(receipt.libraryPack).toEqual({
      digest: libraryPackDigest(pack),
      files: { [libraryModule]: mathDigest(librarySource) },
    });
    expect(fs.readFileSync(path.join(receipt.projectRoot, libraryModule), 'utf8')).toBe(librarySource);
    expect(git(receipt.workspaceRoot, ['status', '--porcelain'])).toBe('');
    expect(readLeanTaskReceipt(receipt.activeProblemPath)).toEqual(receipt);
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    expect(problem.frozenFiles).toEqual({ [libraryModule]: mathDigest(librarySource) });
    expect(problem.targets.map(item => item.proofPath)).toEqual(['Submission.lean', 'Submission.lean']);
    const submission = path.join(receipt.projectRoot, 'Submission.lean'),
      library = path.join(receipt.projectRoot, libraryModule);
    fs.writeFileSync(
      submission,
      `import Submission.Library.TheoremOS.Arith\n${source
        .replace('by sorry', 'TheoremOS.add_zero_right n')
        .replace('by sorry', 'Nat.zero_add n')}`,
    );
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
    fs.writeFileSync(submission, `theorem TheoremOS.add_zero_right : True := trivial\n\n${source}`);
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_library_declaration_redeclared');
    fs.writeFileSync(submission, source);
    fs.appendFileSync(library, '\n');
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow('math_library_module_changed');
    expect(() => readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath)).toThrow(
      'math_library_pack_changed',
    );
    fs.writeFileSync(library, librarySource);
    const original = path.join(root, 'Arith.lean');
    fs.writeFileSync(original, librarySource);
    fs.unlinkSync(library);
    fs.symlinkSync(original, library);
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('math_path_invalid');
  });

  it('keeps the plain declaration identity of a frozen library module that repeats a name', () => {
    // 2026-10-30: DensityMatrix.lean has IsDensity.kronecker and IsPure.kronecker. Frozen modules are compared
    // byte for byte, and their declaration lists enter continuation-seed policy digests.
    const repeated =
      'namespace TheoremOS\ntheorem A.kronecker : True := trivial\ntheorem B.kronecker : True := trivial\nend TheoremOS\n';
    const receipt = bootstrapLeanTask(path.join(rootDirectory(), 'workspace'), {
      source,
      task,
      libraryPack: libraryPack({ [libraryModule]: repeated }),
    });
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    expect(problem.declarations[libraryModule]!.map(item => Object.keys(item).sort().join(','))).toEqual([
      'header,name',
      'header,name',
    ]);
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).not.toThrow();
  });

  it.skipIf(!newestLeanBinary())('compiles a proof that imports an installed library module', () => {
    const root = rootDirectory(),
      lean = newestLeanBinary()!;
    const statement = 'namespace User\n\ntheorem left (n : Nat) : n + 0 = n := by sorry\n\nend User\n';
    const receipt = bootstrapLeanTask(path.join(root, 'workspace'), {
      source: statement,
      task,
      libraryPack: libraryPack(),
    });
    const project = receipt.projectRoot,
      build = path.join(root, 'build');
    fs.writeFileSync(
      path.join(project, 'Submission.lean'),
      `import Submission.Library.TheoremOS.Arith\n${statement.replace('by sorry', 'TheoremOS.add_zero_right n')}`,
    );
    for (const file of [libraryModule, 'Submission.lean']) {
      const output = path.join(build, file.replace(/\.lean$/u, '.olean'));
      fs.mkdirSync(path.dirname(output), { recursive: true });
      const result = spawnSync(lean, ['-R', project, '-o', output, path.join(project, file)], {
        cwd: project,
        env: { ...process.env, LEAN_PATH: build },
        encoding: 'utf8',
        timeout: 120_000,
      });
      expect(`${file}: ${result.stdout}${result.stderr}`).toBe(`${file}: `);
      expect(result.status).toBe(0);
    }
    expect(() =>
      assertSolverSources(readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath), receipt.workspaceRoot),
    ).not.toThrow();
  });

  it.each([
    [
      'imports the statement',
      { [libraryModule]: 'import Challenge\n' + librarySource },
      'lean_task_library_pack_import_invalid',
    ],
    [
      'imports proof work',
      { [libraryModule]: 'import Submission\n' + librarySource },
      'math_library_pack_import_outside_pack',
    ],
    [
      'redeclares a statement name',
      { [libraryModule]: 'namespace User\ndef marker : Nat := 1\nend User\n' },
      'lean_task_library_pack_declaration_conflict: User.marker',
    ],
    [
      'contains a proof gap',
      { [libraryModule]: 'theorem gap : False := sorry\n' },
      'math_library_pack_forbidden_token',
    ],
  ])('rejects a library pack that %s without creating a workspace', (_label, modules, error) => {
    const workspace = path.join(rootDirectory(), 'workspace');
    expect(() => bootstrapLeanTask(workspace, { source, task, libraryPack: libraryPack(modules) })).toThrow(error);
    expect(fs.existsSync(workspace)).toBe(false);
  });

  it('rejects library requirements and malformed packs without creating a workspace', () => {
    const workspace = path.join(rootDirectory(), 'workspace');
    const required = { ...libraryPack(), requires: [{ file: 'Deps.lean', digest: mathDigest('') }] };
    expect(() => bootstrapLeanTask(workspace, { source, task, libraryPack: required })).toThrow(
      'lean_task_library_pack_requirement_invalid',
    );
    expect(() =>
      bootstrapLeanTask(workspace, { source, task, libraryPack: { schema: LIBRARY_PACK_SCHEMA } as never }),
    ).toThrow('math_library_pack_invalid');
    expect(fs.existsSync(workspace)).toBe(false);
  });

  it('binds the library pack to the seed commit and message', () => {
    const { receipt: plain } = fixture();
    const pack = libraryPack(),
      files = { [libraryModule]: mathDigest(librarySource) };
    saveReceipt(plain, {
      libraryPack: { digest: libraryPackDigest(pack), files },
      solverOwnedFiles: ['Submission.lean', libraryModule],
    });
    expect(() => readLeanTaskReceipt(plain.activeProblemPath)).toThrow('lean_task_identity_changed');
    const receipt = bootstrapLeanTask(path.join(rootDirectory(), 'workspace'), { source, task, libraryPack: pack });
    for (const changes of [
      { libraryPack: undefined },
      { solverOwnedFiles: ['Submission.lean'] },
      { libraryPack: { ...receipt.libraryPack, files: { [libraryModule]: '0'.repeat(64) } } },
      { libraryPack: { ...receipt.libraryPack, digest: '0'.repeat(64) } },
    ]) {
      saveReceipt(receipt, changes);
      expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_identity_changed');
    }
    // Replacing the committed module bytes under the original seed message breaks the recorded digest.
    fs.writeFileSync(path.join(receipt.projectRoot, libraryModule), librarySource.replace('rfl', 'Nat.add_zero n'));
    git(receipt.workspaceRoot, ['add', '--', `generated/problem/${libraryModule}`]);
    git(receipt.workspaceRoot, [
      '-c',
      'user.name=Test',
      '-c',
      'user.email=test@localhost',
      'commit',
      '--amend',
      '--no-gpg-sign',
      '--quiet',
      '--cleanup=verbatim',
      '--reuse-message=HEAD',
    ]);
    saveReceipt(receipt, { baseCommit: git(receipt.workspaceRoot, ['rev-parse', 'HEAD']) });
    expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_identity_changed');
  });

  it('rejects a rewritten seed whose library lists no files or files outside Submission/Library', () => {
    const { receipt } = fixture();
    const prefix = 'TheoremOS Lean task seed\n\n',
      other = 'Other.lean';
    const seed = JSON.parse(
      git(receipt.workspaceRoot, ['show', '-s', '--format=%B', 'HEAD']).trim().slice(prefix.length),
    );
    for (const files of [{}, { [other]: mathDigest(librarySource) }]) {
      if (Object.keys(files).length) {
        fs.writeFileSync(path.join(receipt.projectRoot, other), librarySource);
        git(receipt.workspaceRoot, ['add', '--', `generated/problem/${other}`]);
      }
      const libraryPack = { digest: '0'.repeat(64), files };
      git(receipt.workspaceRoot, [
        '-c',
        'user.name=Test',
        '-c',
        'user.email=test@localhost',
        'commit',
        '--amend',
        '--no-gpg-sign',
        '--quiet',
        '--cleanup=verbatim',
        '-m',
        prefix + canonicalMathJson({ ...seed, libraryPack }),
      ]);
      saveReceipt(receipt, {
        baseCommit: git(receipt.workspaceRoot, ['rev-parse', 'HEAD']),
        libraryPack,
        solverOwnedFiles: ['Submission.lean', ...Object.keys(files)],
      });
      expect(() => readLeanTaskReceipt(receipt.activeProblemPath)).toThrow('lean_task_identity_changed');
    }
  });

  it.each([
    ['def marker : Nat := 0', 'def marker : Nat := 1', 'math_original_declaration_changed'],
    ['def marker : Nat := 0', 'def marker : Bool := false', 'math_original_declaration_changed'],
    ['namespace User', 'namespace Other', 'math_original_context_changed'],
  ])('rejects a modified frozen declaration or context: %s', (before, after, error) => {
    const { receipt, submission } = fixture();
    const problem = readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath);
    fs.writeFileSync(submission, source.replace(before, after));
    expect(() => assertSolverSources(problem, receipt.workspaceRoot)).toThrow(error);
    expect(() => readSolverProblem(receipt.workspaceRoot, receipt.activeProblemPath)).toThrow(error);
  });
});

vi.mock('../src/math/nativeProcess', async importOriginal => {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return importOriginal();
  const handle = { exports: {} };
  process.dlopen(handle, addon);
  return { nativeProcess: handle.exports };
});
