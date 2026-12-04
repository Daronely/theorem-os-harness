import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';
import { nativeFileWatchFixture } from '../tests/helpers/nativeFileWatchFixture';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const digest = (bytes: Buffer | string) => createHash('sha256').update(bytes).digest('hex');

const offlineServer =
  nativeFileWatchFixture +
  String.raw`
const send = frame => process.stdout.write(JSON.stringify(frame) + '\n');
const threadId = 'native-smoke-thread';
require('node:readline').createInterface({ input: process.stdin }).on('line', line => {
  const { method, params, id } = JSON.parse(line);
  const reply = result => send({ id, result });
  if (method === 'initialize') return reply({});
  if (method === 'thread/start') return reply({
    thread: { id: threadId }, model: params.model, reasoningEffort: params.config.model_reasoning_effort,
    approvalPolicy: params.approvalPolicy, activePermissionProfile: { id: params.config.default_permissions },
  });
  if (method === 'turn/start') {
    const turnId = params.clientUserMessageId;
    if (turnId === 'invalid-frame') { process.stdout.write('[]\n'); return; }
    if (turnId === 'oversized-frame') { process.stdout.write(Buffer.alloc(8*1024*1024+1, 120)); return; }
    if (turnId === 'drain-on-exit') {
      const frames = [
        {id, result: { turn: { id:turnId,status:'inProgress' }}},
        {method:'item/completed', params:{threadId, turnId, item:{id:'last',type:'agentMessage',text:'retained-final'}}},
        {method:'thread/tokenUsage/updated',params:{threadId,turnId,tokenUsage:{total:{totalTokens:19}}}},
        {method:'turn/completed',params:{threadId,turn:{id:turnId,status:'completed',items:[]}}},
      ];
      let bytes=Buffer.from(frames.map(frame=>JSON.stringify(frame)).join('\n')+'\n');
      while(bytes.length) bytes=bytes.subarray(require('node:fs').writeSync(1,bytes));
      process.exit(0);
    }
    // A completion can precede the response to turn/start. Only output owned by
    // the acknowledged turn may satisfy the host's completed-output check.
    const itemTurn = turnId === 'foreign-output' ? 'unrelated-turn' : turnId;
    send({ method: 'item/completed', params: { threadId, turnId: itemTurn,
      item: { id: 'final', type: 'agentMessage', text: 'offline reply' } } });
    send({ method: 'turn/completed', params: { threadId, turn: { id: 'unrelated-turn', status: 'failed' } } });
    send({ method: 'thread/tokenUsage/updated', params: { threadId, turnId, tokenUsage: { total: { totalTokens: 7 } } } });
    send({ method: 'turn/completed', params: { threadId, turn: { id: turnId, status: 'completed', items: [] } } });
    reply({ turn: { id: turnId, status: 'inProgress' } });
  }
});
`;

// This driver only touches its own direct children. The writer signals readiness
// before cancellation, without a startup sleep or a scheduled race.
const driver = `
const { runMathProcess, trackMathProcessSession, confirmMathProcessStopped, createCodexMathSession, nativeProcess } = require(process.argv[1]);
if (!nativeProcess) throw new Error('native backend not loaded');
(async () => {
  const cwd = process.cwd();
  const normal = await runMathProcess('/usr/bin/printf', ['abcdef'], { cwd, timeoutMs: 3000, outputLimit: 3 });
  const { once } = require('node:events');
  const shell = require('node:child_process').spawn('/bin/bash', ['-c',
    'set -m; sleep 5 </dev/null >/dev/null 2>&1 & echo $!; read -r quit'], { cwd, detached: true });
  trackMathProcessSession(shell);
  const closed = once(shell, 'close');
  const [line] = await once(shell.stdout, 'data');
  const stray = Number(String(line).trim());
  const stat = () => {
    try { return require('node:fs').readFileSync('/proc/' + stray + '/stat', 'utf8').split(') ')[1].split(' '); }
    catch (error) { if (error.code !== 'ENOENT') throw error; }
  };
  try {
    const initial = stat();
    require('node:assert/strict').equal(Number(initial[3]), shell.pid);
    require('node:assert/strict').equal(Number(initial[2]), stray);
    shell.stdin.end();
    await closed;
    require('node:assert/strict').deepEqual(await confirmMathProcessStopped(shell), {status:'stopped'});
    require('node:assert/strict').ok([undefined, 'Z', 'X', 'x'].includes(stat()?.[0]));
  } finally { shell.stdin.destroy(); }
  const abort = new AbortController();
  let owned;
  const cancelled = await runMathProcess('/bin/sh', ['-c', 'printf ready; exec /bin/sleep 5'], {
    cwd, timeoutMs: 3000, stopGraceMs: 100, signal: abort.signal,
    onDuplexSpawn: child => { owned = child; },
    onOutput: () => abort.abort(),
  });
  const usage = [];
  const session = await createCodexMathSession({
    executable: require('node:path').join(cwd, 'offline-codex.cjs'), workspace: cwd, profile: cwd,
    model: 'fixture-model', effort: 'high', instructions: 'Offline lifecycle fixture.',
    environment: { PATH: process.env.PATH }, onUsage: (...args) => usage.push(args), signal: AbortSignal.timeout(5000),
  });
  try {
    const status = await session.run('offline test', 'native-turn', cwd, () => {});
    const response = session.lastCompletedResponse;
    const second = await session.run('foreign items only', 'foreign-output', cwd, () => {});
    require('node:assert/strict').equal(second, 'failed');
    require('node:assert/strict').equal(session.lastCompletedResponse, undefined);
    require('node:assert/strict').equal(await session.run('a last message', 'drain-on-exit', cwd, () => {}), 'completed');
    require('node:assert/strict').deepEqual(session.lastCompletedResponse, {turnId:'drain-on-exit',text:'retained-final'});
    const sessionStop = await session.stopForFreeze();
    console.log(JSON.stringify({ normal, cancelled, receipt: await confirmMathProcessStopped(owned),
      status, threadId: session.threadId, response, usage, sessionStop }));
  } finally { await session.close(); }
  for (const [id, reason] of [['invalid-frame','invalid_frame'],['oversized-frame','frame_too_large']]) {
    const broken = await createCodexMathSession({
      executable: require('node:path').join(cwd,'offline-codex.cjs'), workspace:cwd, profile:cwd,
      model:'fixture-model', effort:'high', instructions:'Offline transport failure.', environment:{PATH:process.env.PATH},
    });
    try {
      await require('node:assert/strict').rejects(broken.run('probe',id,cwd,()=>{}), new RegExp('math_codex_transport_closed:'+reason));
    } finally { await broken.close(); }
  }
})().catch(e => { console.error(e); process.exitCode = 1; });
`;

async function smoke() {
  const source = fs.readFileSync(path.join(root, 'target/release/libtheoremos_process.so'));
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-process-'));
  try {
    const bundle = path.join(tmp, 'process.cjs');
    const addon = path.join(tmp, 'theoremos-process.node');
    const cwd = path.join(tmp, 'work');
    fs.mkdirSync(cwd);
    fs.writeFileSync(path.join(cwd, 'offline-codex.cjs'), '#!/usr/bin/env node\n' + offlineServer, { mode: 0o700 });
    await build({
      stdin: {
        contents:
          "export { runMathProcess, trackMathProcessSession, confirmMathProcessStopped } from './src/math/mathProcess';" +
          "export { createCodexMathSession } from './src/runtime/codexSession';" +
          "export { nativeProcess } from './src/math/nativeProcess';",
        resolveDir: root,
      },
      bundle: true,
      platform: 'node',
      format: 'cjs',
      outfile: bundle,
      loader: { '.py': 'text', '.lean': 'text' },
      define: { __THEOREMOS_NATIVE_PROCESS_SHA256__: JSON.stringify(digest(source)) },
    });
    const run = (runtime: string, program: string) =>
      spawnSync(runtime, ['-e', program, bundle], { cwd, encoding: 'utf8', timeout: 15_000 });
    for (const runtime of ['node', 'bun']) {
      fs.writeFileSync(addon, source, { mode: 0o444, flag: 'wx' });
      const ok = run(runtime, driver);
      assert.equal(ok.status, 0, ok.error?.message ?? ok.stderr);
      const { normal, cancelled, receipt, status, threadId, response, usage, sessionStop } = JSON.parse(ok.stdout);
      assert.equal(normal.started, true);
      assert.equal(normal.exitCode, 0);
      assert.equal(normal.stdout, 'def');
      assert.equal(normal.stdoutSha256, digest('abcdef'));
      assert.equal(cancelled.aborted, true);
      assert.match(cancelled.signal, /^SIG(?:TERM|KILL)$/);
      assert.deepEqual(receipt, { status: 'stopped' });
      assert.equal(status, 'completed');
      assert.equal(threadId, 'native-smoke-thread');
      assert.deepEqual(response, { turnId: 'native-turn', text: 'offline reply' });
      assert.deepEqual(usage, [
        ...['native-turn', 'foreign-output'].map(turnId => [{ totalTokens: 7 }, { turnId }]),
        [{ totalTokens: 19 }, { turnId: 'drain-on-exit' }],
      ]);
      assert.deepEqual(sessionStop, { status: 'stopped' });
      fs.unlinkSync(addon);
      // A native-pinned build must never silently use TypeScript instead.
      for (const condition of ['missing', 'changed']) {
        if (condition === 'changed') fs.writeFileSync(addon, 'not the pinned addon', { mode: 0o444 });
        const invalid = run(runtime, 'require(process.argv[1])');
        assert.equal(invalid.status, 1, invalid.error?.message ?? invalid.stderr);
        assert.match(invalid.stderr, condition === 'missing' ? /math_native_process|ENOENT/ : /math_native_process/);
      }
      fs.unlinkSync(addon);
      console.log(`${runtime}: native process, offline Codex turn, shutdown and addon integrity passed.`);
    }
    // The image entrypoint runs the TypeScript worker directly. Exercise the
    // same layout and launch flags from a different cwd with a disposable worker.
    const image = path.join(tmp, 'image');
    for (const dir of ['src/math', 'apps/web', 'out/main']) fs.mkdirSync(path.join(image, dir), { recursive: true });
    for (const file of ['apps/web/worker-entrypoint.sh', 'src/math/nativeProcess.ts'])
      fs.copyFileSync(path.join(root, file), path.join(image, file));
    fs.writeFileSync(path.join(image, 'out/main/theoremos-process.node'), source, { mode: 0o444 });
    fs.writeFileSync(path.join(image, 'out/main/theoremos-process.sha256'), digest(source) + '\n');
    fs.writeFileSync(
      path.join(image, 'apps/web/worker.ts'),
      "import { nativeProcess } from '../../src/math/nativeProcess';\nconsole.log(nativeProcess?.exitTicks());\n",
    );
    const worker = spawnSync('/bin/sh', [path.join(image, 'apps/web/worker-entrypoint.sh'), 'standard', 'run'], {
      cwd,
      encoding: 'utf8',
      timeout: 5000,
    });
    assert.equal(worker.status, 0, worker.error?.message ?? worker.stderr);
    assert.match(worker.stdout.trim(), /^\d+$/);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.platform === 'linux') await smoke();
