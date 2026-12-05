import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createHash, randomBytes, scryptSync } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import { createServer } from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import type { WebCommandResult, WebTaskSource } from '../apps/web/collaboration';
import { freezeModuleConfiguration } from '../apps/web/moduleRegistry';
import type { ResearchLibraryUse } from '../apps/web/researchAssetTypes';
import { WebResearchAssets } from '../apps/web/researchAssets';
import type { WebRun, WebRunRequest } from '../apps/web/shared';
import { WebStorage } from '../apps/web/storage';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { LIBRARY_PACK_SCHEMA } from '../src/math/libraryPacks';

const args = process.argv.slice(2);
assert(
  args.length === 0 || (args.length === 3 && args[0] === '--docker'),
  'Usage: bun scripts/test-native-web-acceptance.ts [--docker WEB_IMAGE WORKER_IMAGE]',
);
const containerMode = args.length > 0;
const fixtureName = 'theoremos-native-acceptance-' + randomBytes(8).toString('hex');
const fixtureImage = fixtureName + ':worker';
const dockerCli = process.env.THEOREMOS_TEST_DOCKER || 'docker';
const docker = (args: string[]) => execFileSync(dockerCli, args, { encoding: 'utf8', timeout: 120_000 }).trim();
const gatewayHost = containerMode
  ? docker(['network', 'inspect', 'bridge', '--format', '{{(index .IPAM.Config 0).Gateway}}'])
  : '127.0.0.1';
assert(gatewayHost);
const temp = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const root = fs.realpathSync(fs.mkdtempSync(path.join(fs.existsSync(temp) ? temp : os.tmpdir(), 'tmos-accept-')));
const data = path.join(root, 'data');
const tools = path.join(root, 'tools');
const binaries = path.resolve('target/release');
const cli = path.join(root, 'bin', 'theorem-os');
const fakeCodex = path.join(tools, 'fixture-codex');
const key = randomBytes(24).toString('hex');
const digest = (value: string) => createHash('sha256').update(value).digest('hex');
const email = 'workbench-acceptance@example.org';
const password = 'disposable-workbench-password';
const account = { id: 'workbench-acceptance-fixture', email, createdAt: new Date().toISOString() };
const moduleFile = 'Submission/Library/WebAcceptance.lean';
const moduleSource = 'theorem webAcceptanceLibrary (n : Nat) : 0 + n = n := Nat.zero_add n\n';
const libraryModule = {
  file: moduleFile,
  source: moduleSource,
  origin: {
    kind: 'run' as const,
    runId: 'published-fixture',
    commit: 'a'.repeat(40),
    file: 'Submission.lean',
    receiptDigest: 'b'.repeat(64),
  },
};
const statement = 'import Submission.Library.WebAcceptance\n\ntheorem webAcceptance (n : Nat) : 0 + n = n := by sorry';
const proof =
  '-- Fixture carryover research note\n' + statement.replace('sorry', 'exact webAcceptanceLibrary n') + '\n';
const classicRule = 'Fixture classic rule: record the exact hypothesis before attempting a proof.';
const modulePlan = {
  scheduler: 'critical-path',
  context: 'essential',
  custom: [
    {
      id: 'web-acceptance-rule',
      name: 'Fixture research rule',
      slot: 'M4',
      mode: 'append',
      enabled: true,
      instructions: classicRule,
    },
  ],
} satisfies NonNullable<WebRunRequest['modulePlan']>;
let modelCalls = 0;
let gatewayError: unknown;
let phase: 'team' | 'continuation' | 'classic' = 'team';
const phaseRoute = '/fixture/' + fixtureName;
const gateway = createServer(async (request, response) => {
  try {
    if (containerMode && request.method === 'GET' && request.url === phaseRoute) {
      response.writeHead(200).end(phase);
      return;
    }
    if (request.method === 'HEAD' && request.url === '/v1/models') {
      response.writeHead(200).end();
      return;
    }
    assert.equal(request.method, 'POST');
    assert.equal(request.url, '/v1/responses');
    assert.equal(request.headers.authorization === 'Bearer ' + key, true, 'Unexpected fixture gateway credentials');
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk);
    const input = JSON.parse(Buffer.concat(chunks).toString());
    assert.equal(input.model, 'deepseek-flash');
    modelCalls++;
    response.writeHead(200, { 'content-type': 'text/event-stream' }).end(
      'event: response.completed\ndata: ' +
        JSON.stringify({
          type: 'response.completed',
          response: { status: 'completed', usage: { input_tokens: 3, output_tokens: 1, total_tokens: 4 } },
        }) +
        '\n\n',
    );
  } catch (error) {
    gatewayError = error;
    response.writeHead(500).end();
  }
});

try {
  gateway.listen(0, gatewayHost);
  await once(gateway, 'listening');
  const address = gateway.address();
  assert(address && typeof address === 'object');
  const advertisedGateway = 'http://host.docker.internal:' + address.port + '/v1';
  const localGateway = 'http://127.0.0.1:' + address.port + '/v1';
  const containerFixture = '/opt/theoremos-acceptance';
  const hostCandidate = path.join(root, 'candidate.lean');
  const carryover = path.join(root, 'require-carryover');
  const classic = path.join(root, 'use-classic-peer');
  const classicLog = path.join(root, 'classic-peer.log');
  const peer = path.resolve('tests/fixtures/native-team-peer.py');
  const soloPeer = path.resolve('tests/fixtures/native-independent-peer.py');
  let env: NodeJS.ProcessEnv = process.env;
  let executable = fakeCodex;
  if (containerMode) {
    const imageId = docker(['image', 'inspect', args[2]!, '--format', '{{.Id}}']);
    assert.match(imageId, /^sha256:[0-9a-f]{64}$/u);
    const buildContext = path.join(root, 'worker-fixture');
    fs.mkdirSync(buildContext);
    fs.copyFileSync(peer, path.join(buildContext, 'team.py'));
    fs.copyFileSync(soloPeer, path.join(buildContext, 'solo.py'));
    fs.writeFileSync(path.join(buildContext, 'candidate.lean'), proof);
    executable = containerFixture + '/codex';
    fs.writeFileSync(
      path.join(buildContext, 'codex'),
      '#!/usr/bin/python3\nimport os, sys, urllib.request\n' +
        'endpoint = ' +
        JSON.stringify('http://host.docker.internal:' + address.port + phaseRoute) +
        '\n' +
        'with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(endpoint, timeout=5) as response:\n' +
        '    phase = response.read().decode()\n' +
        'if phase == "classic":\n' +
        '    os.environ.update(FIXTURE_HTTPS_MODEL="1", FIXTURE_MODULE_RULE=' +
        JSON.stringify(classicRule) +
        ', FIXTURE_REPLAY_PROOF=' +
        JSON.stringify(containerFixture + '/candidate.lean') +
        ')\n' +
        '    peer = ' +
        JSON.stringify(containerFixture + '/solo.py') +
        '\n' +
        'else:\n' +
        '    assert phase in ("team", "continuation"), phase\n' +
        '    if phase == "continuation": os.environ["FIXTURE_TEAM_CONTINUATION"] = "1"\n' +
        '    os.environ.update(FIXTURE_TEAM_SUB2API="1", FIXTURE_TEAM_APPROVAL="1", FIXTURE_TEAM_LEAN_CHECK="1",\n' +
        '        FIXTURE_TEAM_PLAN_TARGETS="webAcceptance", FIXTURE_TEAM_PROOF=' +
        JSON.stringify(containerFixture + '/candidate.lean') +
        ')\n' +
        '    peer = ' +
        JSON.stringify(containerFixture + '/team.py') +
        '\n' +
        'os.execv("/usr/bin/python3", ["/usr/bin/python3", peer, *sys.argv[1:]])\n',
      { mode: 0o755 },
    );
    // Refer to the inspected image through a local tag so Docker never resolves it from a registry.
    const workerBase = fixtureName + ':base';
    docker(['tag', imageId, workerBase]);
    try {
      fs.writeFileSync(
        path.join(buildContext, 'Dockerfile'),
        'FROM ' + workerBase + '\nCOPY . ' + containerFixture + '/\n',
      );
      docker(['build', '--pull=false', '--tag', fixtureImage, buildContext]);
    } finally {
      docker(['image', 'rm', workerBase]);
    }
  } else {
    for (const name of ['bin', 'data', 'home', 'scratch', 'tools', 'containers']) fs.mkdirSync(path.join(root, name));
    fs.copyFileSync(path.join(binaries, 'theorem-os'), cli);
    const installedTeamPeer = path.join(tools, 'team.py');
    const installedSoloPeer = path.join(tools, 'solo.py');
    fs.copyFileSync(peer, installedTeamPeer);
    fs.copyFileSync(soloPeer, installedSoloPeer);
    for (const name of ['bwrap', 'env', 'git', 'mkdir', 'sh']) {
      fs.symlinkSync('/usr/bin/' + name, path.join(tools, name));
    }
    const elan = process.env.ELAN_HOME ?? path.join(os.homedir(), '.elan');
    const lean = path.join(elan, 'toolchains/leanprover--lean4---v4.36.0');
    env = {
      PATH: path.join(lean, 'bin') + ':' + tools,
      ELAN_HOME: elan,
      HOME: path.join(root, 'home'),
      TMPDIR: path.join(root, 'scratch'),
      DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS: lean,
      THEOREMOS_WORKER_BUILD_NATIVE: path.join(root, 'build.json'),
    };
    execFileSync('/bin/sh', ['-c', '! command -v bun && ! command -v node'], { env });
    fs.writeFileSync(
      env.THEOREMOS_WORKER_BUILD_NATIVE,
      execFileSync(cli, ['build', '--native-only', '--state-root', path.join(root, 'build')], { cwd: root, env }),
    );
    fs.writeFileSync(hostCandidate, proof);
    fs.writeFileSync(
      fakeCodex,
      '#!/usr/bin/python3\n' +
        'import os, sys\n' +
        'if os.path.isfile(' +
        JSON.stringify(classic) +
        '):\n' +
        '    os.environ.update(FIXTURE_HTTPS_MODEL="1", FIXTURE_MODULE_RULE=' +
        JSON.stringify(classicRule) +
        ', FIXTURE_REPLAY_PROOF=' +
        JSON.stringify(hostCandidate) +
        ', FIXTURE_LOG=' +
        JSON.stringify(classicLog) +
        ')\n' +
        '    os.execv("/usr/bin/python3", ["/usr/bin/python3", ' +
        JSON.stringify(installedSoloPeer) +
        ', *sys.argv[1:]])\n' +
        'if os.path.isfile(' +
        JSON.stringify(carryover) +
        '):\n' +
        '    os.environ["FIXTURE_TEAM_CONTINUATION"] = "1"\n' +
        'os.environ.update(FIXTURE_TEAM_SUB2API="1", FIXTURE_TEAM_LEAN_CHECK="1", FIXTURE_TEAM_APPROVAL="1", ' +
        'FIXTURE_TEAM_PLAN_TARGETS="webAcceptance", FIXTURE_TEAM_PROOF=' +
        JSON.stringify(hostCandidate) +
        ')\n' +
        'os.execv("/usr/bin/python3", ["/usr/bin/python3", ' +
        JSON.stringify(installedTeamPeer) +
        ', *sys.argv[1:]])\n',
      { mode: 0o700 },
    );

    // Keep the real supervisor and worker protocol. Emulate Docker's per-container directories
    // and host-gateway address with a local process and a loopback connection.
    fs.writeFileSync(
      path.join(tools, 'docker'),
      '#!/usr/bin/python3\n' +
        'root = ' +
        JSON.stringify(root) +
        '\n' +
        'cli = ' +
        JSON.stringify(cli) +
        '\n' +
        'advertised_gateway = ' +
        JSON.stringify(advertisedGateway) +
        '\n' +
        'local_gateway = ' +
        JSON.stringify(localGateway) +
        '\n' +
        String.raw`
import json, os, re, subprocess, sys, threading
from pathlib import Path

action, *args = sys.argv[1:]
if action == "image":
    assert args[:2] == ["inspect", "--format"], args
    print("v1|v1|v1|v1|v1|sha256:" + "a" * 64 + "|v5")
    sys.exit(0)

name = args[args.index("--name") + 1] if action == "create" else args[2 if action == "start" else 1 if action == "exec" else -1]
assert re.fullmatch(r"theoremos-web-[a-f0-9-]{36}", name), args
work = Path(root) / "containers" / name.removeprefix("theoremos-web-")[:16]
if action == "create":
    assert args[-2:] == ["standard", "run-native"], args
    assert "org.theoremos.proof-runtime=rust" in args, args
    work.mkdir()
    (work / "journal").mkdir()
    sys.exit(0)
if action == "rm":
    assert work.is_dir(), args
    sys.exit(0)
assert work.is_dir(), args
if action == "inspect":
    assert args[:3] == ["--type", "container", "--format"], args
    print("rust")
    sys.exit(0)
env = {
    **os.environ,
    "THEOREMOS_WORKER_ROOT": str(work),
    "THEOREMOS_WORKER_JOURNAL": str(work / "journal"),
    "THEOREMOS_WORKER_CONTROL": "1",
}
if action == "exec":
    assert args == ["--interactive", name, "/usr/local/bin/theorem-os", "__web-proof-command"], args
    os.execve(cli, [cli, "__web-proof-command"], env)
assert action == "start", args
assert args == ["--attach", "--interactive", name], args
request = json.loads(sys.stdin.buffer.readline())
assert request["provider"]["baseUrl"] == advertised_gateway
request["provider"]["baseUrl"] = local_gateway
if request.get("continuation"):
    assert request["continuation"]["source"].startswith("-- Fixture carryover research note\n")
    assert request.get("continuationSourceSha256")
with (work / "worker.log").open("wb") as log, subprocess.Popen(
    [cli, "__web-proof-worker"], cwd=root, env=env, stdin=subprocess.PIPE, stderr=log
) as worker:
    worker.stdin.write(json.dumps(request).encode() + b"\n")
    worker.stdin.flush()

    def relay():
        try:
            while control := sys.stdin.buffer.read1(4096):
                worker.stdin.write(control)
                worker.stdin.flush()
        except (BrokenPipeError, ValueError):
            pass
        finally:
            worker.stdin.close()

    threading.Thread(target=relay, daemon=True).start()
    status = worker.wait()
    # The stdin relay may be blocked on the still-open supervisor pipe.
    os._exit(status)
`,
      { mode: 0o700 },
    );
  }
  fs.mkdirSync(data, { recursive: true });
  const storage = new WebStorage(data);
  storage.saveRecord(['accounts', digest(email) + '.json'], account);
  const salt = randomBytes(16);
  storage.saveRecord(['passwords', digest(email) + '.json'], {
    algorithm: 'scrypt',
    salt: salt.toString('hex'),
    digest: scryptSync(password, salt, 64, { N: 32_768, maxmem: 64 * 1024 * 1024 }).toString('hex'),
  });
  // Seed a published record through the old storage API. The Rust service must mount it for real Lean checks.
  const owner = 'account:' + account.id;
  const assets = new WebResearchAssets(storage, {
    resolveMathematics: async () => ({
      environment: 'standard',
      environmentDigest: getLeanTaskEnvironment('standard').dependencyDigest,
      pack: {
        schema: LIBRARY_PACK_SCHEMA,
        modules: [libraryModule],
      },
      declarations: [{ name: 'webAcceptanceLibrary', file: moduleFile, type: '(n : Nat) → 0 + n = n' }],
    }),
    validateMathematics: async () => ({ passed: true, receiptRefs: ['isolated-fixture-check'] }),
  });
  const asset = assets.create(owner, {
    requestId: 'acceptance-library',
    type: 'mathematics',
    name: 'Web acceptance lemma',
    content: { source: { kind: 'run', runId: 'published-fixture' } },
  });
  const publication = await assets.publish(owner, asset.id, {
    requestId: 'acceptance-publication',
    expectedRevision: asset.revision,
    version: 'v1',
    license: 'MIT',
    visibility: 'private',
  });
  const published = await assets.waitForPublication(owner, publication.id);
  assert.equal(published.status, 'completed', published.reason);
  assert(published.release);
  const researchSelection = { libraries: [published.release] };
  await assets.close();

  const reservation = createServer();
  reservation.listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const local = reservation.address();
  assert(local && typeof local === 'object');
  await new Promise<void>((resolve, reject) => reservation.close(error => (error ? reject(error) : resolve())));
  const base = 'http://127.0.0.1:' + local.port;

  const settings: Record<string, string> = {
    THEOREMOS_WEB_DATA_ROOT: containerMode ? '/fixture-data' : data,
    THEOREMOS_WEB_PORT: containerMode ? '8787' : String(local.port),
    THEOREMOS_WEB_PUBLIC_URL: base,
    THEOREMOS_WEB_AUTH: 'email',
    THEOREMOS_WEB_SMTP_URL: 'log:',
    THEOREMOS_WEB_ALLOWLIST: email,
    THEOREMOS_WEB_PROVIDERS: JSON.stringify([
      { id: 'sub2api', name: 'Fixture', baseUrl: advertisedGateway, execution: { executable } },
    ]),
  };
  const containerArgs = containerMode
    ? [
        'run',
        '--rm',
        '--pull=never',
        '--name',
        fixtureName,
        '--add-host=host.docker.internal:host-gateway',
        '-p',
        '127.0.0.1:' + local.port + ':8787',
        '--user',
        `${process.getuid?.()}:${process.getgid?.()}`,
        '--group-add',
        String(fs.statSync('/var/run/docker.sock').gid),
        '--volume',
        data + ':/fixture-data',
        '--volume',
        '/var/run/docker.sock:/var/run/docker.sock',
        ...Object.entries({ ...settings, THEOREMOS_WEB_WORKER_IMAGE: fixtureImage }).flatMap(([key, value]) => [
          '-e',
          key + '=' + value,
        ]),
        args[1]!,
      ]
    : [];
  const child = spawn(containerMode ? dockerCli : path.join(binaries, 'theoremos-web'), containerArgs, {
    env: containerMode
      ? process.env
      : { ...env, ...settings, THEOREMOS_WEB_DOCKER_HOST: path.join(binaries, 'theoremos-web-docker') },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const closed = once(child, 'close');
  let log = '';
  child.stdout.on('data', chunk => (log += chunk));
  child.stderr.on('data', chunk => (log += chunk));
  const send = (route: string, options?: RequestInit) =>
    fetch(base + route, { ...options, signal: AbortSignal.timeout(5000) });
  try {
    const started = Date.now() + 8000;
    while (!log.includes('web listening')) {
      assert(child.exitCode === null && Date.now() < started, log);
      await delay(20);
    }
    const session = await send('/api/session');
    assert.equal(session.status, 200);
    const login = await send('/api/auth/password/login', {
      method: 'POST',
      headers: {
        cookie: session.headers.getSetCookie()[0]!.split(';')[0]!,
        'x-csrf-token': (await session.json()).csrfToken,
        'content-type': 'application/json',
      },
      body: JSON.stringify({ email, password }),
    });
    assert.equal(login.status, 200, await login.clone().text());
    const cookie = login.headers
      .getSetCookie()
      .find(value => value.startsWith('theoremos_session='))!
      .split(';')[0]!;
    const signed = await (await send('/api/session', { headers: { cookie } })).json();
    assert.equal(signed.account.email, email);
    assert.equal(signed.runtime.nativeTeam, true);
    const headers = { cookie, 'x-csrf-token': signed.csrfToken, 'content-type': 'application/json' };
    const post = (route: string, body: object) => send(route, { method: 'POST', headers, body: JSON.stringify(body) });
    const state = async (id: string): Promise<WebRun> => {
      const response = await send('/api/runs/' + id, { headers });
      assert.equal(response.status, 200, await response.clone().text());
      return (await response.json()).run;
    };
    async function untilRun(id: string, note: string, accept: (run: WebRun) => boolean): Promise<WebRun> {
      const deadline = Date.now() + 90_000;
      for (;;) {
        if (gatewayError) throw gatewayError;
        const run = await state(id);
        if (accept(run)) return run;
        if (Date.now() >= deadline || ['completed', 'error', 'cancelled'].includes(run.status)) {
          const work = path.join(root, 'containers', id.slice(0, 16));
          const workerLog = path.join(work, 'worker.log');
          const activeRun = path.join(work, 'active-run.json');
          const runtimeState = fs.existsSync(activeRun)
            ? path.join(JSON.parse(fs.readFileSync(activeRun, 'utf8')).output + '.runtime', 'state.json')
            : undefined;
          const verificationErrors =
            runtimeState && fs.existsSync(runtimeState)
              ? JSON.parse(fs.readFileSync(runtimeState, 'utf8')).check?.verification?.results?.map(
                  (row: { error?: string }) => row.error?.replaceAll(key, '[REDACTED]'),
                )
              : undefined;
          assert.fail(
            JSON.stringify({
              note,
              status: run.status,
              phase: run.phase,
              error: run.error,
              failure: run.failure,
              report: run.result?.report,
              verificationErrors,
              workerLog: fs.existsSync(workerLog)
                ? fs.readFileSync(workerLog, 'utf8').replaceAll(key, '[REDACTED]')
                : '',
              classicLog: fs.existsSync(classicLog)
                ? fs.readFileSync(classicLog, 'utf8').replaceAll(key, '[REDACTED]')
                : undefined,
              work: fs.existsSync(work) ? fs.readdirSync(work) : [],
              log,
            }),
          );
        }
        await delay(100);
      }
    }

    async function prove(requestId: string, continuation?: WebRunRequest['continueFrom']) {
      const response = await post('/api/runs', {
        requestId,
        task: 'Prove the frozen equality.',
        source: statement,
        environment: 'standard',
        providerId: 'sub2api',
        apiKey: key,
        model: 'deepseek-flash',
        effort: 'high',
        workers: 1,
        coordination: 'independent',
        researchMode: 'skill',
        researchSelection,
        nativeTeamCapacity: 2,
        planApproval: true,
        maxRunSeconds: 45,
        maxTurns: 4,
        ...(continuation ? { continueFrom: continuation } : {}),
      } satisfies WebRunRequest);
      assert.equal(response.status, 201, await response.clone().text());
      const { id } = (await response.json()).run;
      const waiting = await untilRun(
        id,
        'wait for the published plan',
        run => run.observation?.inspection.planApproval?.status === 'pending',
      );
      assert.equal(waiting.observation?.inspection.nativeTeam?.memberCount, 0);
      const planVersion = waiting.observation?.inspection.planApproval?.planVersion;
      assert(planVersion);
      const approvalId = 'approve-' + requestId;
      const approval = await post('/api/runs/' + id + '/plan-approval', { id: approvalId, planVersion });
      assert.equal(approval.status, 200, await approval.clone().text());
      const { receipt } = (await approval.json()) as { receipt: WebCommandResult };
      assert.equal(receipt.id, approvalId);
      assert.equal(receipt.planVersion, planVersion);
      assert(['queued', 'approved'].includes(receipt.status), JSON.stringify(receipt));
      const complete = await untilRun(id, 'wait for independent Lean acceptance', run => run.status === 'completed');
      assert.deepEqual(complete.researchConfiguration?.libraryPack?.modules, [libraryModule]);
      assert.equal(complete.observation?.inspection.planApproval?.approvedId, approvalId);
      assert.equal(complete.result?.status, 'evaluated_passed', JSON.stringify(complete.result?.report));
      assert.equal(complete.result.proof, proof);
      assert.equal(complete.result.report.completion_signal_valid, true);
      const evaluation = complete.result.report.evaluator as {
        status: string;
        verification: { verification: { results: { theoremName: string; proofHash: string; receiptId: string }[] } };
      };
      assert.equal(evaluation.status, 'passed');
      const check = evaluation.verification.verification.results.find(row => row.theoremName === 'webAcceptance');
      assert(check);
      assert.equal(check.proofHash, digest(proof));
      assert(check.receiptId);
      return complete;
    }

    const first = await prove('web-native-initial');
    const saved = first.observation?.sources.find(source => source.source === proof);
    assert(saved, 'Accepted run is missing its saved proof version');
    const query = new URLSearchParams({ version: saved.taskVersion, commit: saved.commit });
    const exact = await send(
      '/api/runs/' + first.id + '/tasks/' + encodeURIComponent(saved.taskId) + '/source?' + query,
      {
        headers,
      },
    );
    assert.equal(exact.status, 200, await exact.clone().text());
    const { source: version } = (await exact.json()) as { source: WebTaskSource };
    assert.deepEqual(version, saved);
    const { taskId, taskVersion, commit, sourceDigest, environmentDigest, file } = version;
    phase = 'continuation';
    if (!containerMode) fs.writeFileSync(carryover, '');
    const continued = await prove('web-native-continuation', {
      runId: first.id,
      taskId,
      taskVersion,
      commit,
      sourceDigest,
      environmentDigest,
      file,
      label: 'Continue the verified proof version',
    });
    assert.equal(continued.continueFrom?.runId, first.id);
    assert.equal(continued.continueFrom?.sourceDigest, sourceDigest);
    assert.notEqual(continued.id, first.id);
    const { assetId, version: libraryVersion } = researchSelection.libraries[0]!;
    const usesRoute = `/api/research/library/${assetId}/releases/${libraryVersion}/uses`;
    assert.equal((await send(usesRoute)).status, 404);
    const uses = await send(usesRoute, { headers });
    assert.equal(uses.status, 200, await uses.clone().text());
    const { items } = (await uses.json()) as { items: ResearchLibraryUse[] };
    for (const run of [first, continued]) {
      const use = items.find(row => row.runId === run.id && row.theorem === 'webAcceptance');
      assert(
        use,
        JSON.stringify({
          items,
          result: run.result?.report,
          taskProofs: run.observation?.inspection.tasks.map(task => task.proof),
          problem: run.observation?.inspection.problem,
        }),
      );
      assert(use.references.some(row => row.name === 'webAcceptanceLibrary' && row.file === moduleFile));
      assert(use.checkRefs.length > 0);
    }
    assert(modelCalls >= 4, 'Expected local model requests from both team runs');
    phase = 'classic';
    if (!containerMode) fs.writeFileSync(classic, '');
    const beforeClassic = modelCalls;
    const classicInput = {
      requestId: 'web-native-classic',
      task: 'Prove the frozen equality using the selected classic module plan.',
      source: statement,
      environment: 'standard',
      providerId: 'sub2api',
      apiKey: key,
      model: 'deepseek-flash',
      effort: 'high',
      workers: 1,
      coordination: 'independent',
      researchMode: 'legacy',
      researchSelection,
      modulePlan,
      autoExplain: false,
      maxRunSeconds: 45,
      maxTurns: 4,
    } satisfies WebRunRequest;
    const classicResponse = await post('/api/runs', classicInput);
    assert.equal(classicResponse.status, 201, await classicResponse.clone().text());
    const { id: classicId } = (await classicResponse.json()).run;
    const completedClassic = await untilRun(
      classicId,
      'wait for classic Rust Lean acceptance',
      run => run.status === 'completed',
    );
    assert.equal(completedClassic.nativeTeamCapacity, undefined);
    assert.deepEqual(completedClassic.modulePlan, modulePlan);
    const frozenPlan = freezeModuleConfiguration(modulePlan, 'independent', 1);
    assert.deepEqual(completedClassic.moduleConfiguration, frozenPlan);
    assert.equal(completedClassic.observation?.inspection.configuration.methodDigest, frozenPlan.methodDigest);
    assert.deepEqual(completedClassic.observation?.inspection.configuration.modules, {
      id: frozenPlan.id,
      versions: frozenPlan.versions,
    });
    assert.deepEqual(completedClassic.researchConfiguration?.libraryPack?.modules, [libraryModule]);
    assert.equal(completedClassic.result?.status, 'evaluated_passed', JSON.stringify(completedClassic.result?.report));
    assert.equal(completedClassic.result.proof, proof);
    assert(modelCalls > beforeClassic, 'Expected a local model request from the classic Rust run');
    assert(!log.includes(key), 'The Web log exposed the fixture credential');
    console.log(
      'Rust native workbench passed password login, HTTP team approval, continuation, classic module rules, and independent Lean acceptance with pinned libraries.',
    );
  } finally {
    if (containerMode) {
      if (child.exitCode === null) docker(['stop', '--time', '5', fixtureName]);
    } else child.kill('SIGTERM');
    assert.deepEqual(await closed, [0, null], log);
  }
} finally {
  gateway.close();
  if (containerMode && spawnSync(dockerCli, ['image', 'inspect', fixtureImage], { stdio: 'ignore' }).status === 0) {
    const containers = docker(['ps', '-aq', '--filter', 'ancestor=' + fixtureImage]);
    if (containers) docker(['rm', '--force', '--volumes', ...containers.split('\n')]);
    docker(['image', 'rm', fixtureImage]);
  }
  fs.rmSync(root, { recursive: true, force: true });
}
