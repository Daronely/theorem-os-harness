import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { bootstrapLeanTask } from '../src/math/leanTask';
import { LIBRARY_PACK_SCHEMA } from '../src/math/libraryPacks';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { LIBRARY_REQUEST_FILE, writeLibraryAccess } from '../src/solver/libraryAccess';
import { writeLibraryCatalog } from '../src/solver/libraryCatalog';
import { readSolverProblem } from '../src/solver/problem';

const commands = [
  'check-finite',
  'check-lean',
  'continuation',
  'declarations',
  'hub',
  'kernel-certificate',
  'knowledge',
  'library',
  'checkpoint',
  'search-lean',
  'tactic-probe',
];
const fixture = path.resolve('examples/finite/old-b1-nine-constraints.json');
const builder = path.resolve('scripts/build-agent-tools.ts');
const native = process.env.THEOREMOS_TEST_AGENT_BINARY;
const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
const nativeCommands = new Set(native ? commands.filter(command => command !== 'tactic-probe') : []);
let directory = '';
let tools = '';
// Exercise relative paths away from the checkout; the build also rejects external runtime imports.
const run = (...args: string[]) =>
  spawnSync(native ? path.join(tools, 'math.native') : 'bun', native ? args : [path.join(tools, 'math.mjs'), ...args], {
    cwd: directory,
    encoding: 'utf8',
    timeout: 20_000,
  });

describe('bundled Agent commands', () => {
  beforeAll(() => {
    directory = fs.mkdtempSync(path.join(os.tmpdir(), 'theorem-os-agent-tools-'));
    tools = path.join(directory, 'tools');
    fs.mkdirSync(tools);
    const buildArgs = [
      builder,
      '--out',
      tools,
      ...(native ? ['--rust-tools', native] : []),
      ...(addon ? ['--native-process', addon] : []),
    ];
    const built = spawnSync('bun', buildArgs, {
      encoding: 'utf8',
      timeout: 60_000,
    });
    expect(built.status, built.stderr).toBe(0);
    expect(JSON.parse(built.stdout).files).toEqual(
      [
        ...commands.map(command => command + (nativeCommands.has(command) ? '.native' : '.mjs')),
        'math.mjs',
        ...(addon ? ['theoremos-process.node'] : []),
        ...(native ? ['math.native', 'bun'] : []),
      ].sort(),
    );
  }, 90_000);
  afterAll(() => fs.rmSync(directory, { recursive: true, force: true }));

  it('preserves files when --out names a nonempty directory', () => {
    const output = path.join(directory, 'existing-output');
    fs.mkdirSync(output);
    const notes = path.join(output, 'notes.txt');
    fs.writeFileSync(notes, 'Keep this file.\n');
    const built = spawnSync('bun', [builder, '--out', output], { encoding: 'utf8', timeout: 20_000 });
    expect(built.status).toBe(1);
    expect(built.stderr).toContain('output must be an empty directory');
    expect(fs.readdirSync(output)).toEqual(['notes.txt']);
    expect(fs.readFileSync(notes, 'utf8')).toBe('Keep this file.\n');
  });

  it('does not publish or leave staging files behind after a compile failure', () => {
    const parent = path.join(directory, 'failed-build');
    const checkout = path.join(parent, 'checkout');
    fs.mkdirSync(path.join(checkout, 'scripts'), { recursive: true });
    for (const name of ['bin', 'node_modules', 'resources', 'src'])
      fs.symlinkSync(path.resolve(name), path.join(checkout, name), 'dir');
    for (const name of ['scripts/build-agent-tools.ts', 'scripts/build-math-resources.ts', 'tsconfig.json'])
      fs.copyFileSync(path.resolve(name), path.join(checkout, name));

    // Missing tool entry points cause esbuild to fail after staging the resources.
    const built = spawnSync(
      'bun',
      [path.join(checkout, 'scripts/build-agent-tools.ts'), '--out', path.join(parent, 'tools')],
      { encoding: 'utf8', timeout: 20_000 },
    );
    expect(built.status).toBe(1);
    expect(built.stderr).toContain('Could not resolve "scripts/mathematics/');
    expect(fs.readdirSync(parent)).toEqual(['checkout']);
  });

  it.runIf(addon && !native)('requires the sealed process module for source-only bundles', () => {
    const file = path.join(tools, 'theoremos-process.node');
    expect(fs.statSync(file).mode & 0o222).toBe(0);
    expect(run('hub', '--help').status).toBe(0);
    fs.chmodSync(file, 0o644);
    try {
      const failed = run('hub', '--help');
      expect(failed.status).toBe(1);
      expect(failed.stderr).toContain('math_native_process_digest_invalid');
    } finally {
      fs.chmodSync(file, 0o444);
    }
  });

  it('runs without the application and answers as bin/math.ts does', () => {
    for (const file of fs.readdirSync(tools).filter(file => file.endsWith('.mjs')))
      expect(fs.readFileSync(path.join(tools, file), 'utf8')).not.toContain(process.cwd());
    fs.copyFileSync(fixture, path.join(directory, 'input.json'));
    const bundled = run('check-finite', '--input', 'input.json');
    const source = spawnSync('bun', ['bin/math.ts', 'check-finite', '--input', fixture], {
      encoding: 'utf8',
      timeout: 10_000,
    });
    expect(bundled.status, bundled.stderr).toBe(0);
    expect(JSON.parse(bundled.stdout)).toEqual(JSON.parse(source.stdout));
    expect(JSON.parse(bundled.stdout)).toMatchObject({ satisfyingCount: 5, trust: 'advisory', complete: true });
  });

  it('gives every command its usage and refuses names it does not have', () => {
    for (const command of native ? nativeCommands : commands) {
      const help = run(command, '--help');
      expect(help.status, `${command}: ${help.stderr}`).toBe(0);
      expect(help.stdout).toContain(`theorem-os ${command}`);
    }
    const unknown = run('benchmark');
    expect(unknown.status).toBe(1);
    for (const command of native ? nativeCommands : commands)
      expect(unknown.stderr + unknown.stdout).toContain(command);
    expect(run('../check-finite').status).toBe(1);
  });

  it.skipIf(native)('describes candidate tagging as advisory in the bundled check-lean help', () => {
    const help = run('check-lean', '--help');
    expect(help.status, help.stderr).toBe(0);
    expect(help.stdout).toMatch(/--candidate[^\n]*advisory/u);
    expect(help.stdout).not.toMatch(/delivery:|adopt|theoremos_team/iu);
  });

  it('dispatches tactic-probe help from math.mjs', () => {
    const help = spawnSync('bun', [path.join(tools, 'math.mjs'), 'tactic-probe', '--help'], {
      cwd: directory,
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(help.status, help.stderr).toBe(0);
    expect(help.stdout).toContain('Usage: theorem-os tactic-probe');
    expect(help.stdout).toContain('Results are advisory');
  });

  it.skipIf(!native)('dispatches migrated worker commands with an empty PATH', () => {
    for (const command of nativeCommands) {
      const help = spawnSync(path.join(tools, 'math.native'), [command, '--help'], {
        cwd: directory,
        encoding: 'utf8',
        env: { ...process.env, PATH: '' },
      });
      expect(help.status, help.stderr).toBe(0);
      expect(help.stdout).toContain('theorem-os ' + command);
    }
  });

  it('reads uninstalled library modules without checkout access and queues host installation requests', () => {
    const file = 'Submission/Library/Demo/Identity.lean';
    const source =
      'namespace Demo\nsection\nvariable {α : Type} (a : α)\n' +
      'theorem identity : a = a := by\n  -- SOURCE_BODY_ONLY\n  rfl\n' +
      '-- Additional module context.\n'.repeat(120) +
      'end\nend Demo\n';
    const catalog = writeLibraryCatalog(path.join(directory, 'release'), {
      id: 'fixture/standalone',
      revision: 'v1',
      environment: 'standard',
      packs: [
        {
          schema: LIBRARY_PACK_SCHEMA,
          modules: [
            {
              file,
              source,
              origin: {
                kind: 'upstream',
                repository: 'offline-fixture',
                commit: 'a'.repeat(40),
                file: 'Identity.lean',
              },
            },
          ],
        },
      ],
    });
    const receipt = bootstrapLeanTask(path.join(directory, 'worktree'), {
      source: 'theorem target : True := by sorry\n',
      task: 'Prove the target.',
    });
    const worktree = receipt.workspaceRoot;
    const problem = readSolverProblem(worktree, receipt.activeProblemPath);
    writeLibraryAccess(problem, worktree, { file: catalog.file, digest: catalog.digest });
    const sourceBytes = fs.readFileSync(catalog.file);
    const object = path.join(path.dirname(catalog.file), 'objects', mathDigest(source) + '.lean');
    const command = (...args: string[]) =>
      native
        ? run('library', ...args, '--worktree', worktree)
        : spawnSync(
            'node',
            [
              '--permission',
              ...(addon ? ['--allow-addons'] : []),
              `--allow-fs-read=${directory}`,
              `--allow-fs-write=${worktree}`,
              '--input-type=module',
              '--eval',
              'const command = await import(process.argv[1]); console.log(JSON.stringify(command.main(process.argv.slice(2))));',
              path.join(tools, 'library.mjs'),
              ...args,
              '--worktree',
              worktree,
            ],
            { cwd: directory, encoding: 'utf8', timeout: 20_000 },
          );
    const searched = command('search', '--query', 'Demo.identity');
    expect(searched.status, searched.stderr).toBe(0);
    expect(JSON.parse(searched.stdout)).toMatchObject({
      library: { catalogDigest: catalog.digest },
      hits: [expect.objectContaining({ name: 'Demo.identity', file, installation: 'not-installed' })],
    });
    expect(searched.stdout).not.toContain('SOURCE_BODY_ONLY');

    let text = '',
      offset = 0;
    do {
      const result = command('get', '--name', 'Demo.identity', '--offset', String(offset), '--max-bytes', '1600');
      expect(result.status, result.stderr).toBe(0);
      expect(Buffer.byteLength(result.stdout.trim())).toBeLessThanOrEqual(1600);
      const page = JSON.parse(result.stdout);
      expect(page).toMatchObject({
        declaration: { name: 'Demo.identity', file, sourceDigest: mathDigest(source) },
        installation: 'not-installed',
        source: { offset },
      });
      text += page.source.text;
      if (page.source.nextOffset === null) {
        expect(page.source.complete).toBe(true);
        break;
      }
      expect(page.source.nextOffset).toBeGreaterThan(offset);
      offset = page.source.nextOffset;
    } while (offset < source.length);
    expect(offset).toBeGreaterThan(0);
    expect(text).toBe(source);

    // Node's permission model disables fchmod even within allowed paths; durable request writes use the normal Agent runtime.
    const requested = run(
      'library',
      'request',
      '--worktree',
      worktree,
      '--name',
      'Demo.identity',
      '--reason',
      'Use the identity theorem.',
    );
    expect(requested.status, requested.stderr).toBe(0);
    expect(JSON.parse(requested.stdout)).toMatchObject({ status: 'queued' });
    expect(JSON.parse(fs.readFileSync(path.join(worktree, LIBRARY_REQUEST_FILE), 'utf8'))).toMatchObject({
      catalogDigest: catalog.digest,
      problemReceiptDigest: problem.receiptDigest,
      names: ['Demo.identity'],
    });
    expect(fs.readFileSync(catalog.file)).toEqual(sourceBytes);
    expect(fs.readFileSync(object, 'utf8')).toBe(source);
    expect(fs.existsSync(path.join(worktree, problem.projectRelative, file))).toBe(false);
  });

  it('searches a saved declaration index without source-tree access', () => {
    const index = path.join(directory, 'DECLARATIONS.jsonl');
    fs.writeFileSync(
      index,
      JSON.stringify({
        name: 'Sample.owned',
        kind: 'theorem',
        file: 'Submission.lean',
        line: 3,
        sorry: false,
        type: 'owned : True',
      }) + '\n',
    );
    const result = run('declarations', 'search', '--index', index, '--query', 'owned');
    expect(result.status, result.stderr).toBe(0);
    expect(JSON.parse(result.stdout)).toMatchObject({
      authority: 'lexical-source-index',
      hits: [{ name: 'Sample.owned', file: 'Submission.lean', line: 3 }],
    });
  });
});
