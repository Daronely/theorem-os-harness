import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { text } from 'node:stream/consumers';
// Compare the normal package entry with the original CLI using only disposable local tools.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const app = fileURLToPath(new URL('..', import.meta.url));
const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-doctor-')));
const profile = path.join(root, 'profile'),
  project = path.join(root, 'project'),
  bin = path.join(root, 'bin'),
  config = path.join(profile, 'config.toml');
const env: NodeJS.ProcessEnv = {
  PATH: bin,
  HOME: root,
  CODEX_HOME: profile,
  DEEPSCIENTIST_MATH_ENV_FILE: path.join(root, 'math.env'),
  TMPDIR: os.tmpdir(),
};
const helper = (name: string, script: string) =>
  fs.writeFileSync(path.join(bin, name), '#!/bin/sh\n' + script + '\n', { mode: 0o700 });
let count = 0;
const variants = [
  [process.execPath, path.join(app, 'scripts/mathematics/doctor.ts')],
  [path.join(app, 'bin/theorem-os'), 'doctor'],
];
async function run(command: string[], args: string[], json = true) {
  const p = spawn(command[0]!, [...command.slice(1), ...args, ...(json ? ['--json'] : [])], {
    env,
    cwd: root,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const [stdout, stderr, [status]] = await Promise.all([text(p.stdout), text(p.stderr), once(p, 'close')]);
  return { stdout, stderr, status };
}
async function compare(args: string[], json = true) {
  const output = await Promise.all(variants.map(command => run(command, args, json)));
  assert.deepEqual(output[1], output[0], args.join(' '));
  count++;
  return output[1]!;
}
const requests: string[] = [];
const server = http.createServer((req, res) => {
  assert.equal(req.method, 'HEAD');
  assert.equal(req.headers.authorization, undefined);
  requests.push(req.url!);
  res.writeHead(401);
  res.end();
});
try {
  for (const dir of [profile, project, bin]) fs.mkdirSync(dir);
  fs.writeFileSync(env.DEEPSCIENTIST_MATH_ENV_FILE!, '');
  for (const name of ['git', 'lake', 'bwrap', 'codex']) helper(name, 'exit 0');
  helper('node', 'echo v22.1.0');
  helper('bun', '[ "$1" = "--version" ] || exit 88\necho 1.4.0');
  helper('lean', 'echo "Lean (version 4.36.0, test build)"');
  fs.writeFileSync(path.join(project, 'lean-toolchain'), 'leanprover/lean4:v4.36.0\n');
  const setProvider = (body: string) =>
    fs.writeFileSync(config, 'model_provider="fixture"\n[model_providers.fixture]\n' + body);
  const read = (out: { stdout: string }) => JSON.parse(out.stdout);
  const base = await compare([]);
  assert.equal(read(base).status, 'ready');
  const flags = ['--project', project];
  assert.equal(read(await compare(flags)).status, 'ready');
  await compare(['--lean-only', ...flags], false);
  const bad = path.join(root, 'missing');
  await compare(['--project', bad]);
  await compare(['--project', ' ']);
  await compare(['--prepare']);
  await compare(['--lean-only', '--network'], false);
  fs.writeFileSync(
    path.join(project, 'lake-manifest.json'),
    JSON.stringify({ packages: [{ name: 'TestPackage', rev: '1'.repeat(40) }] }),
  );
  assert.equal((await compare(flags)).status, 1);
  const pkg = path.join(project, '.lake/packages/TestPackage');
  fs.mkdirSync(path.join(pkg, '.git'), { recursive: true });
  fs.writeFileSync(path.join(pkg, '.git/HEAD'), '1'.repeat(40) + '\n');
  fs.writeFileSync(path.join(pkg, 'Fixture.lean'), 'namespace PublicFixture\nend PublicFixture\n');
  const warmArgs = [...flags, '--prepare', '--cache-dir', path.join(root, 'image-cache')];
  assert.match((await compare(warmArgs)).stdout, /requires squashfuse, fusermount, and mksquashfs/);
  if (process.env.THEOREMOS_TEST_DOCTOR_FUSE === '1') {
    for (const tool of ['mksquashfs', 'snapfuse', 'fusermount3'])
      fs.symlinkSync('/usr/bin/' + tool, path.join(bin, tool));
    for (const creator of [0, 1]) {
      const cache = path.join(root, 'cold-cache-' + creator);
      const args = [...flags, '--prepare', '--cache-dir', cache];
      const cold = await run(variants[creator]!, args);
      assert.equal(cold.status, 0, cold.stdout);
      assert.match(cold.stdout, /Immutable dependency image verified: 1 files/);
      const images = () => fs.readdirSync(cache).filter(name => name.endsWith('.squashfs'));
      const files = images();
      assert.equal(files.length, 1);
      const stat = () => fs.statSync(path.join(cache, files[0]!), { bigint: true });
      const created = stat();
      assert.deepEqual(await run(variants[1 - creator]!, args), cold);
      assert.deepEqual(images(), files);
      assert.deepEqual([stat().ino, stat().mtimeNs], [created.ino, created.mtimeNs]);
      count++;
    }
  }
  helper('bun', '[ "$1" = "--version" ] || exit 88\necho 1.0.0');
  const oldBun = await run(variants[1]!, []);
  assert.equal(oldBun.status, 0, oldBun.stdout);
  assert.equal(read(oldBun).checks.find((check: { id: string }) => check.id === 'bun-version').status, 'warn');
  for (const name of ['bun', 'node']) fs.unlinkSync(path.join(bin, name));
  const rustOnly = await run(variants[1]!, flags);
  assert.equal(rustOnly.status, 0, rustOnly.stdout);
  assert.deepEqual(
    read(rustOnly)
      .checks.filter((check: { id: string }) => ['node', 'bun'].includes(check.id))
      .map(({ id, status }: { id: string; status: string }) => [id, status]),
    [
      ['node', 'warn'],
      ['bun', 'warn'],
    ],
  );
  helper('node', 'echo v22.1.0');
  helper('bun', '[ "$1" = "--version" ] || exit 88\necho 1.4.0');
  setProvider('env_key="FIXTURE_PROVIDER_SECRET"');
  await compare([]);
  env.FIXTURE_PROVIDER_SECRET = 'fixture-sensitive-value';
  setProvider('env_key="FIXTURE_PROVIDER_SECRET"');
  const available = await compare([]);
  assert.equal(available.status, 0);
  assert.ok(!available.stdout.includes(env.FIXTURE_PROVIDER_SECRET));
  helper('get-key', '[ -z "$FIXTURE_PROVIDER_SECRET" ] || exit 44\nprintf "%s\\n" "fixture-sensitive-value"');
  setProvider('[model_providers.fixture.auth]\ncommand="' + path.join(bin, 'get-key') + '"');
  const auth = await compare([]);
  assert.equal(auth.status, 0);
  assert.ok(!auth.stdout.includes(env.FIXTURE_PROVIDER_SECRET));
  helper('get-key', 'echo one; echo two');
  assert.equal((await compare([])).status, 1);
  fs.writeFileSync(config, 'bad TOML (!');
  await compare([]);
  await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  assert.ok(address && typeof address === 'object');
  setProvider('base_url="http://127.0.0.1:' + address.port + '/v1"');
  const network = await compare(['--network']);
  assert.equal(network.status, 0);
  assert.deepEqual(requests, ['/v1/models', '/v1/models']);
  env.DEEPSCIENTIST_MATH_ENV_FILE = bad;
  await compare([]);
  console.log(
    count +
      ' doctor reports matched the reference CLI, including redacted authentication checks and a local HTTP route probe.',
  );
} finally {
  server.close();
  fs.rmSync(root, { recursive: true, force: true });
}
