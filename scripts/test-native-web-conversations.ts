import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, randomBytes, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import { createServer } from 'node:https';
import net from 'node:net';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import type { WebConversation, WebConversationSummary } from '../apps/web/conversationTypes';
import type { WebRun } from '../apps/web/shared';
import { WebStorage } from '../apps/web/storage';
import { nativeTlsFixture } from '../tests/helpers/nativeTlsFixture';

const root = path.resolve(import.meta.dirname, '..');
const temp = process.env.TMPDIR ?? '/data/lzh/default-storage/tmp';
const directory = fs.mkdtempSync(path.join(fs.existsSync(temp) ? temp : '/var/tmp', 'web-conversations-'));
const data = path.join(directory, 'data');
const bin = path.join(directory, 'bin');
const sha = (value: string) => createHash('sha256').update(value).digest('hex');
const apiKey = 'disposable-conversation-key';
const model = 'fixture-conversation/model';
const task = 'Explain the reflexivity proof in the fixture.';
const firstQuestion = 'Why does reflexivity work?';
const secondQuestion = 'What does rfl check?';
const partialChunks = ['Equality is', ' reflexive.'];
const partial = partialChunks.join('');
const answer = 'The two sides of the equality reduce to the same term.';

const tls = nativeTlsFixture(directory);
let calls = 0;
let upstreamError: unknown;
let firstStreamClosed = false;
const frame = (value: object) => 'data: ' + JSON.stringify(value) + '\n\n';
const gateway = createServer({ cert: fs.readFileSync(tls.cert), key: fs.readFileSync(tls.key) }, async (req, res) => {
  try {
    assert.equal(req.method, 'POST');
    assert.equal(req.url, '/conversation/v1/responses');
    assert.equal(req.headers.authorization, 'Bearer ' + apiKey);
    const chunks: Buffer[] = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = JSON.parse(Buffer.concat(chunks).toString('utf8')) as {
      model: string;
      input: { content: { text: string }[]; role: string }[];
      stream: boolean;
    };
    calls++;
    assert(calls <= 2, 'Unexpected extra Responses call');
    assert.equal(body.model, model);
    assert.equal(body.stream, true);
    const question = calls === 1 ? firstQuestion : secondQuestion;
    const context = body.input.find(item => item.role === 'user')?.content[0]?.text;
    assert(context?.includes(task));
    assert(context.includes('theorem fixture_refl'));
    assert(body.input.some(item => item.role === 'user' && item.content.some(part => part.text.includes(question))));
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    if (calls === 1) {
      res.once('close', () => (firstStreamClosed = true));
      res.write(partialChunks.map(delta => frame({ type: 'response.output_text.delta', delta })).join(''));
    } else {
      res.end(
        frame({ type: 'response.output_text.delta', delta: answer }) +
          frame({ type: 'response.completed', response: { status: 'completed' } }),
      );
    }
  } catch (error) {
    upstreamError = error;
    res.writeHead(500).end();
  }
});
gateway.listen(0, '127.0.0.1');
await once(gateway, 'listening');
const upstream = 'https://127.0.0.1:' + (gateway.address() as net.AddressInfo).port;

const storage = new WebStorage(data);
const accounts = ['owner@example.org', 'reader@example.org'].map(email => {
  const account = { id: randomUUID(), email };
  const session = {
    id: randomBytes(32).toString('hex'),
    csrf: randomBytes(32).toString('hex'),
    touchedAt: Date.now(),
    account,
  };
  storage.saveRecord(['accounts', sha(email) + '.json'], { ...account, createdAt: new Date().toISOString() });
  storage.saveSession(session);
  return {
    account,
    owner: 'account:' + account.id,
    headers: {
      Cookie: 'theoremos_session=' + session.id,
      'X-CSRF-Token': session.csrf,
      'Content-Type': 'application/json',
    },
  };
});
const [owner, other] = accounts;
const at = new Date().toISOString();
const run: WebRun = {
  id: randomUUID(),
  title: 'Reflexivity discussion',
  createdAt: at,
  updatedAt: at,
  status: 'completed',
  phase: 'finished',
  providerId: 'fixture',
  model,
  effort: 'high',
  environment: 'standard',
  source: 'theorem fixture_refl (n : Nat) : n = n := by rfl\n',
  task,
  maxTurns: 0,
  maxRunSeconds: 0,
  maxTotalTokens: 0,
  workers: 1,
  coordination: 'independent',
  events: [],
};
const oldRun = { ...run, id: randomUUID() };
storage.saveRun(owner.owner, run);
storage.saveRun(owner.owner, oldRun);

const oldQuestion = {
  id: randomUUID(),
  role: 'user',
  kind: 'text',
  text: 'What was the proof idea?',
  requestId: randomUUID(),
  createdAt: at,
  status: 'complete',
} as const;
const oldReply = {
  id: randomUUID(),
  role: 'assistant',
  kind: 'text',
  text: 'A partially saved answer.',
  replyTo: oldQuestion.id,
  createdAt: at,
  status: 'pending',
} as const;
const legacy: WebConversation = {
  id: randomUUID(),
  title: 'Saved legacy discussion',
  runId: oldRun.id,
  createdAt: at,
  updatedAt: at,
  messages: [oldQuestion, oldReply],
};
const record = (id: string) => ['owners', sha(owner.owner), 'conversations', id + '.json'];
storage.saveRecord(record(legacy.id), legacy);
fs.mkdirSync(bin);
fs.symlinkSync(process.execPath, path.join(bin, 'bun'));

async function withApp<T>(operation: (app: Awaited<ReturnType<typeof listen>>) => Promise<T>) {
  const app = await listen();
  try {
    return await operation(app);
  } finally {
    await app.stop();
  }
}

async function listen() {
  const reservation = net.createServer();
  reservation.listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = (reservation.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = 'http://127.0.0.1:' + port;
  const child = spawn(path.join(root, 'target/release/theoremos-web'), ['--compatibility'], {
    cwd: root,
    env: {
      PATH: bin,
      TMPDIR: directory,
      SSL_CERT_FILE: tls.ca,
      NODE_EXTRA_CA_CERTS: tls.ca,
      THEOREMOS_WEB_DATA_ROOT: data,
      THEOREMOS_WEB_STATIC_ROOT: directory,
      THEOREMOS_WEB_PUBLIC_URL: base,
      THEOREMOS_WEB_PORT: String(port),
      THEOREMOS_WEB_AUTH: 'email',
      THEOREMOS_WEB_SMTP_URL: 'log:',
      THEOREMOS_WEB_MAIL_FROM: 'TheoremOS <mail@example.org>',
      THEOREMOS_WEB_ALLOWLIST: accounts.map(user => user.account.email).join(','),
      THEOREMOS_WEB_PROVIDERS: JSON.stringify([
        { id: 'sub2api', name: 'Fixture default', baseUrl: upstream + '/default/v1' },
        { id: 'fixture', name: 'Fixture discussion', baseUrl: upstream + '/conversation/v1' },
      ]),
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const closed = once(child, 'close');
  let log = '';
  for (const stream of [child.stderr, child.stdout]) stream.on('data', chunk => (log += chunk));
  const stop = async () => {
    child.kill();
    await closed;
  };
  const request = (route: string, options?: RequestInit) =>
    fetch(base + route, { headers: owner.headers, ...options, signal: AbortSignal.timeout(8_000) });
  async function until<T>(check: () => Promise<T | undefined>) {
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline && child.exitCode === null) {
      if (upstreamError) throw upstreamError;
      const value = await check();
      if (value !== undefined) return value;
      await delay(25);
    }
    throw new Error('Conversation fixture did not reach its expected state\n' + log);
  }
  try {
    await until(async () => (await request('/healthz').catch(() => undefined))?.ok || undefined);
    const scratch = fs.readdirSync(directory).find(name => name.startsWith('theoremos-web-'));
    assert(scratch, 'Compatibility backend is missing');
    const socket = path.join(directory, scratch, 'backend.sock');
    fs.renameSync(socket, socket + '.paused');
    return { request, until, stop };
  } catch (error) {
    await stop();
    throw error;
  }
}

async function responseJson<T>(res: Response, status: number): Promise<T> {
  const body = await res.text();
  assert.equal(res.status, status, body);
  return JSON.parse(body);
}

const route = '/api/conversations';
type App = Awaited<ReturnType<typeof listen>>;
const get = async (app: App, uri: string, status = 200, options?: RequestInit) =>
  (await responseJson<{ conversation: WebConversation }>(await app.request(uri, options), status)).conversation;
const post = (body: object): RequestInit => ({ method: 'POST', body: JSON.stringify(body) });

try {
  const created = await withApp(async app => {
    const legacyRoute = route + '/' + legacy.id;
    assert.equal((await app.request(route, { headers: {} })).status, 401);
    assert.equal((await app.request(legacyRoute, { headers: other.headers })).status, 404);
    assert.equal((await app.request(route, { ...post({ runId: run.id }), headers: other.headers })).status, 404);
    assert.equal(
      (
        await app.request(route, {
          ...post({ runId: run.id }),
          headers: { ...owner.headers, 'X-CSRF-Token': 'invalid' },
        })
      ).status,
      403,
    );

    const restored = await get(app, legacyRoute);
    assert.equal(restored.messages[1]?.status, 'interrupted');
    assert.equal(restored.messages[1]?.text, oldReply.text);
    const replay = { text: oldQuestion.text, requestId: oldQuestion.requestId };
    assert.deepEqual(await get(app, legacyRoute + '/messages', 202, post(replay)), restored);
    assert.equal(
      (await app.request(legacyRoute + '/messages', post({ ...replay, text: 'Different question' }))).status,
      409,
    );
    assert.equal(calls, 0);

    const conversation = await get(app, route, 201, post({ runId: run.id }));
    assert.equal(conversation.runId, run.id);
    assert.deepEqual(await get(app, route, 201, post({ runId: run.id })), conversation);
    const detail = route + '/' + conversation.id;
    const renamed = await get(app, detail, 200, {
      method: 'PATCH',
      body: JSON.stringify({ title: '  Read\n the proof  ' }),
    });
    assert.equal(renamed.title, 'Read the proof');

    const first = { text: firstQuestion, requestId: randomUUID() };
    const accepted = await get(app, detail + '/messages', 202, post({ ...first, apiKey }));
    const replyId = accepted.messages.at(-1)?.id;
    assert(replyId);
    assert.equal(accepted.messages.at(-2)?.requestId, first.requestId);
    const reply = (item: WebConversation) => item.messages.find(message => message.id === replyId);
    await app.until(async () => {
      const pending = reply(await get(app, detail));
      assert.equal(pending?.status, 'pending', pending?.error);
      return pending.text === partial ? true : undefined;
    });
    assert.equal(firstStreamClosed, false);
    assert.equal(reply(storage.getRecord<WebConversation>(record(conversation.id))!)?.text, partial);
    const listed = await responseJson<{ conversations: WebConversationSummary[] }>(await app.request(route), 200);
    const summary = listed.conversations.find(item => item.id === conversation.id);
    assert(summary);
    assert.equal(summary.answering, true);
    assert(!('messages' in summary));
    assert.equal(reply(await get(app, detail + '/messages', 202, post(first)))?.status, 'pending');
    assert.equal(calls, 1);

    const stopped = await get(app, detail + '/stop', 200, { method: 'POST' });
    assert.equal(reply(stopped)?.status, 'interrupted');
    assert.equal(reply(stopped)?.text, partial);
    const second = { text: secondQuestion, requestId: randomUUID(), apiKey };
    await get(app, detail + '/messages', 202, post(second));
    const completed = await app.until(async () => {
      const item = await get(app, detail);
      const last = item.messages.at(-1);
      if (last?.status === 'error') throw new Error(last.error ?? 'Conversation completion failed');
      return last?.status === 'complete' && firstStreamClosed ? item : undefined;
    });
    assert.equal(reply(completed)?.status, 'interrupted');
    assert.equal(completed.messages.at(-1)?.text, answer);
    assert.equal(calls, 2);
    const stored = fs.readFileSync(path.join(data, ...record(conversation.id)), 'utf8');
    assert(!stored.includes(apiKey));
    return completed;
  });

  await withApp(async app => {
    const detail = route + '/' + created.id;
    assert.deepEqual(await get(app, detail), created);
    assert.deepEqual(await responseJson(await app.request(detail, { method: 'DELETE' }), 200), { deleted: true });
    assert.equal((await app.request(detail)).status, 404);
  });
  console.log(
    'Rust conversations passed owner and CSRF checks, legacy recovery, duplicate sends, streaming stop, and restart.',
  );
} finally {
  gateway.closeAllConnections();
  gateway.close();
  fs.rmSync(directory, { recursive: true, force: true });
}
