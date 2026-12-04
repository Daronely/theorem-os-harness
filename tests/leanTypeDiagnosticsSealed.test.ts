import fs from 'node:fs';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { text } from 'node:stream/consumers';
import os from 'node:os';
import path from 'node:path';
import { expect, it, vi } from 'vitest';
import { checkLeanType } from '../src/math/leanTypeDiagnostics';
import { runLeanDiagnostics } from '../src/math/leanDiagnostics';
import { readLeanResidualGoals } from '../src/math/leanResidualGoals';
import { runLeanProcess } from '../src/math/mathProcess';
import { mathDigest } from '../src/math/mathRuntimeIo';
import {
  prepareMathProofEnvironment,
  mathProofEnvironmentWorkerEnvironment,
  resolveMathProofEnvironment,
  MATH_PROOF_ENVIRONMENT_ENV,
} from '../src/math/mathProofEnvironment';

it.skipIf(process.env.DEEPSCIENTIST_TEST_FUSE !== '1')(
  'elaborates a type and reads a complete residual through a real sealed nested worker environment',
  async () => {
    const directory = fs.realpathSync(fs.mkdtempSync(path.join('/var/tmp', 'typed-sealed-worker-')));
    const toolchain = 'leanprover/lean4:v4.31.0';
    const bin = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.31.0/bin');
    const env = {
      ...process.env,
      ELAN_HOME: path.join(os.homedir(), '.elan'),
      PATH: `${bin}:${process.env.PATH ?? '/usr/bin:/bin'}:/usr/sbin`,
    };
    const project = path.join(directory, 'project'),
      packages = path.join(directory, 'packages');
    const worker = path.join(directory, 'workers/researcher/generated/problem');
    const library = path.join(packages, 'toy'),
      output = path.join(library, '.lake/build/lib/lean/SealedFixture.olean');
    let proof: Awaited<ReturnType<typeof prepareMathProofEnvironment>> | undefined;
    try {
      fs.mkdirSync(path.dirname(output), { recursive: true });
      fs.writeFileSync(path.join(library, 'lakefile.toml'), 'name = "toy"\n[[lean_lib]]\nname = "SealedFixture"\n');
      fs.writeFileSync(
        path.join(library, 'SealedFixture.lean'),
        'namespace Fixture\nstructure Box where\n  value : Nat\nend Fixture\n',
      );
      const compile = await runLeanProcess(
        path.join(bin, 'lean'),
        ['-R', library, '-o', output, 'SealedFixture.lean'],
        { cwd: library, env, timeoutMs: Infinity },
      );
      expect(compile.exitCode, compile.stdout + compile.stderr).toBe(0);
      for (const root of [project, worker]) {
        fs.mkdirSync(root, { recursive: true });
        fs.writeFileSync(path.join(root, 'lean-toolchain'), `${toolchain}\n`);
        fs.writeFileSync(
          path.join(root, 'lakefile.toml'),
          'name = "sealed_type_fixture"\n[[require]]\nname = "toy"\npath = ".lake/packages/toy"\n',
        );
        fs.writeFileSync(
          path.join(root, 'lake-manifest.json'),
          JSON.stringify({
            version: '1.2.0',
            name: 'sealed_type_fixture',
            packagesDir: '.lake/packages',
            lakeDir: '.lake',
            packages: [
              {
                name: 'toy',
                scope: '',
                type: 'path',
                dir: '.lake/packages/toy',
                inherited: false,
                configFile: 'lakefile.toml',
                manifestFile: 'lake-manifest.json',
              },
            ],
          }),
        );
        fs.writeFileSync(path.join(root, 'Dependency.lean'), 'import SealedFixture\ndef localValue : Nat := 7\n');
        fs.writeFileSync(
          path.join(root, 'Submission.lean'),
          'import Dependency\nnamespace Geometry\nopen Fixture\n' +
            'theorem original : True := by\n  skip\nend Geometry\n',
        );
      }
      proof = await prepareMathProofEnvironment(project, packages, { env, cacheRoot: path.join(directory, 'cache') });
      const host = { ...env, [MATH_PROOF_ENVIRONMENT_ENV]: proof.environmentValue };
      const mapped = mathProofEnvironmentWorkerEnvironment(worker, host);
      const identity = resolveMathProofEnvironment(worker, mapped)!.identity;
      const original = fs.readFileSync(path.join(worker, 'Submission.lean'));
      expect(fs.existsSync(path.join(worker, '.lake/packages'))).toBe(false);
      const result = await checkLeanType({
        projectRoot: worker,
        file: 'Submission.lean',
        context: 'Geometry.original',
        type: 'Box -> Nat',
        env: mapped,
        timeoutMs: Infinity,
      });
      expect(result.status, result.stdout + result.stderr).toBe('elaborated');
      expect(result).toMatchObject({ type: 'Fixture.Box \u2192 Nat', exitCode: 0, proofAcceptance: 'not-assessed' });
      const clone = path.join(worker, path.dirname(result.artifact.path), 'project');
      expect(resolveMathProofEnvironment(clone, mapped)!.identity).toBe(identity);
      expect(fs.realpathSync(path.join(clone, '.lake/packages'))).toBe(
        fs.realpathSync(resolveMathProofEnvironment(worker, mapped)!.packagesRoot),
      );
      expect(fs.readFileSync(path.join(worker, 'Submission.lean'))).toEqual(original);
      expect(fs.existsSync(path.join(worker, '.lake/build'))).toBe(false);
      const diagnostics = await runLeanDiagnostics({
        projectRoot: worker,
        files: ['Submission.lean'],
        env: mapped,
        timeoutMs: Infinity,
      });
      expect(diagnostics).toMatchObject({ exitCode: 1, timedOut: false });
      const standalone = process.env.THEOREMOS_TEST_AGENT_BINARY;
      if (standalone) {
        const candidate = 'research:' + '8'.repeat(64);
        const cmd = ['check-lean', '--workspace', worker, '--file', 'Submission.lean', '--candidate', candidate];
        const run = async (args: string[] = cmd, environment = mapped, cancelWaiting = false) => {
          const child = spawn(standalone, args, { env: environment, stdio: ['ignore', 'pipe', 'pipe'] });
          if (cancelWaiting) {
            let events = '';
            child.stderr.on('data', chunk => {
              events += chunk.toString();
              if (events.includes('"lean_lock_waiting"')) child.kill('SIGTERM');
            });
          }
          const [code, stdout, stderr] = await Promise.all([
            new Promise<number | null>((resolve, reject) => child.once('error', reject).once('close', resolve)),
            text(child.stdout),
            text(child.stderr),
          ]);
          expect(stdout, stderr).not.toBe('');
          return { code, report: JSON.parse(stdout) };
        };
        const failed = await run();
        expect(failed.code).toBe(1);
        expect(failed.report).toMatchObject({
          classification: 'lean',
          sourceDigest: diagnostics.sourceDigest,
          environmentDigest: diagnostics.environmentDigest,
          candidate: { ref: candidate, file: 'Submission.lean' },
          diagnosticArtifacts: diagnostics.diagnosticArtifacts,
          phases: [
            { file: 'Dependency.lean', cached: true },
            { file: 'Submission.lean', cached: false },
          ],
          firstBlocking: diagnostics.firstBlocking,
        });
        const query = [...cmd.slice(0, -2), '--type', 'Box -> Nat', '--context', 'Geometry.original'];
        const typed = await run(query);
        expect(typed.report, JSON.stringify(typed.report)).toMatchObject({
          status: 'elaborated',
          classification: 'success',
          type: result.type,
          context: result.context,
          environment: result.environment,
          proofAcceptance: 'not-assessed',
          projectionDigest: result.projectionDigest,
          sourceSnapshotDigest: result.sourceSnapshotDigest,
          sourceFiles: result.sourceFiles,
        });
        const manifest = fs.readFileSync(path.join(worker, typed.report.artifact.path));
        expect(mathDigest(manifest)).toBe(typed.report.artifact.digest);
        const reference = typed.report.diagnosticArtifacts.at(-1);
        expect(mathDigest(fs.readFileSync(path.join(worker, reference.path)))).toBe(reference.digest);
        const term = 'fun b => b.value';
        const applied = await run([...query, '--expression', term]);
        const hosted = await checkLeanType({
          projectRoot: worker,
          file: 'Submission.lean',
          context: 'Geometry.original',
          type: 'Box -> Nat',
          expression: term,
          env: mapped,
          timeoutMs: Infinity,
        });
        expect(applied.report).toMatchObject({
          status: 'elaborated',
          type: result.type,
          expression: term,
          projectionDigest: hosted.projectionDigest,
          constants: hosted.constants,
          evidence: 'advisory-application-elaboration',
        });
        expect(applied.report.constants).toContain('Fixture.Box.value');
        const fromHost = await run(
          ['check-lean', '--workspace', project, '--file', 'Submission.lean', ...query.slice(-4), '--expression', term],
          host,
        );
        expect(fromHost.report, JSON.stringify(fromHost.report)).toMatchObject({
          status: 'elaborated',
          classification: 'success',
          type: applied.report.type,
          constants: applied.report.constants,
          sourceSnapshotDigest: applied.report.sourceSnapshotDigest,
          projectionDigest: applied.report.projectionDigest,
          environment: applied.report.environment,
        });
        const rejected = await run([...query, '--expression', 'noSuchFixtureName']);
        expect(rejected.report).toMatchObject({
          status: 'failed',
          classification: 'lean',
          proofAcceptance: 'not-assessed',
        });
        expect(rejected.report).not.toHaveProperty('type');
        const lock = path.join(directory, 'lean.lock');
        const holding = spawn('/usr/bin/flock', [lock, '/bin/sh', '-c', 'echo locked; read release'], {
          stdio: ['pipe', 'pipe', 'pipe'],
        });
        try {
          await once(holding.stdout, 'data');
          const waiting = { ...mapped, DEEPSCIENTIST_MATH_LEAN_LOCK: lock };
          const stopped = await run(query, waiting, true);
          expect(stopped.report).toMatchObject({ classification: 'cancelled', aborted: true, status: 'failed' });
          expect(stopped.report).not.toHaveProperty('type');
          const expired = await run([...query, '--timeout-seconds', '1'], waiting);
          expect(expired.code).toBe(124);
          expect(expired.report).toMatchObject({ classification: 'timeout', timedOut: true, status: 'failed' });
        } finally {
          const stopped = once(holding, 'close');
          holding.stdin.end('release\n');
          await stopped;
        }
        expect(fs.readFileSync(path.join(worker, 'Submission.lean'))).toEqual(original);
        // A source contract violation must fail before another compiler process starts.
        const constraints = path.join(worker, '.lake/source-constraints.json');
        fs.writeFileSync(
          constraints,
          JSON.stringify({
            trustedFiles: { 'Submission.lean': '0'.repeat(64) },
            declarations: {},
            sourceStructure: {},
          }),
        );
        expect((await run()).report).toMatchObject({
          classification: 'source',
          leanStarted: false,
          error: { message: 'math_trusted_source_changed' },
        });
        fs.rmSync(constraints);
      }
      const consumer = {
        taskId: 'original',
        taskDigest: mathDigest('original-version'),
        theoremName: 'Geometry.original',
        proofPath: 'Submission.lean',
      };
      const goals = readLeanResidualGoals({ projectRoot: worker, env: mapped, consumers: [consumer] });
      expect(goals).toHaveLength(1);
      expect(goals[0]).toMatchObject({ consumer, authority: 'advisory-lean-process', goalText: '\u22a2 True' });
      fs.appendFileSync(path.join(worker, 'Dependency.lean'), '\n-- new diagnostic inputs\n');
      expect(readLeanResidualGoals({ projectRoot: worker, env: mapped, consumers: [consumer] })).toEqual([]);
    } finally {
      await proof?.dispose();
      fs.rmSync(directory, { recursive: true, force: true });
    }
  },
  60_000,
);

vi.mock('../src/math/nativeProcess', async importOriginal => {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return importOriginal();
  const handle = { exports: {} };
  process.dlopen(handle, addon);
  return { nativeProcess: handle.exports };
});
