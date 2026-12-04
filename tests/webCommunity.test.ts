import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import {
  communityLeanGuard,
  communitySubmissionReason,
  communityTaskModule,
  WebCommunity,
} from '../apps/web/community';
import { createWebService } from '../apps/web/server';
import { readWebConfig } from '../apps/web/config';
import { WebStorage } from '../apps/web/storage';
import type { WebPrecheckRunner } from '../apps/web/precheck';
import type { WebRunner } from '../apps/web/runner';
import type { WebSession, WorkerInput, WorkerMessage } from '../apps/web/shared';

const good = (id = 'T1') =>
  `import TheoremOSCommunity.${id}\n\ntheorem solution : TheoremOSCommunity.${id}.Goal := by\n  trivial\n`;
const bad = (id = 'T1') =>
  `import TheoremOSCommunity.${id}\n\ntheorem solution : TheoremOSCommunity.${id}.Goal := by\n  simp\n`;
/** Stands in for the sandbox: a proof "passes" the host query when it ends with `trivial`. */
function fakeRunner() {
  const calls: Parameters<WebPrecheckRunner>[0][] = [];
  const runner: WebPrecheckRunner = async input => {
    calls.push(input);
    if (!input.candidateTarget) return { output: '', exitCode: 0, timedOut: false };
    const passes = input.source.includes('trivial');
    return passes
      ? { output: '', exitCode: 0, timedOut: false, checkedTarget: input.candidateTarget.name }
      : {
          output: JSON.stringify({ severity: 'error', pos: { line: 4, column: 2 }, data: 'simp made no progress' }),
          exitCode: 1,
          timedOut: false,
        };
  };
  return { runner, calls };
}

describe('community Lean guard', () => {
  const task = { module: 'TheoremOSCommunity.T1', environment: 'standard' as const };
  it('accepts a top-level solution that imports the task module', () => {
    expect(communitySubmissionReason(task, good())).toBeUndefined();
    expect(
      communitySubmissionReason(task, `${good()}\n-- #eval in a comment is fine\ntheorem helper : True := trivial\n`),
    ).toBeUndefined();
    expect(
      communitySubmissionReason(task, good().replace('by\n', 'by\n  set_option maxHeartbeats 400000 in\n')),
    ).toBeUndefined();
  });
  it('rejects code execution, parser changes, kernel shortcuts and namespace hijacks', () => {
    const cases: [string, RegExp][] = [
      [`${good()}#eval IO.println "x"\n`, /#eval/u],
      [`${good()}run_cmd pure ()\n`, /run_cmd/u],
      [`${good()}macro "x" : term => \`(True)\n`, /macro/u],
      [`${good()}notation "G" => True\n`, /notation/u],
      [`${good()}axiom cheat : False\n`, /axiom/u],
      [good().replace('trivial', 'native_decide'), /native_decide/u],
      [good().replace('by\n', 'by\n  set_option debug.skipKernelTC true in\n'), /debug\.skipKernelTC/u],
      [`${good()}initialize pure ()\n`, /initialize/u],
      [`${good()}unsafe def f : Nat := 0\n`, /unsafe/u],
      [`${good()}namespace TheoremOSCommunity.T1\nend TheoremOSCommunity.T1\n`, /命名空间/u],
      [`${good()}def X.TheoremOSCommunity.T1.Goal : Prop := True\n`, /命名空间/u],
      [`import Lean\n${good()}`, /导入 Lean/u],
      [good().replace('import TheoremOSCommunity.T1\n', ''), /import TheoremOSCommunity\.T1/u],
      [good().replace('solution', 'answer'), /theorem solution/u],
      [good().replace('theorem solution', 'namespace A\ntheorem solution') + 'end A\n', /theorem solution/u],
    ];
    for (const [source, reason] of cases) expect(communitySubmissionReason(task, source), source).toMatch(reason);
    expect(
      communityLeanGuard('import Mathlib.Data.Nat.Basic\n', { allowedImports: name => name.startsWith('Mathlib') }),
    ).toBeUndefined();
  });
  it('freezes the goal as a Prop definition in its own module', () => {
    const built = communityTaskModule('T7', 'mathlib', 'def double (n : Nat) := 2 * n', '∀ n, double n = n + n');
    expect(built).toMatchObject({ module: 'TheoremOSCommunity.T7', file: 'TheoremOSCommunity/T7.lean' });
    expect(built.source).toBe(
      'import Mathlib\n\nnamespace TheoremOSCommunity.T7\n\ndef double (n : Nat) := 2 * n\n\ndef Goal : Prop :=\n  ∀ n, double n = n + n\n\nend TheoremOSCommunity.T7\n',
    );
  });
});
describe('community service', () => {
  let clock = Date.parse('2026-11-29T00:00:00Z');
  const admin = { key: 'a'.repeat(64), admin: true },
    alice = { key: 'b'.repeat(64) },
    bob = { key: 'c'.repeat(64) };
  const setup = (storage = new WebStorage(), runner = fakeRunner()) => {
    const community = new WebCommunity(storage, runner.runner, { now: () => clock });
    community.setProfile(alice, { handle: 'alice' });
    community.setProfile(bob, { handle: 'bob' });
    return { community, storage, ...runner };
  };
  const publish = (community: WebCommunity, statement = 'True') =>
    community.createTask(admin, { title: 'A warm-up', environment: 'standard', statement, basePoints: 5 });

  it.skipIf(!process.env.THEOREMOS_WEB_STATIC_ADDON)(
    'matches all persisted community views including private rejected proofs and expired claims',
    async () => {
      const root = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-community-views-'));
      const { community } = setup(new WebStorage(root));
      const guests = [undefined, alice, bob, admin];
      const current = (path: string, actor?: typeof alice) =>
        community.readPersistedRoute('/api/community/' + path, actor);
      try {
        const token = community.issueToken(alice).token;
        await publish(community);
        await publish(community);
        community.claim(bob, 'T2');
        const rejected = community.submit(bob, { taskId: 'T1', source: bad(), model: 'Équipe', harness: 'codex' })
          .submission.id;
        await community.settled();
        const accepted = community.submit(alice, { taskId: 'T1', source: good(), model: 'été', harness: 'codex' })
          .submission.id;
        await community.settled();
        for (const path of ['overview', 'tasks/T1', 'tasks/T2']) {
          const body = path === 'overview' ? community.overview() : community.task(path.slice(6));
          expect(current(path)).toEqual({ status: 200, body });
          expect(JSON.stringify(current(path))).not.toContain(token);
        }
        for (const actor of guests) {
          expect(current('submissions/' + accepted, actor)).toEqual({
            status: 200,
            body: community.submission(actor, accepted),
          });
          expect(current('submissions/' + rejected, actor)).toEqual(
            actor?.key === bob.key
              ? { status: 200, body: community.submission(bob, rejected) }
              : { status: 404, body: { error: '提交不存在。' } },
          );
          expect(current('me', actor)).toEqual(
            actor ? { status: 200, body: community.me(actor) } : { status: 401, body: { error: '请先登录。' } },
          );
        }
        clock += 8 * 86_400_000;
        expect(current('overview')).toEqual({ status: 200, body: community.overview() });
        expect(current('me', bob)).toEqual({ status: 200, body: community.me(bob) });
        community.withdrawTask(admin, 'T2');
        expect(current('tasks/T2')).toEqual({ status: 404, body: { error: '社区题目不存在。' } });
        expect(current('tasks/T0')).toEqual({ status: 400, body: { error: '题目编号无效。' } });
      } finally {
        await community.close();
        fs.rmSync(root, { recursive: true, force: true });
      }
    },
  );

  it('only lets admins publish, and compiles the module first', async () => {
    const { community, calls } = setup();
    await expect(
      community.createTask(alice, { title: 'x', environment: 'standard', statement: 'True' }),
    ).rejects.toMatchObject({ status: 403 });
    await expect(
      community.createTask(admin, { title: 'x', environment: 'standard', statement: 'True', prelude: 'import Lean' }),
    ).rejects.toMatchObject({ status: 400 });
    const { task } = await publish(community);
    expect(task).toMatchObject({ id: 'T1', status: 'open', currentPoints: 5, module: 'TheoremOSCommunity.T1' });
    expect(calls[0]).toMatchObject({ sourceFile: 'TheoremOSCommunity/T1.lean', environment: 'standard' });
    expect((await publish(community)).task.id).toBe('T2');
  });

  it.skipIf(!process.env.THEOREMOS_WEB_STATIC_ADDON)(
    'restores the winning receipt after an interrupted award without checking again',
    async () => {
      const root = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-community-receipt-'));
      try {
        const store = new WebStorage(root);
        const first = setup(store).community;
        await publish(first);
        const accepted = first.submit(alice, { taskId: 'T1', source: good() }).submission.id;
        await first.settled();
        const original = first.submission(alice, accepted).submission;
        const file = ['community', 'submissions', accepted + '.json'];
        const interrupted = store.getRecord<Record<string, unknown>>(file)!;
        delete interrupted.checkedAt;
        store.saveRecord(file, { ...interrupted, status: 'checking' });
        await first.close();
        const checker = fakeRunner();
        const restored = new WebCommunity(store, checker.runner);
        await restored.settled();
        expect(restored.submission(alice, accepted).submission).toEqual(original);
        expect(checker.calls).toHaveLength(0);
        expect(restored.overview().people[0]?.points).toEqual(original.points);
        await restored.close();
      } finally {
        fs.rmSync(root, { recursive: true, force: true });
      }
    },
  );
  it.skipIf(!process.env.THEOREMOS_WEB_STATIC_ADDON)(
    'recovers an interrupted admission before checking it and counts it once',
    async () => {
      const root = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-community-admission-'));
      try {
        const store = new WebStorage(root),
          first = setup(store).community;
        await publish(first);
        const activity = path.join(root, 'community', 'activity');
        fs.renameSync(activity, activity + '.saved');
        fs.writeFileSync(activity, 'block the activity write after both indexes and the counter');
        expect(() => first.submit(alice, { taskId: 'T1', source: good() })).toThrow();
        const journal = path.join(root, 'community', 'admission.json');
        const saved = fs.readFileSync(journal);
        const [id] = first.me(alice).submissions.map(s => s.id);
        expect(first.task('T1').task.submissions).toBe(1);
        await first.close();
        fs.unlinkSync(activity);
        fs.renameSync(activity + '.saved', activity);
        const checker = fakeRunner(),
          restored = new WebCommunity(store, checker.runner);
        await restored.settled();
        expect(restored.submission(alice, id!).submission.status).toBe('accepted');
        expect(checker.calls).toHaveLength(1);
        expect(fs.existsSync(journal)).toBe(false);
        await restored.close();
        // Losing only the journal unlink on a crash must not undo the completed check or repeat its event.
        fs.writeFileSync(journal, saved);
        const reopened = new WebCommunity(store, checker.runner);
        await reopened.settled();
        expect(checker.calls).toHaveLength(1);
        expect(reopened.task('T1').task).toMatchObject({ status: 'solved', submissions: 1 });
        expect(reopened.me(alice).submissions).toHaveLength(1);
        expect(reopened.overview().activity.filter(e => e.kind === 'submitted')).toHaveLength(1);
        await reopened.close();
      } finally {
        fs.rmSync(root, { recursive: true, force: true });
      }
    },
  );
  it.skipIf(!process.env.THEOREMOS_WEB_STATIC_ADDON)(
    'publishes one compiled module per number, recovers its event after interruption',
    async () => {
      const root = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-community-publish-'));
      try {
        const store = new WebStorage(root),
          first = setup(store).community;
        const results = await Promise.allSettled([publish(first), publish(first)]);
        expect(results.filter(r => r.status === 'fulfilled')).toHaveLength(1);
        expect(results.find(r => r.status === 'rejected')).toMatchObject({ reason: { status: 409 } });
        const activity = path.join(root, 'community', 'activity');
        fs.renameSync(activity, activity + '.saved');
        fs.writeFileSync(activity, 'interrupt publication after the frozen task is written');
        await expect(publish(first)).rejects.toThrow();
        await first.close();
        fs.unlinkSync(activity);
        fs.renameSync(activity + '.saved', activity);
        const checker = fakeRunner(),
          restored = new WebCommunity(store, checker.runner);
        expect(
          restored
            .overview()
            .activity.filter(e => e.kind === 'published')
            .map(e => e.taskId)
            .sort(),
        ).toEqual(['T1', 'T2']);
        expect(checker.calls).toHaveLength(0);
        expect((await publish(restored)).task.id).toBe('T3');
        await restored.close();
      } finally {
        fs.rmSync(root, { recursive: true, force: true });
      }
    },
  );
  it.skipIf(!process.env.THEOREMOS_WEB_STATIC_ADDON)(
    'applies pending and rolling hourly limits to recovered records before inspecting source',
    async () => {
      const root = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-community-limits-'));
      try {
        const store = new WebStorage(root),
          first = setup(store).community;
        await publish(first);
        for (let i = 0; i < 20; i++) {
          first.submit(alice, { taskId: 'T1', source: bad() });
          await first.settled();
        }
        expect(() => first.submit(alice, { taskId: 'T1', source: '' })).toThrow(/每小时/u);
        await first.close();
        let finish!: () => void;
        const gate = new Promise<void>(resolve => {
          finish = resolve;
        });
        const later = new WebCommunity(
          store,
          async () => {
            await gate;
            return { output: '', exitCode: 1, timedOut: false };
          },
          { now: () => clock + 3_600_000 },
        );
        later.submit(alice, { taskId: 'T1', source: good() });
        later.submit(alice, { taskId: 'T1', source: good() });
        expect(() => later.submit(alice, { taskId: 'T1', source: '' })).toThrow(/等待校验/u);
        expect(later.task('T1').task.submissions).toBe(22);
        finish();
        await later.settled();
        await later.close();
      } finally {
        fs.rmSync(root, { recursive: true, force: true });
      }
    },
  );
  it('awards the first accepted proof the points locked at submit time, and marks later ones late', async () => {
    const { community, calls } = setup();
    await publish(community);
    clock += 2 * 3_600_000;
    community.claim(alice, 'T1');
    expect(community.task('T1').claimants).toEqual([expect.objectContaining({ who: 'alice' })]);
    expect(() => community.submit(bob, { taskId: 'T1', source: '#eval 1' })).toThrow(/#eval/u);
    const rejected = community.submit(bob, { taskId: 'T1', source: bad(), model: 'model-b', harness: 'h' });
    await community.settled();
    expect(community.submission(bob, rejected.submission.id).submission).toMatchObject({
      status: 'rejected',
      reason: 'simp made no progress',
    });
    expect(() => community.submission(alice, rejected.submission.id)).toThrow(/不存在/u);
    const first = community.submit(alice, { taskId: 'T1', source: good(), model: 'gpt-x', harness: 'codex' });
    const second = community.submit(bob, { taskId: 'T1', source: good() });
    clock += 10 * 3_600_000;
    await community.settled();
    expect(calls.at(-2)).toMatchObject({
      sourceFile: 'Submission.lean',
      candidateTarget: { name: 'solution', expectedType: 'TheoremOSCommunity.T1.Goal' },
      dependencySources: [{ file: 'TheoremOSCommunity/T1.lean' }],
    });
    expect(community.submission(undefined, first.submission.id).submission).toMatchObject({
      status: 'accepted',
      points: 7,
      who: 'alice',
      mine: false,
    });
    expect(community.submission(bob, second.submission.id).submission.status).toBe('late');
    const detail = community.task('T1');
    expect(detail.task).toMatchObject({ status: 'solved', points: 7, solver: 'alice', model: 'gpt-x' });
    expect(detail.solution?.source).toBe(good());
    expect(detail.claimants).toEqual([]);
    expect(() => community.submit(bob, { taskId: 'T1', source: good() })).toThrow(/先解出/u);
    const overview = community.overview();
    expect(overview.people).toEqual([{ name: 'alice', points: 7, solved: 1 }]);
    expect(overview.models).toEqual([{ name: 'gpt-x', points: 7, solved: 1 }]);
    expect(overview.harnesses).toEqual([{ name: 'codex', points: 7, solved: 1 }]);
    expect(overview.activity.map(item => item.kind)).toEqual([
      'late',
      'accepted',
      'submitted',
      'submitted',
      'rejected',
      'submitted',
      'claimed',
      'published',
    ]);
    expect(JSON.stringify(overview)).not.toContain(alice.key);
    expect(overview.week).toEqual({ people: overview.people, models: overview.models, harnesses: overview.harnesses });
    expect(overview.totals.working).toBe(0);
    clock += 8 * 86_400_000;
    expect(community.overview().week).toEqual({ people: [], models: [], harnesses: [] });
    expect(community.overview().people).toEqual(overview.people);
  });

  it('counts each person holding a live claim once', async () => {
    const { community } = setup();
    for (let index = 0; index < 2; index++) await publish(community);
    community.claim(alice, 'T1');
    community.claim(alice, 'T2');
    community.claim(bob, 'T2');
    expect(community.overview().totals.working).toBe(2);
    clock += 49 * 3_600_000;
    expect(community.overview().totals.working).toBe(0);
  });

  it('keeps blank self-reports apart from a model literally named like the placeholder', async () => {
    const { community } = setup();
    for (let index = 0; index < 3; index++) await publish(community);
    community.submit(alice, { taskId: 'T1', source: good('T1') });
    community.submit(alice, { taskId: 'T2', source: good('T2') });
    community.submit(bob, { taskId: 'T3', source: good('T3'), model: '未填写' });
    await community.settled();
    expect(community.overview().models).toEqual([
      { name: '未填写', points: 10, solved: 2, unnamed: true },
      { name: '未填写', points: 5, solved: 1 },
    ]);
  });

  it('limits claims and pending work, and needs a public handle first', async () => {
    const storage = new WebStorage(),
      seeded = setup(storage).community;
    for (let index = 0; index < 5; index++)
      await seeded.createTask(admin, { title: `t${index}`, environment: 'standard', statement: 'True' });
    const community = new WebCommunity(storage, () => new Promise(() => {}), { now: () => clock });
    expect(() => community.claim({ key: 'd'.repeat(64) }, 'T1')).toThrow(/名称/u);
    for (const id of ['T1', 'T2', 'T3']) community.claim(alice, id);
    community.claim(alice, 'T1');
    expect(() => community.claim(alice, 'T4')).toThrow(/最多同时认领/u);
    community.release(alice, 'T3');
    community.claim(alice, 'T4');
    expect(community.me(alice).claims.map(item => item.taskId)).toEqual(['T1', 'T2', 'T4']);
    clock += 49 * 3_600_000;
    expect(community.me(alice).claims).toEqual([]);
    community.submit(bob, { taskId: 'T1', source: good() });
    community.submit(bob, { taskId: 'T1', source: good() });
    expect(() => community.submit(bob, { taskId: 'T1', source: good() })).toThrow(/等待校验/u);
    community.setProfile(bob, { handle: 'ＢＯＢ' });
    expect(() => community.setProfile(alice, { handle: 'BOB' })).toThrow(/已被使用/u);
    community.setProfile(bob, { handle: 'robert' });
    expect(community.setProfile({ key: 'e'.repeat(64) }, { handle: 'Bob' }).profile?.handle).toBe('Bob');
    expect(() => community.setProfile(alice, { handle: '<x>' })).toThrow(/名称/u);
  });
  it('re-checks queued submissions after a restart', async () => {
    const storage = new WebStorage(),
      first = setup(storage, {
        runner: async input =>
          input.candidateTarget ? new Promise(() => {}) : { output: '', exitCode: 0, timedOut: false },
        calls: [],
      }).community;
    await publish(first);
    const queued = first.submit(alice, { taskId: 'T1', source: good() });
    const restarted = new WebCommunity(storage, fakeRunner().runner, { now: () => clock });
    await restarted.settled();
    expect(restarted.submission(alice, queued.submission.id).submission.status).toBe('accepted');
  });

  it('issues one personal agent token at a time and stores only its digest', () => {
    const { community, storage } = setup();
    const { token } = community.issueToken(alice);
    expect(community.actorForToken(token)).toEqual({ key: alice.key });
    const next = community.issueToken(alice).token;
    expect(community.actorForToken(token)).toBeUndefined();
    expect(community.actorForToken(next)).toEqual({ key: alice.key });
    const saved = JSON.stringify(
      storage.listRecords(['community', 'tokens']).map(file => storage.getRecord(['community', 'tokens', file])),
    );
    expect(saved).not.toContain(next);
    community.revokeToken(alice);
    expect(community.actorForToken(next)).toBeUndefined();
    expect(community.actorForToken('tosc_short')).toBeUndefined();
  });
});

class CheckingRunner implements WebRunner {
  readonly fake = fakeRunner();
  async readiness() {
    return { ready: true, message: 'Test worker ready' };
  }
  async run(_value: WorkerInput, send: (message: WorkerMessage) => void) {
    send({ type: 'result', result: { status: 'evaluated_failed', report: {} } });
  }
  check: WebPrecheckRunner = (input, signal) => this.fake.runner(input, signal);
}
type Client = { cookie: string; csrf: string };

describe('community routes', () => {
  let root: string, baseUrl: string, mail: { to: string; text: string }[];
  let service: ReturnType<typeof createWebService>;
  beforeEach(async () => {
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-web-community-'));
    const reservation = net.createServer();
    await new Promise<void>(resolve => reservation.listen(0, '127.0.0.1', resolve));
    const port = (reservation.address() as net.AddressInfo).port;
    await new Promise<void>(resolve => reservation.close(() => resolve()));
    baseUrl = `http://127.0.0.1:${port}`;
    mail = [];
    const config = {
      ...readWebConfig({
        THEOREMOS_WEB_AUTH: 'email',
        THEOREMOS_WEB_SMTP_URL: 'log:',
        THEOREMOS_WEB_ADMINS: 'admin@example.org',
        THEOREMOS_WEB_ALLOWLIST: 'bob@example.org',
        THEOREMOS_WEB_DATA_ROOT: path.join(root, 'data'),
        THEOREMOS_WEB_PORT: String(port),
        THEOREMOS_WEB_PUBLIC_URL: baseUrl,
      }),
      staticRoot: root,
    };
    service = createWebService(config, new CheckingRunner(), {
      mailer: async message => {
        mail.push(message);
      },
      captchaAnswer: () => '12345',
    });
    await new Promise<void>(resolve => service.server.listen(port, '127.0.0.1', resolve));
  });
  afterEach(async () => {
    await service?.close();
    fs.rmSync(root, { recursive: true, force: true });
  });

  const request = (route: string, options: { client?: Client; body?: unknown; token?: string; csrf?: boolean } = {}) =>
    fetch(`${baseUrl}${route}`, {
      method: options.body === undefined ? 'GET' : 'POST',
      headers: {
        ...(options.client
          ? {
              Cookie: options.client.cookie,
              ...(options.csrf === false ? {} : { 'X-CSRF-Token': options.client.csrf }),
            }
          : {}),
        ...(options.token ? { Authorization: `Bearer ${options.token}` } : {}),
        ...(options.body === undefined ? {} : { 'Content-Type': 'application/json' }),
      },
      body: options.body === undefined ? undefined : JSON.stringify(options.body),
    });
  async function login(email: string): Promise<Client> {
    const first = await request('/api/session');
    const anonymous = {
      cookie: first.headers.get('set-cookie')!.split(';')[0]!,
      csrf: ((await first.json()) as WebSession).csrfToken,
    };
    const { id } = await (await request('/api/auth/captcha', { client: anonymous, body: {} })).json();
    expect(
      (await request('/api/auth/code', { client: anonymous, body: { email, captchaId: id, captcha: '12345' } })).status,
    ).toBe(200);
    const verified = await request('/api/auth/verify', {
      client: anonymous,
      body: { email, code: mail.at(-1)!.text.match(/\b\d{6}\b/u)![0] },
    });
    return { cookie: verified.headers.get('set-cookie')!.split(';')[0]!, csrf: (await verified.json()).csrfToken };
  }

  it('serves the board publicly, guards writes, and lets an agent token claim and submit', async () => {
    expect((await request('/api/community/overview')).status).toBe(200);
    expect((await request('/api/community/me')).status).toBe(401);
    const admin = await login('admin@example.org'),
      bob = await login('bob@example.org');
    expect(
      (await request('/api/community/profile', { client: bob, body: { handle: 'bob' }, csrf: false })).status,
    ).toBe(403);
    expect((await request('/api/community/profile', { client: bob, body: { handle: 'bob' } })).status).toBe(200);
    expect(
      (
        await request('/api/community/tasks', {
          client: bob,
          body: { title: 't', environment: 'standard', statement: 'True' },
        })
      ).status,
    ).toBe(403);
    expect(
      (
        await request('/api/community/tasks', {
          client: admin,
          body: { title: 'Warm-up', environment: 'standard', statement: 'True' },
        })
      ).status,
    ).toBe(201);
    const { token } = await (await request('/api/community/token', { client: bob, body: {} })).json();
    expect((await request('/api/community/token', { token, body: {} })).status).toBe(403);
    expect((await request('/api/community/tasks/T1/claim', { token: 'tosc_' + '0'.repeat(64), body: {} })).status).toBe(
      401,
    );
    expect((await request('/api/community/tasks/T1/claim', { token, body: {} })).status).toBe(200);
    const submitted = await request('/api/community/submissions', {
      token,
      body: { taskId: 'T1', source: good(), model: 'gpt-x', harness: 'codex' },
    });
    expect(submitted.status).toBe(202);
    const { submission } = await submitted.json();
    for (let attempt = 0; attempt < 50; attempt++) {
      const current = await (await request(`/api/community/submissions/${submission.id}`, { token })).json();
      if (current.submission.status === 'accepted') break;
      await new Promise(resolve => setTimeout(resolve, 10));
    }
    const overview = await (await request('/api/community/overview')).json();
    expect(overview.people).toEqual([{ name: 'bob', points: 10, solved: 1 }]);
    expect(overview.tasks[0]).toMatchObject({ id: 'T1', status: 'solved', solver: 'bob' });
    expect(JSON.stringify(overview)).not.toMatch(/example\.org/u);
    expect((await request(`/api/community/submissions/${submission.id}`)).status).toBe(200);
  });
});
