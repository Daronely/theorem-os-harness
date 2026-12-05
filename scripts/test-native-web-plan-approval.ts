import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import type { WebPlanApprovalInput } from '../apps/web/collaboration';
import { readWebConfig } from '../apps/web/config';
import { webAgentTeamPreset } from '../apps/web/researchMode';
import type { WebRunner } from '../apps/web/runner';
import { createWebService } from '../apps/web/server';
import { WebStorage } from '../apps/web/storage';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { readingRun } from '../tests/helpers/shareReadingFixture';

const planVersion = 'fixture-plan-v1';
const ownerId = process.env.THEOREMOS_PLAN_FIXTURE_OWNER;
const root = path.resolve(import.meta.dirname, '..');

async function serveFixture(owner: string) {
  const config = readWebConfig();
  const workspace = config.dataRoot!;
  const runner: WebRunner = {
    readiness: async () => ({ ready: true, message: 'Disposable plan fixture' }),
    async run(input, notify, signal) {
      const observation = readingRun(input.id).observation!;
      observation.sequence = 1;
      Object.assign(observation.inspection.configuration, {
        researchMode: input.input.researchMode,
        researchSkill: {
          name: 'theoremos-research',
          digest: mathDigest('plan approval fixture skill'),
          loading: input.input.skillLoading,
        },
        researchDelegation: { mode: 'team', maxAgents: input.input.nativeTeamCapacity },
      });
      observation.inspection.planApproval = {
        required: true,
        status: 'pending',
        planVersion,
        leadRevising: false,
        rejections: [],
      };
      notify({ type: 'observation', observation });

      const requested = path.join(workspace, 'fixture-approval');
      while (!signal.aborted && !fs.existsSync(requested)) await delay(20);
      if (signal.aborted) return;
      const id = fs.readFileSync(requested, 'utf8');
      observation.sequence++;
      observation.inspection.planApproval = {
        required: true,
        status: 'approved',
        planVersion,
        approvedId: id,
        approvedVersion: planVersion,
        approvedAt: Date.now(),
        leadRevising: false,
        rejections: [],
      };
      notify({ type: 'observation', observation });
      fs.writeFileSync(path.join(workspace, 'fixture-observed'), id);
      if (!signal.aborted) await once(signal, 'abort');
    },
  };
  const service = createWebService(config, runner);
  const run = service.jobs.create(
    owner,
    {
      ...webAgentTeamPreset(),
      providerId: 'openai',
      model: 'fixture',
      effort: 'high',
      task: 'Disposable plan approval fixture',
      source: 'theorem plan_fixture : True := by sorry',
      environment: 'standard',
      apiKey: 'sk-disposable-fixture',
      maxRunSeconds: 60,
      maxTurns: 2,
      planApproval: true,
    },
    { id: 'openai', name: 'Fixture', baseUrl: 'https://api.openai.com/v1' },
  );
  fs.writeFileSync(path.join(workspace, 'fixture-run'), run.id);
  await new Promise<void>(resolve => service.server.listen(process.env.THEOREMOS_WEB_BACKEND_SOCKET!, resolve));
  process.once('SIGTERM', () => void service.close().then(() => process.exit(0)));
}

async function testPlanApproval() {
  const tmp = process.env.TMPDIR ?? '/data/lzh/default-storage/tmp';
  const directory = fs.mkdtempSync(path.join(fs.existsSync(tmp) ? tmp : os.tmpdir(), 'web-plan-approval-'));
  const data = path.join(directory, 'data');
  const bin = path.join(directory, 'bin');
  const storage = new WebStorage(data);
  const session = () => {
    const id = randomBytes(32).toString('hex');
    const csrf = randomBytes(32).toString('hex');
    storage.saveSession({ id, csrf, touchedAt: Date.now() });
    return { id, headers: { Cookie: 'theoremos_session=' + id, 'X-CSRF-Token': csrf } };
  };
  const owner = session();
  const other = session();
  const unsupported = readingRun(randomUUID());
  delete unsupported.planApproval;
  delete unsupported.nativeTeamCapacity;
  storage.saveRun(owner.id, unsupported);
  const retired = {
    ...unsupported,
    id: randomUUID(),
    observation: undefined,
    planApproval: true,
  };
  storage.saveRun(owner.id, retired);

  const reservation = net.createServer();
  reservation.listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = (reservation.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = 'http://127.0.0.1:' + port;
  fs.mkdirSync(bin);
  fs.writeFileSync(
    path.join(bin, 'bun'),
    '#!' + process.execPath + '\nimport ' + JSON.stringify(fileURLToPath(import.meta.url)) + ';\n',
    {
      mode: 0o700,
    },
  );
  fs.writeFileSync(
    path.join(bin, 'docker'),
    '#!' +
      process.execPath +
      '\n' +
      'const planVersion = ' +
      JSON.stringify(planVersion) +
      ';\n' +
      String.raw`
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

const workspace = process.env.THEOREMOS_WEB_DATA_ROOT;
const runId = fs.readFileSync(path.join(workspace, "fixture-run"), "utf8");
const [action, ...args] = process.argv.slice(2);
const name = "theoremos-web-" + runId;
if (action === "inspect") {
  assert.deepEqual(args.slice(0, 3), ["--type", "container", "--format"]);
  assert.match(args[3], /org\.theoremos\.proof-runtime/);
  assert.equal(args[4], name);
  console.log("rust");
} else if (action === "exec") {
  assert.deepEqual(args, ["--interactive", name, "/usr/local/bin/theorem-os", "__web-proof-command"]);
  const command = JSON.parse(await Bun.stdin.text());
  assert.equal(command.type, "plan-approval");
  const { id, planVersion: submitted } = command.approval;
  fs.appendFileSync(path.join(workspace, "fixture-dispatched"), JSON.stringify(command.approval) + "\n");
  if (id === "lost-receipt") process.exit(1);
  if (submitted !== planVersion) {
    console.log(JSON.stringify({ id, status: "rejected", reason: "math_plan_approval_version_conflict", planVersion: submitted }));
  } else {
    fs.writeFileSync(path.join(workspace, "fixture-approval"), id);
    const observed = path.join(workspace, "fixture-observed");
    const deadline = Date.now() + 3_000;
    while (!fs.existsSync(observed) && Date.now() < deadline) await Bun.sleep(20);
    assert.equal(fs.readFileSync(observed, "utf8"), id);
    console.log(JSON.stringify({ id, status: "queued", planVersion }));
  }
} else {
  process.exit(1);
}
`,
    { mode: 0o700 },
  );
  const child = spawn(path.join(root, 'target/release/theoremos-web'), ['--compatibility'], {
    cwd: root,
    env: {
      PATH: bin,
      TMPDIR: directory,
      THEOREMOS_PLAN_FIXTURE_OWNER: owner.id,
      THEOREMOS_WEB_DATA_ROOT: data,
      THEOREMOS_WEB_STATIC_ROOT: directory,
      THEOREMOS_WEB_PUBLIC_URL: base,
      THEOREMOS_WEB_PORT: String(port),
      THEOREMOS_WEB_AUTH: 'none',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const closed = once(child, 'close');
  let output = '';
  child.stderr.on('data', chunk => (output += chunk));
  child.stdout.on('data', chunk => (output += chunk));
  const send = (route: string, opts?: RequestInit) =>
    fetch(base + route, { ...opts, signal: AbortSignal.timeout(5000) });

  try {
    const deadline = Date.now() + 10000;
    while (Date.now() < deadline && child.exitCode === null) {
      if ((await send('/healthz').catch(() => undefined))?.ok) break;
      await delay(20);
    }
    assert.equal(child.exitCode, null, output);
    const socketDir = fs.readdirSync(directory).find(name => name.startsWith('theoremos-web-'));
    assert.ok(socketDir, output);
    const backend = path.join(directory, socketDir, 'backend.sock');
    const jobs = path.join(directory, socketDir, 'jobs.sock');
    const runId = fs.readFileSync(path.join(data, 'fixture-run'), 'utf8');
    const approve = (approval: unknown, headers = owner.headers, id = runId) =>
      send('/api/runs/' + id + '/plan-approval', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', ...headers },
        body: JSON.stringify(approval),
      });
    const input = { id: 'exact-plan', planVersion };
    const digest = (approval: WebPlanApprovalInput) =>
      mathDigest(canonicalMathJson({ type: 'plan-approval', approval }));
    const readReceipt = (id: string) => send('/api/runs/' + runId + '/commands/' + id, { headers: owner.headers });
    fs.renameSync(backend, backend + '.paused');
    fs.renameSync(jobs, jobs + '.paused');
    assert.equal((await approve(input, other.headers)).status, 404);
    assert.equal((await approve(input, { ...owner.headers, 'X-CSRF-Token': 'wrong' })).status, 403);
    assert.equal((await approve(input, owner.headers, unsupported.id)).status, 409);
    const old = await approve(input, owner.headers, retired.id);
    assert.equal(old.status, 409);
    assert.equal((await old.json()).code, 'math_legacy_collaboration_retired');
    assert.equal((await approve({ ...input, extra: 'field' })).status, 400);
    assert.equal((await approve({ ...input, planVersion: '𐐀'.repeat(65) })).status, 400);
    const stale = await approve({ id: 'stale-plan', planVersion: 'old-version' });
    assert.equal(stale.status, 200, await stale.clone().text());
    const staleReceipt = (await stale.json()).receipt;
    assert.equal(staleReceipt.status, 'rejected');
    assert.equal(staleReceipt.reason, 'math_plan_approval_version_conflict');

    const uncertain = { ...input, id: 'lost-receipt' };
    const lost = await approve(uncertain);
    assert.equal(lost.status, 200, await lost.clone().text());
    const saved = await lost.json();
    assert.equal(saved.receipt.status, 'unknown');
    assert.equal(saved.receipt.commandDigest, digest(uncertain));
    assert.equal(storage.getCommand(owner.id, runId, uncertain.id)?.status, 'unknown');
    const readLost = await readReceipt(uncertain.id);
    assert.equal(readLost.status, 200, await readLost.clone().text());
    assert.deepEqual(await readLost.json(), saved);
    const replayLost = await approve(uncertain);
    assert.equal(replayLost.status, 200, await replayLost.clone().text());
    assert.deepEqual(await replayLost.json(), saved);

    const concurrent = await Promise.all([approve(input), approve(input)]);
    for (const reply of concurrent) assert.equal(reply.status, 200, await reply.clone().text());
    const [first, next] = await Promise.all(concurrent.map(reply => reply.json()));
    assert.deepEqual(first, next);
    assert.equal(first.receipt.commandDigest, digest(input));
    assert.equal(first.receipt.status, 'approved');
    assert.equal(first.receipt.planVersion, planVersion);
    assert.equal(first.receipt.observation.inspection.planApproval.approvedId, input.id);
    const replay = await approve(input);
    assert.equal(replay.status, 200, await replay.clone().text());
    assert.deepEqual(await replay.json(), first);
    assert.equal((await approve({ ...input, planVersion: 'different-plan' })).status, 409);
    const dispatched = fs
      .readFileSync(path.join(data, 'fixture-dispatched'), 'utf8')
      .trim()
      .split('\n')
      .map(line => JSON.parse(line));
    assert.deepEqual(
      dispatched.filter(approval => approval.id !== 'stale-plan'),
      [uncertain, input],
    );
    console.log(
      'Rust plan approval preserves owner checks, exact versions, and durable receipts when dispatch is offline.',
    );
  } finally {
    child.kill('SIGTERM');
    await closed;
    fs.rmSync(directory, { recursive: true, force: true });
  }
}

if (ownerId) await serveFixture(ownerId);
else await testPlanApproval();
