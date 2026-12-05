import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { createServer } from 'node:http';
import { spawnSync } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { buildSync } from 'esbuild';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { bootstrapLeanTask } from '../src/math/leanTask';
import { mathBuildFile, mathBuildSource, MATH_BUILD_INPUTS, MATH_RUNTIME_BUNDLES } from '../src/math/mathBuildManifest';
import { mathDigest, writeMathJsonDurable } from '../src/math/mathRuntimeIo';
import { projectMathematicsRuntimeEnvironment } from '../src/math/mathRuntimeEnvironment';
import { readSolverRunState, writeSolverRunState } from '../src/solver/archive';
import { directRuntimeModules } from '../src/solver/modules/runtime';
import { runSolver } from '../src/solver/run';
import { tacticBatteryCacheTestDefines } from './helpers/tacticBatteryCache';

const stockCodex = process.env.THEOREMOS_TEST_STOCK_CODEX ?? 'codex';

const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const task = 'Prove the frozen original target using independently checked team helpers.';
let directory: string | undefined;
let connectivityServer: ReturnType<typeof createServer> | undefined;
afterEach(async () => {
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
  if (connectivityServer) {
    const server = connectivityServer;
    connectivityServer = undefined;
    await new Promise<void>((resolve, reject) => server.close(error => (error ? reject(error) : resolve())));
  }
  if (directory) fs.rmSync(directory, { recursive: true, force: true });
  directory = undefined;
});

// Freeze real source and all normal bundles so the dispatch build gate runs as in
// production. No model, adapter, manager, source checker or Lean verifier is mocked.
function freezeRuntime(root: string) {
  fs.mkdirSync(root);
  for (const relative of [...MATH_BUILD_INPUTS, 'src', 'scripts', 'bin', 'resources', 'skills']) {
    const destination = path.join(root, relative);
    fs.mkdirSync(path.dirname(destination), { recursive: true });
    fs.cpSync(path.join(repository, relative), destination, { recursive: true });
  }
  const bundleRoot = path.join(root, 'out/main');
  buildSync({
    entryPoints: Object.fromEntries(
      ['runMathProof', 'searchLean', 'checkLean'].map((name, index) => [
        MATH_RUNTIME_BUNDLES[index].replace(/\.js$/u, ''),
        path.join(root, 'scripts/mathematics', name + '.ts'),
      ]),
    ),
    outdir: bundleRoot,
    bundle: true,
    platform: 'node',
    format: 'cjs',
    define: tacticBatteryCacheTestDefines(path.join(root, 'tactic-battery-cache')),
    nodePaths: [path.join(repository, 'node_modules')],
    loader: { '.py': 'text', '.lean': 'text' },
    logLevel: 'silent',
  });
  const manifest = path.join(root, 'build-manifest.json'),
    now = new Date().toISOString();
  writeMathJsonDurable(manifest, {
    schema: 'deepscientist.math.build-manifest.v1',
    buildId: crypto.randomUUID(),
    startedAt: now,
    finishedAt: now,
    source: mathBuildSource(root),
    bundleRoot,
    bundles: MATH_RUNTIME_BUNDLES.map(name => mathBuildFile(path.join(bundleRoot, name))),
  });
  fs.chmodSync(manifest, 0o400);
  return manifest;
}

describe.skipIf(process.platform !== 'linux')('CLI native team startup and historical resume', () => {
  it('freezes native transport at startup and directs a historical host-tool resume to its original revision', async () => {
    const temporaryRoot = process.env.TMPDIR ?? '/data/lzh/default-storage/tmp';
    fs.mkdirSync(temporaryRoot, { recursive: true });
    directory = fs.realpathSync(fs.mkdtempSync(path.join(temporaryRoot, 'agent-team-cli-')));
    const root = path.join(directory, 'runtime'),
      buildFile = freezeRuntime(root);
    const receipt = bootstrapLeanTask(path.join(directory, 'primary'), {
      task,
      source: 'namespace Team\ntheorem original (n : Nat) : n + 0 = 0 + n := by sorry\nend Team\n',
    });
    const taskFile = path.join(directory, 'task.md'),
      output = path.join(directory, 'result.json');
    fs.writeFileSync(taskFile, task);
    const toolchain = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.33.0');
    if (!fs.existsSync(path.join(toolchain, 'bin/lean'))) throw new Error('Real Lean 4.33.0 is required.');
    const environmentFile = path.join(directory, 'math-environment.json');
    writeMathJsonDurable(
      environmentFile,
      projectMathematicsRuntimeEnvironment({
        PATH: `${toolchain}/bin:${path.dirname(process.execPath)}:/usr/bin:/bin`,
        ELAN_HOME: path.join(os.homedir(), '.elan'),
        LEAN_PATH: '',
        LEAN_SYSROOT: '',
        DEEPSCIENTIST_MATH_SANDBOX_BACKEND: 'bwrap',
        DEEPSCIENTIST_MATH_ENV_FILE: environmentFile,
        NO_PROXY: '127.0.0.1,localhost',
      }),
      0o400,
    );
    vi.stubEnv('DEEPSCIENTIST_MATH_ENV_FILE', environmentFile);

    // The actual startup connectivity probe targets only this disposable local
    // health endpoint. No provider or inference endpoint exists in this fixture.
    const httpRequests: { method: string | undefined; url: string | undefined }[] = [];
    connectivityServer = createServer((request, response) => {
      httpRequests.push({ method: request.method, url: request.url });
      response.writeHead(request.method === 'HEAD' && request.url === '/v1/models' ? 200 : 500);
      response.end();
    });
    const health = connectivityServer;
    await new Promise<void>((resolve, reject) => {
      health.once('error', reject);
      health.listen(0, '127.0.0.1', resolve);
    });
    const address = health.address();
    if (!address || typeof address === 'string') throw new Error('Fixture health endpoint unavailable.');
    const profile = path.join(directory, 'profile'),
      executable = path.join(directory, 'peer');
    fs.mkdirSync(profile);
    fs.writeFileSync(
      path.join(profile, 'config.toml'),
      'model_provider = "fixture"\n' +
        '[model_providers.fixture]\nname = "Local protocol fixture"\nwire_api = "responses"\n' +
        `base_url = "http://127.0.0.1:${address.port}/v1"\n`,
    );
    fs.writeFileSync(executable, '#!' + process.execPath + '\nprocess.exitCode = 1;\n', { mode: 0o700 });
    const events: Record<string, unknown>[] = [];
    vi.spyOn(console, 'log').mockImplementation(line => {
      events.push(JSON.parse(String(line)));
    });
    const args = [
      '--workspace',
      receipt.workspaceRoot,
      '--task-file',
      taskFile,
      '--output',
      output,
      '--build-manifest',
      buildFile,
      '--harness',
      'codex',
      '--harness-profile',
      profile,
      '--harness-executable',
      executable,
      '--model',
      'fixture-model',
      '--effort',
      'high',
      '--no-explanations',
      '--prepare-timeout-seconds',
      '30',
      '--max-run-seconds',
      '60',
      '--max-turns',
      '8',
      '--max-turn-seconds',
      '30',
      '--max-total-tokens',
      '1000',
      '--proof-timeout-seconds',
      '30',
      '--evaluator-timeout-seconds',
      '30',
    ];
    expect(await runSolver([...args, '--agent-team', '3', '--startup-only'], root)).toBe(0);
    const historicalFile = path.join(output + '.runtime', 'state.json');
    const historical = readSolverRunState(historicalFile);
    expect(historical.agentTeam?.transport).toBe('codex-shared');
    delete historical.agentTeam!.transport;
    writeSolverRunState(historicalFile, historical);
    const beforeResume = fs.readFileSync(historicalFile);
    await expect(runSolver([...args, '--agent-team', '3', '--resume'], root)).rejects.toThrow(
      'math_legacy_collaboration_retired',
    );
    expect(fs.readFileSync(historicalFile)).toEqual(beforeResume);
    expect(httpRequests).toEqual([{ method: 'HEAD', url: '/v1/models' }]);
  }, 150_000);

  it.skipIf(spawnSync(stockCodex, ['--version'], { timeout: 5000, stdio: 'ignore' }).status !== 0)(
    'uses native delegation to write in one checkout and shuts the team down before Lean accepts the proof',
    async () => {
      directory = fs.realpathSync(
        fs.mkdtempSync(path.join(process.env.TMPDIR ?? '/data/lzh/default-storage/tmp', 'shared-team-cli-')),
      );
      const root = path.join(directory, 'runtime');
      const buildFile = freezeRuntime(root);
      const receipt = bootstrapLeanTask(path.join(directory, 'primary'), {
        task,
        source: 'namespace Team\ntheorem original (n : Nat) : n + 0 = 0 + n := by sorry\nend Team\n',
      });
      const output = path.join(directory, 'result.json');
      const taskFile = path.join(directory, 'task.md');
      fs.writeFileSync(taskFile, task);
      const worktree = path.join(output + '.runtime', 'worktree');
      const proofFile = path.join(
        worktree,
        path.relative(receipt.workspaceRoot, receipt.projectRoot),
        'Submission.lean',
      );
      const profile = path.join(directory, 'profile');
      const environmentFile = path.join(directory, 'math-environment.json');
      const elanHome = path.join(os.homedir(), '.elan');
      writeMathJsonDurable(
        environmentFile,
        projectMathematicsRuntimeEnvironment({
          PATH: path.join(elanHome, 'toolchains/leanprover--lean4---v4.33.0/bin') + ':' + process.env.PATH,
          ELAN_HOME: elanHome,
          LEAN_PATH: '',
          LEAN_SYSROOT: '',
          DEEPSCIENTIST_MATH_SANDBOX_BACKEND: 'bwrap',
          DEEPSCIENTIST_MATH_ENV_FILE: environmentFile,
          NO_PROXY: '127.0.0.1,localhost',
        }),
        0o400,
      );
      vi.stubEnv('DEEPSCIENTIST_MATH_ENV_FILE', environmentFile);
      vi.stubEnv('THEOREMOS_CODEX_BACKEND_EXECUTABLE', path.join(directory, 'missing-custom-codex'));
      const assignment = 'FIXTURE_SHARED_MEMBER';
      const errors: unknown[] = [];
      const events: Record<string, unknown>[] = [];
      let leadRequests = 0,
        memberRequests = 0,
        sequence = 0;
      connectivityServer = createServer(async (request, response) => {
        try {
          expect(request.url).toBe('/v1/responses');
          const chunks: Buffer[] = [];
          for await (const chunk of request) chunks.push(Buffer.from(chunk));
          const body = JSON.parse(Buffer.concat(chunks).toString());
          const member = body.input.some(
            (item: { type: string; content?: unknown }) =>
              item.type === 'agent_message' && JSON.stringify(item.content).includes(assignment),
          );
          const id = ++sequence;
          const modelMessage = (value: string) => ({
            id: 'msg_' + id,
            type: 'message',
            role: 'assistant',
            status: 'completed',
            content: [{ type: 'output_text', text: value, annotations: [] }],
          });
          const call = (name: string, args: object) => {
            const namespace = body.tools.find(
              (tool: { type: string; tools?: { name: string }[] }) =>
                tool.type === 'namespace' && tool.tools?.some(definition => definition.name === name),
            );
            expect(
              namespace || body.tools.some((definition: { name?: string }) => definition.name === name),
              name,
            ).toBeTruthy();
            return {
              type: 'function_call',
              id: 'fc_' + id,
              call_id: 'call_' + id,
              name,
              arguments: JSON.stringify(args),
              status: 'completed',
              ...(namespace && { namespace: namespace.name }),
            };
          };
          let item;
          if (member) {
            item =
              ++memberRequests === 1
                ? call('exec_command', {
                    cmd: "sed -i 's/by sorry/by simp/' " + JSON.stringify(path.relative(worktree, proofFile)),
                    login: false,
                  })
                : modelMessage('Member saved its proof.');
          } else if (++leadRequests === 1) {
            item = call('spawn_agent', { task_name: 'fixture', fork_turns: 'none', message: assignment });
          } else {
            for (let i = 0; i < 250 && memberRequests < 2; i++) await delay(20);
            expect(memberRequests).toBe(2);
            expect(fs.readFileSync(proofFile, 'utf8')).toContain('by simp');
            item = modelMessage('Team proof is ready.');
          }
          const base = { id: 'resp_' + id, object: 'response', created_at: 1, model: body.model, output: [] };
          const emit = (value: { type: string; [key: string]: unknown }) =>
            response.write('event: ' + value.type + '\ndata: ' + JSON.stringify(value) + '\n\n');
          response.writeHead(200, { 'Content-Type': 'text/event-stream' });
          emit({ type: 'response.created', response: { ...base, status: 'in_progress' } });
          emit({
            type: 'response.output_item.added',
            output_index: 0,
            item:
              item.type === 'function_call'
                ? { ...item, status: 'in_progress', arguments: '' }
                : { ...item, status: 'in_progress', content: [] },
          });
          if (item.type === 'function_call') {
            emit({
              type: 'response.function_call_arguments.delta',
              item_id: item.id,
              output_index: 0,
              delta: item.arguments,
            });
            emit({
              type: 'response.function_call_arguments.done',
              item_id: item.id,
              output_index: 0,
              arguments: item.arguments,
            });
          } else {
            emit({
              type: 'response.output_text.delta',
              item_id: item.id,
              output_index: 0,
              content_index: 0,
              delta: item.content![0].text,
            });
            emit({
              type: 'response.output_text.done',
              item_id: item.id,
              output_index: 0,
              content_index: 0,
              text: item.content![0].text,
            });
          }
          emit({ type: 'response.output_item.done', output_index: 0, item });
          emit({
            type: 'response.completed',
            response: {
              ...base,
              status: 'completed',
              output: [item],
              usage: { input_tokens: 10, output_tokens: 2, total_tokens: 12 },
            },
          });
          response.end();
        } catch (error) {
          errors.push(error);
          response.writeHead(400).end();
        }
      });
      const server = connectivityServer;
      await new Promise<void>((resolve, reject) => {
        server.once('error', reject);
        server.listen(0, '127.0.0.1', resolve);
      });
      const address = server.address();
      if (!address || typeof address === 'string') throw new Error('Missing local fixture endpoint');
      const fetchUpstream = globalThis.fetch.bind(globalThis);
      vi.spyOn(globalThis, 'fetch').mockImplementation((request, init) => {
        expect(request).toBe('https://fixture.invalid/v1/responses');
        return fetchUpstream('http://127.0.0.1:' + address.port + '/v1/responses', init);
      });
      fs.mkdirSync(profile);
      fs.writeFileSync(
        path.join(profile, 'config.toml'),
        'model = "gpt-5.4"\nmodel_provider = "web_provider"\n' +
          '[model_providers.web_provider]\nname = "Fixture"\nwire_api = "responses"\n' +
          'env_key = "THEOREMOS_PROVIDER_API_KEY"\nbase_url = "https://fixture.invalid/v1"\n' +
          'request_max_retries = 0\nstream_max_retries = 0\n',
      );
      vi.spyOn(console, 'log').mockImplementation(line => events.push(JSON.parse(String(line))));
      const code = await runSolver(
        [
          '--workspace',
          receipt.workspaceRoot,
          '--task-file',
          taskFile,
          '--output',
          output,
          '--build-manifest',
          buildFile,
          '--agent-team',
          '2',
          '--harness-profile',
          profile,
          '--codex',
          stockCodex,
          '--model',
          'gpt-5.4',
          '--no-explanations',
          '--max-run-seconds',
          '90',
          '--max-turns',
          '1',
          '--max-total-tokens',
          '5000',
        ],
        root,
        {
          ...directRuntimeModules,
          M1: {
            ...directRuntimeModules.M1,
            open: options =>
              directRuntimeModules.M1.open({
                ...options,
                environment: { ...options.environment, THEOREMOS_PROVIDER_API_KEY: 'fixture-credential' },
              }),
          },
        },
        undefined,
        'cli',
      );
      expect(errors).toEqual([]);
      expect(code, JSON.stringify(events)).toBe(0);
      expect(memberRequests).toBe(2);
      const state = readSolverRunState(path.join(output + '.runtime', 'state.json'));
      expect(state.agentTeam).toMatchObject({ transport: 'codex-shared', workers: [], deliveries: [], adoptions: [] });
      expect(state.tokenBudget).toMatchObject({ reportedTotalTokens: sequence * 12, usageComplete: true });
      expect(state.writerProcess).toBeUndefined();
      expect(JSON.parse(fs.readFileSync(output, 'utf8'))).toMatchObject({
        status: 'evaluated_passed',
        completion_signal_valid: true,
      });
    },
    120_000,
  );
});
