import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mathDigest, writeMathJsonDurable } from '../src/math/mathRuntimeIo';
import {
  assertMathBuildAgentTools,
  mathBuildFile,
  mathBuildSource,
  readMathBuildManifest,
  readMathBuildManifestDigest,
  MATH_BUILD_INPUTS,
  MATH_RUNTIME_BUNDLES,
} from '../src/math/mathBuildManifest';
import { researchLeanHealthCheck } from '../src/solver/researchToolGuide';
import { readMathAgentSkill } from '../src/runtime/agentSkills';
import { writeSolverRunState } from '../src/solver/archive';
import { git } from '../src/solver/problem';
import { prepareResearchSkill, researchSkillIdentity } from '../src/solver/researchSkill';
import { localExample, solverState } from './helpers/solver';

const roots: string[] = [];
const temp = () => {
  const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'standalone-math-')));
  roots.push(directory);
  return directory;
};
afterEach(() => {
  vi.restoreAllMocks();
  for (const directory of roots.splice(0)) fs.rmSync(directory, { recursive: true, force: true });
});

describe('standalone build identity', () => {
  it('reuses unchanged file hashes and detects edits with restored modification times', () => {
    const root = temp(),
      file = path.join(root, 'input.txt');
    fs.writeFileSync(file, 'original');
    const before = mathBuildFile(file),
      stat = fs.statSync(file);
    const read = vi.spyOn(fs, 'readSync');
    expect(mathBuildFile(file)).toEqual(before);
    expect(read).not.toHaveBeenCalled();
    fs.writeFileSync(file, 'modified');
    fs.utimesSync(file, stat.atime, stat.mtime);
    expect(mathBuildFile(file).sha256).not.toBe(before.sha256);
    expect(read).toHaveBeenCalled();
    fs.writeFileSync(file + '.new', 'replacement');
    fs.renameSync(file + '.new', file);
    expect(mathBuildFile(file).sha256).toBe(crypto.createHash('sha256').update('replacement').digest('hex'));
  });

  it('avoids identical durable writes while repairing modified or missing outputs', () => {
    const root = temp(),
      file = path.join(root, 'state.json'),
      value = { turns: 1 };
    writeMathJsonDurable(file, value);
    const rename = vi.spyOn(fs, 'renameSync');
    writeMathJsonDurable(file, value);
    expect(rename).not.toHaveBeenCalled();
    fs.writeFileSync(file, 'changed');
    writeMathJsonDurable(file, value);
    expect(JSON.parse(fs.readFileSync(file, 'utf8'))).toEqual(value);
    fs.unlinkSync(file);
    writeMathJsonDurable(file, value);
    expect(JSON.parse(fs.readFileSync(file, 'utf8'))).toEqual(value);
    expect(rename).toHaveBeenCalledTimes(2);
  });

  function fixture() {
    const directory = temp();
    const root = path.join(directory, 'source');
    fs.mkdirSync(root);
    for (const relative of MATH_BUILD_INPUTS) {
      const file = path.join(root, relative);
      fs.mkdirSync(path.dirname(file), { recursive: true });
      fs.writeFileSync(file, 'fixture');
    }
    fs.writeFileSync(
      path.join(root, 'extraction.json'),
      JSON.stringify({ schema: 'deepscientist.math.extraction.v1', sourceCommit: 'a'.repeat(40) }),
    );
    const source = path.join(root, 'src', 'Proof.ts');
    fs.mkdirSync(path.dirname(source));
    fs.writeFileSync(source, 'export const originalTarget = true;');
    const bundleRoot = path.join(directory, 'bundles');
    fs.mkdirSync(bundleRoot);
    for (const name of MATH_RUNTIME_BUNDLES) fs.writeFileSync(path.join(bundleRoot, name), 'bundle');
    const manifest = {
      schema: 'deepscientist.math.build-manifest.v1',
      buildId: crypto.randomUUID(),
      startedAt: new Date(100).toISOString(),
      finishedAt: new Date(200).toISOString(),
      source: mathBuildSource(root),
      bundleRoot,
      bundles: MATH_RUNTIME_BUNDLES.map(name => mathBuildFile(path.join(bundleRoot, name))),
    };
    const file = path.join(directory, 'manifest.json');
    fs.writeFileSync(file, JSON.stringify(manifest));
    fs.chmodSync(file, 0o400);
    return { root, source, bundleRoot, file, manifest };
  }
  it('loads without a Git repository and rejects a changed mathematical source', () => {
    const f = fixture();
    expect(readMathBuildManifest(f.file, f.root, f.bundleRoot)).toEqual(f.manifest);
    fs.writeFileSync(f.source, 'export const originalTarget = false;');
    expect(() => readMathBuildManifest(f.file, f.root, f.bundleRoot)).toThrow('math_build_source_changed');
  });
  it('binds the raw manifest bytes and rejects a valid replacement at the same path', () => {
    const f = fixture();
    const original = fs.readFileSync(f.file);
    const digest = crypto.createHash('sha256').update(original).digest('hex');
    expect(readMathBuildManifestDigest(f.file, f.root, f.bundleRoot, digest)).toBe(digest);

    const replacement = f.file + '.other';
    const changed = Buffer.concat([original, Buffer.from('\n')]);
    fs.writeFileSync(replacement, changed, { mode: 0o400 });
    fs.renameSync(replacement, f.file);
    expect(readMathBuildManifest(f.file, f.root, f.bundleRoot)).toEqual(f.manifest);
    expect(readMathBuildManifestDigest(f.file, f.root, f.bundleRoot)).toBe(
      crypto.createHash('sha256').update(changed).digest('hex'),
    );
    expect(() => readMathBuildManifestDigest(f.file, f.root, f.bundleRoot, digest)).toThrow(
      'math_build_manifest_changed',
    );
  });
  it('rejects a renamed source even when the file count, sizes and contents stay the same', () => {
    const f = fixture();
    readMathBuildManifest(f.file, f.root, f.bundleRoot);
    fs.renameSync(f.source, path.join(path.dirname(f.source), 'RenamedProof.ts'));
    expect(() => readMathBuildManifest(f.file, f.root, f.bundleRoot)).toThrow('math_build_source_changed');
  });
  it('rejects changed solver bundles', () => {
    const f = fixture();
    fs.writeFileSync(path.join(f.bundleRoot, MATH_RUNTIME_BUNDLES[0]), 'changed');
    expect(() => readMathBuildManifest(f.file, f.root, f.bundleRoot)).toThrow('math_build_artifact_changed');
  });
  it('rejects source links into an external checkout', () => {
    const f = fixture();
    fs.symlinkSync(f.source, path.join(f.root, 'src', 'external.ts'));
    expect(() => mathBuildSource(f.root)).toThrow('math_build_source_symlink');
  });
  it('rejects writable manifests and unexpected extra bundles', () => {
    const f = fixture();
    fs.chmodSync(f.file, 0o600);
    expect(() => readMathBuildManifest(f.file, f.root, f.bundleRoot)).toThrow('math_build_manifest_not_frozen');
    fs.writeFileSync(
      f.file,
      JSON.stringify({ ...f.manifest, bundles: [...f.manifest.bundles, f.manifest.bundles[0]] }),
    );
    fs.chmodSync(f.file, 0o400);
    expect(() => readMathBuildManifest(f.file, f.root, f.bundleRoot)).toThrow('math_build_manifest_invalid');
  });
  function buildCheckout(addon?: string) {
    const directory = temp();
    const root = path.join(directory, 'source');
    const state = path.join(directory, 'state');
    fs.mkdirSync(root);
    for (const name of ['src', 'bin', 'resources', 'scripts', 'skills', ...MATH_BUILD_INPUTS])
      fs.cpSync(path.resolve(name), path.join(root, name), { recursive: true });
    fs.symlinkSync(fs.realpathSync('node_modules'), path.join(root, 'node_modules'), 'dir');
    const rebuild = () =>
      spawnSync('bun', ['scripts/build.ts', '--state-root', state, ...(addon ? ['--native-process', addon] : [])], {
        cwd: root,
        encoding: 'utf8',
        timeout: 15_000,
      });
    const build = rebuild();
    expect(build.status, build.stderr).toBe(0);
    const { buildManifestRef, bundleRoot, bundleCount } = JSON.parse(build.stdout) as {
      buildManifestRef: string;
      bundleRoot: string;
      bundleCount: number;
    };
    expect(bundleCount).toBe(1);
    return { root, state, rebuild, buildManifestRef, bundleRoot };
  }

  it.runIf(process.platform === 'linux')('checks the solver copy of the packaged native addon', () => {
    const addon = path.join(temp(), 'native-fixture.node');
    fs.writeFileSync(addon, 'native payload fixture');
    const { root, buildManifestRef, bundleRoot } = buildCheckout(addon);
    const solverAddon = path.join(bundleRoot, 'theoremos-process.node');
    const verify = () => readMathBuildManifest(buildManifestRef, root, bundleRoot, 'runtime');
    expect(verify().bundleRoot).toBe(bundleRoot);

    fs.unlinkSync(solverAddon);
    expect(verify).toThrow('math_build_artifact_changed');
    fs.writeFileSync(solverAddon, 'differing native bytes', { mode: 0o444 });
    expect(verify).toThrow('math_build_artifact_changed');
  });

  it('seeds a continuation through the frozen solver despite unrelated source changes', () => {
    const { root, buildManifestRef } = buildCheckout();
    const { directory, workspace, problem } = localExample('standalone-seed-');
    roots.push(directory);
    const taskDigest = mathDigest('Frozen task');
    const buildDigest = mathDigest(fs.readFileSync(buildManifestRef));
    const [archived, prepared] = ['archived', 'prepared'].map(runId => {
      const runtime = path.join(directory, `${runId}.runtime`);
      fs.mkdirSync(runtime, { mode: 0o700 });
      const worktree = path.join(runtime, 'worktree');
      git(workspace, ['worktree', 'add', '--quiet', '--detach', worktree, problem.baseCommit]);
      const state = solverState(problem, worktree, { runId, phase: 'prepared', taskDigest, buildDigest });
      if (runId === 'prepared') {
        state.researchMode = 'skill';
        state.coordination = 'independent';
        state.researchSkill = researchSkillIdentity(
          readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md')),
        );
        prepareResearchSkill(root, worktree, state.researchSkill, problem);
      }
      const file = path.join(runtime, 'state.json');
      writeSolverRunState(file, state);
      return file;
    });
    fs.writeFileSync(path.join(root, 'scripts', 'standalone-report.ts'), '// An unrelated report');
    const args = ['--source-run', archived!, '--run', prepared!, '--build-manifest', buildManifestRef];
    const invoke = (...entry: string[]) =>
      spawnSync('bun', [...entry, ...args], { cwd: root, encoding: 'utf8', timeout: 10_000 });
    const source = invoke('scripts/mathematics/seedContinuation.ts');
    expect(source.status).toBe(1);
    expect(source.stderr).toContain('math_build_source_changed');
    const bundled = invoke('bin/math.ts', 'continuation-seed');
    expect(bundled.status, bundled.stderr).toBe(0);
    expect(JSON.parse(bundled.stdout.trim().split('\n').at(-1)!)).toMatchObject({ stage: 'complete' });
  });

  it('keeps the prior bundle and manifest usable after a failed rebuild', () => {
    const { root, state, rebuild, buildManifestRef, bundleRoot } = buildCheckout();
    const entry = path.join(root, 'scripts/mathematics/runMathProof.ts');
    const original = fs.readFileSync(entry);
    fs.appendFileSync(entry, '\nexport const =\n');
    const failed = rebuild();
    expect(failed.stderr).toContain('Expected identifier');
    expect(failed.status).toBe(1);
    fs.writeFileSync(entry, original);
    expect(readMathBuildManifest(buildManifestRef, root, bundleRoot).bundleRoot).toBe(path.join(root, 'out/main'));
    expect(fs.readdirSync(path.join(state, 'builds'))).toEqual([path.basename(path.dirname(buildManifestRef))]);

    const rebuilt = rebuild();
    expect(rebuilt.status, rebuilt.stderr).toBe(0);
    const next = JSON.parse(rebuilt.stdout);
    expect(next.buildManifestRef).not.toBe(buildManifestRef);
    expect(readMathBuildManifest(next.buildManifestRef, root, bundleRoot).bundles).toEqual(
      readMathBuildManifest(buildManifestRef, root, bundleRoot).bundles,
    );
  });

  it('freezes proof bundles and agent tools while keeping unrelated edits out of the runtime scope', () => {
    const { root, buildManifestRef, bundleRoot } = buildCheckout();
    const verify = (scope: 'runtime' | 'source' = 'runtime') =>
      readMathBuildManifest(buildManifestRef, root, bundleRoot, scope);
    const manifest = verify('source');
    expect(manifest.schema).toBe('deepscientist.math.build-manifest.v4');
    if (manifest.schema !== 'deepscientist.math.build-manifest.v4') throw new Error('wrong build schema');
    expect(fs.readdirSync(bundleRoot).sort()).toEqual(['agent-tools', 'math-solver.js', 'resources']);

    const hosted = path.join(temp(), 'agent-tools');
    const tools = path.join(bundleRoot, 'agent-tools');
    fs.cpSync(tools, hosted, { recursive: true });
    assertMathBuildAgentTools(manifest, hosted);
    fs.appendFileSync(path.join(hosted, 'declarations.mjs'), '\n');
    expect(() => assertMathBuildAgentTools(manifest, hosted)).toThrow('math_build_artifact_changed');

    fs.unlinkSync(path.join(root, 'node_modules'));
    const help = spawnSync('bun', ['bin/math.ts', 'declarations', '--help'], {
      cwd: root,
      encoding: 'utf8',
      timeout: 10_000,
    });
    expect(help.status, help.stderr).toBe(0);
    expect(help.stdout).toContain('Usage: theorem-os declarations');
    expect(verify().bundleRoot).toBe(bundleRoot);

    const legacy = temp();
    const v2File = path.join(legacy, 'v2.json');
    const v3File = path.join(legacy, 'v3.json');
    const bundles = MATH_RUNTIME_BUNDLES.map(name => {
      const bundle = path.join(bundleRoot, name);
      if (!fs.existsSync(bundle)) fs.writeFileSync(bundle, '// legacy tool fixture');
      return mathBuildFile(bundle);
    });
    const { agentTools: _agentTools, ...v2 } = manifest;
    writeMathJsonDurable(v2File, { ...v2, bundles, schema: 'deepscientist.math.build-manifest.v2' }, 0o400);
    writeMathJsonDurable(v3File, { ...manifest, bundles, schema: 'deepscientist.math.build-manifest.v3' }, 0o400);
    expect(readMathBuildManifest(v3File, root, bundleRoot).schema).toBe('deepscientist.math.build-manifest.v3');
    const declarations = path.join(tools, 'declarations.mjs');
    const declarationsBytes = fs.readFileSync(declarations);
    fs.unlinkSync(declarations);
    expect(() => verify()).toThrow('math_build_artifact_changed');
    expect(() => readMathBuildManifest(v3File, root, bundleRoot)).toThrow('math_build_artifact_changed');
    expect(readMathBuildManifest(v2File, root, bundleRoot).schema).toBe('deepscientist.math.build-manifest.v2');
    fs.writeFileSync(declarations, declarationsBytes);

    fs.writeFileSync(path.join(root, 'scripts', 'standalone-report.ts'), '// A local reporting script');
    expect(verify().bundleRoot).toBe(bundleRoot);
    expect(() => readMathBuildManifest(buildManifestRef, root, bundleRoot)).toThrow('math_build_source_changed');

    const resource = 'resources/theorem-os-library/search-data.json';
    const copy = path.join(bundleRoot, resource);
    const contents = fs.readFileSync(copy);
    fs.appendFileSync(copy, '\n');
    expect(verify).toThrow('math_build_artifact_changed');
    fs.writeFileSync(copy, contents);
    for (const relative of [
      resource,
      'src/solver/run.ts',
      'skills/theoremos-research/references/lean.md',
      'scripts/mathematics/library.ts',
      'src/solver/declarationSearch.ts',
    ]) {
      const file = path.join(root, relative);
      const contents = fs.readFileSync(file);
      fs.appendFileSync(file, '\n');
      expect(verify, relative).toThrow('math_build_source_changed');
      fs.writeFileSync(file, contents);
    }
  });

  it('runs the local and isolated Lean environment probes through the same packaged checker', () => {
    const { root, bundleRoot } = buildCheckout();
    const project = path.join(temp(), 'lean project');
    fs.mkdirSync(project);
    const projection = path.join(project, 'environment.json');
    fs.writeFileSync(projection, '{}');
    const hosted = path.join(temp(), 'agent-tools');
    fs.cpSync(path.join(bundleRoot, 'agent-tools'), hosted, { recursive: true });
    const local = researchLeanHealthCheck(root, project);
    const isolated = researchLeanHealthCheck(root, project, path.join(hosted, 'math.mjs'));
    for (const { arguments: args } of [local, isolated]) {
      const result = spawnSync('bun', args, {
        cwd: hosted,
        env: { ...process.env, DEEPSCIENTIST_MATH_ENV_FILE: projection },
        encoding: 'utf8',
        timeout: 10_000,
      });
      expect(result.stderr).toBe('');
      expect(result.status).toBe(1);
      expect(JSON.parse(result.stdout)).toMatchObject({
        schema: 'theoremos.lean-environment-health.v1',
        projectRoot: project,
        status: 'infrastructure-error',
        error: { stage: 'environment' },
      });
    }
    expect(local.arguments[0]).toBe(path.join(bundleRoot, 'agent-tools/math.mjs'));
  });
});

describe('standalone CLI', () => {
  const cli = path.resolve('bin/math.ts');
  it.each(['out/main/agent-tools/check-lean.mjs', 'out/main/check-lean.js'])(
    'runs the packaged Lean diagnostic at %s without a source tree or dependencies',
    bundlePath => {
      const checkout = temp();
      const entry = path.join(checkout, 'bin/math.ts');
      const bundle = path.join(checkout, bundlePath);
      fs.mkdirSync(path.dirname(entry));
      fs.mkdirSync(path.dirname(bundle), { recursive: true });
      fs.copyFileSync(cli, entry);
      fs.writeFileSync(bundle, 'console.log(JSON.stringify(process.argv.slice(2))); process.exitCode = 1;');
      const args = ['--file', 'folder with spaces/Submission.lean'];
      const result = spawnSync('bun', [entry, 'check-lean', ...args], { cwd: checkout, encoding: 'utf8' });
      expect(result.stderr).toBe('');
      expect(result.status).toBe(1);
      expect(JSON.parse(result.stdout)).toEqual(args);
    },
  );
  it('shows run help before building but directs proof runs to build the frozen bundle', () => {
    const checkout = temp();
    const entry = path.join(checkout, 'bin/math.ts');
    fs.mkdirSync(path.dirname(entry));
    fs.copyFileSync(cli, entry);
    fs.symlinkSync(path.resolve('scripts'), path.join(checkout, 'scripts'), 'dir');
    const help = spawnSync('bun', [entry, 'run', '--help'], { encoding: 'utf8', timeout: 10_000 });
    expect(help.status, help.stderr).toBe(0);
    expect(help.stdout).toContain('Usage: theorem-os run --workspace');
    const run = spawnSync('bun', [entry, 'run'], { encoding: 'utf8', timeout: 10_000 });
    expect(run.status).toBe(1);
    expect(run.stderr).toContain('bun run build');
    expect(fs.existsSync(path.join(checkout, 'out'))).toBe(false);
  });
  it('supports the search subcommand in an isolated direct-script wrapper', () => {
    const result = spawnSync('bun', ['scripts/mathematics/searchLean.ts', 'search-lean', '--help'], {
      encoding: 'utf8',
      timeout: 10_000,
      maxBuffer: 16384,
    });
    expect(result.status).toBe(0);
    expect(result.stdout).toContain('Usage: theorem-os search-lean');
  });
  it('lists the mathematical commands and rejects the removed runtime command', () => {
    const help = spawnSync('bun', [cli, '--help'], { encoding: 'utf8', timeout: 10_000, maxBuffer: 16_384 });
    expect(help.status).toBe(0);
    expect(help.stdout).toContain('bootstrap-imo');
    for (const command of ['doctor', 'example', 'formalize']) {
      expect(help.stdout).toContain(command);
      const commandHelp = spawnSync('bun', [cli, command, '--help'], {
        encoding: 'utf8',
        timeout: 10_000,
        maxBuffer: 16_384,
      });
      expect(commandHelp.status, commandHelp.stderr).toBe(0);
      expect(commandHelp.stdout).toContain(`theorem-os ${command}`);
    }
    const runtime = spawnSync('bun', [cli, 'runtime'], { encoding: 'utf8', timeout: 10_000, maxBuffer: 16_384 });
    expect(runtime.status).toBe(1);
    expect(runtime.stderr).toContain('Unknown command: runtime');
  });
  it('rejects invalid solver arguments without starting a background service', () => {
    const output = path.join(temp(), 'run.json');
    const result = spawnSync('bun', ['scripts/mathematics/runMathProof.ts', '--output', output], {
      encoding: 'utf8',
      timeout: 10_000,
      maxBuffer: 16_384,
    });
    expect(result.status).toBe(1);
    expect(result.stderr).toContain('--workspace is required');
    expect(fs.existsSync(output + '.runtime')).toBe(false);
  });
});
