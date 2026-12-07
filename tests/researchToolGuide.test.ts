import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { expect, it } from 'vitest';
import { PANTOGRAPH_MANIFEST_ENV } from '../src/math/pantographSession';
import {
  buildResearchToolGuide,
  materializeWorkerToolShims,
  researchToolCommand,
} from '../src/solver/researchToolGuide';
import { materializeResearchToolHelp } from '../src/solver/researchToolHelp';

const access = {
  root: '/repo',
  worktree: "/work/a member's copy",
  tools: "/host/tool's cli.ts",
  retrievalRoot: '/corpus',
  environment: {},
};
const base = {
  receiptDigest: 'r',
  projectRelative: 'generated/problem',
  ownedFiles: ['notes.md', 'Library/Pinned.lean', 'Helpers.lean', "Proofs/A user's target.lean"],
  frozenFiles: { 'Library/Pinned.lean': 'f' },
};

// Use the shell's own argument parser to test exactly what a pasted command would pass to Bun.
const argv = (line: string) =>
  execFileSync('sh', ['-c', `bun() { printf '%s\\0' "$@"; }\n${line}`], { encoding: 'utf8' })
    .split('\0')
    .slice(0, -1);

it('points a copied single-file check at the editable original target within a nested project', () => {
  const file = base.ownedFiles[3]!;
  const targets = [base.ownedFiles[1]!, file].map(proofPath => ({ proofPath, theoremName: 'T', declarationHash: 'h' }));
  const { help, leanCheckCommand } = buildResearchToolGuide({ ...base, targets }, access, 'environment');
  const example = help
    .build()!
    .text.split('\n')
    .find(line => line.startsWith('bun ') && line.includes('check-lean'))!;
  expect(example).toBe(leanCheckCommand);
  expect(argv(example)).toEqual([
    access.tools,
    'check-lean',
    '--worktree',
    access.worktree,
    '--file',
    file,
    '--timeout-seconds',
    '0',
  ]);
  if (process.platform !== 'win32')
    expect(help.build()!.text).toContain(
      "Short PATH command from worktree root: check-lean --file 'Proofs/A user'\\''s target.lean' --brief",
    );
});

it('offers an owned Lean file when no target is available and omits the example for frozen-only workspaces', () => {
  const guide = (ownedFiles: string[]) =>
    buildResearchToolGuide({ ...base, targets: [], ownedFiles }, access, 'environment');
  expect(argv(guide(base.ownedFiles).leanCheckCommand!)).toContain('Helpers.lean');
  const readOnly = guide(['notes.md', 'Library/Pinned.lean']);
  expect(readOnly.leanCheckCommand).toBeUndefined();
  expect(readOnly.help.build()!.text).not.toMatch(/^bun .* check-lean /mu);
});

it('lists tactic-probe in the local tool help only when the worker has a Pantograph manifest', () => {
  const worktree = fs.mkdtempSync(path.join(os.tmpdir(), 'theorem-os-tool-guide-'));
  const readHelp = (environment: NodeJS.ProcessEnv) => {
    const { help } = buildResearchToolGuide(
      { ...base, targets: [] },
      { ...access, worktree, environment },
      'environment',
    );
    materializeResearchToolHelp({ toolHelp: help.build() }, worktree);
    return fs.readFileSync(path.join(worktree, '.scratch/theoremos-help.md'), 'utf8');
  };
  try {
    expect(readHelp({})).not.toContain('tactic-probe');
    expect(readHelp({ DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST: '' })).not.toContain('tactic-probe');
    const text = readHelp({ DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST: '/backend/pantograph.json' });
    expect(text).toContain('## tactic-probe');
    expect(text).toContain('--suggest');
    if (process.platform !== 'win32')
      expect(text).toContain("Short PATH command from worktree root: tactic-probe --file 'Helpers.lean'");
    expect(text).toMatch(/advisory[^\n]*editable Lean file[^\n]*check-lean/u);
  } finally {
    fs.rmSync(worktree, { recursive: true, force: true });
  }
});

it.skipIf(process.platform === 'win32')('shows short search commands with the correct retrieval workspace', () => {
  const guide = (retrievalRoot: string) =>
    buildResearchToolGuide(
      { ...base, targets: [] },
      {
        ...access,
        retrievalRoot,
        corpusFile: '/corpus/library.json',
        environment: { [PANTOGRAPH_MANIFEST_ENV]: '/backend/pantograph.json' },
      },
      'environment',
    ).help.build()!.text;
  expect(guide(path.join(access.worktree, base.projectRelative))).toContain(
    "Short PATH command from worktree root: search-lean --query 'THEOREM_NAME_OR_DESCRIPTION'",
  );
  expect(guide(access.worktree)).toContain(
    "Short PATH command from worktree root: search-lean --workspace '/work/a member'\\''s copy' --query",
  );
});

it.skipIf(process.platform === 'win32')(
  'runs the real Lean tools through executable shims and removes disabled shims',
  () => {
    const worktree = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "theorem-os worker's tree-")));
    const directory = path.join(worktree, '.scratch', 'bin');
    const command = researchToolCommand(process.cwd());
    try {
      materializeWorkerToolShims(worktree, command, { searchLean: false, tacticProbe: false });
      expect(fs.readdirSync(directory)).toEqual(['check-lean']);

      materializeWorkerToolShims(worktree, command, { searchLean: true, tacticProbe: true });
      const env = { ...process.env, PATH: directory + path.delimiter + (process.env.PATH ?? '') };
      for (const name of ['check-lean', 'search-lean', 'tactic-probe']) {
        expect(fs.statSync(path.join(directory, name)).mode & 0o777).toBe(0o755);
        expect(execFileSync(name, ['--help'], { cwd: worktree, env, encoding: 'utf8' })).toContain(
          `Usage: theorem-os ${name}`,
        );
      }

      materializeWorkerToolShims(worktree, command, { searchLean: true, tacticProbe: false });
      expect(fs.readdirSync(directory).sort()).toEqual(['check-lean', 'search-lean']);
      materializeWorkerToolShims(worktree, command, { searchLean: false, tacticProbe: false });
      expect(fs.readdirSync(directory)).toEqual(['check-lean']);
    } finally {
      fs.rmSync(worktree, { recursive: true, force: true });
    }
  },
);

it.skipIf(process.platform === 'win32')('rejects symlinked shim directories and script paths', () => {
  const temporary = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theorem-os-shim-paths-')));
  const worktree = path.join(temporary, 'worktree');
  const directory = path.join(worktree, '.scratch', 'bin');
  const outside = path.join(temporary, 'outside');
  const shim = path.join(outside, 'check-lean');
  const write = () =>
    materializeWorkerToolShims(worktree, researchToolCommand(process.cwd()), { searchLean: false, tacticProbe: false });
  try {
    fs.mkdirSync(path.dirname(directory), { recursive: true });
    fs.mkdirSync(outside);
    fs.writeFileSync(shim, 'outside content');
    fs.symlinkSync(outside, directory, 'dir');
    expect(write).toThrow('math_path_invalid');

    fs.unlinkSync(directory);
    fs.mkdirSync(directory);
    fs.symlinkSync(shim, path.join(directory, 'check-lean'));
    expect(write).toThrow('math_path_invalid');
    expect(fs.readFileSync(shim, 'utf8')).toBe('outside content');
  } finally {
    fs.rmSync(temporary, { recursive: true, force: true });
  }
});
