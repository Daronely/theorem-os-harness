import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { nativeRoleFixture } from '../tests/helpers/nativeRoleFixture';

declare const Bun: {
  file(file: string): Blob;
  serve(options: {
    hostname: string;
    port: number;
    tls: { cert: Blob; key: Blob };
    fetch(request: Request): Promise<Response>;
  }): { port: number; stop(closeActiveConnections: boolean): void };
};

const fixtureRoot = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-https-role-')));
const binary = path.resolve(process.env.THEOREMOS_TEST_CLI ?? 'target/release/theorem-os');
const secret = 'fixture-role-bearer';
const cert = path.join(fixtureRoot, 'cert.pem');
const key = path.join(fixtureRoot, 'key.pem');
const ca = path.join(fixtureRoot, 'ca.pem');
const caKey = path.join(fixtureRoot, 'ca-key.pem');
const request = path.join(fixtureRoot, 'server.csr');
const extensions = path.join(fixtureRoot, 'server.ext');
const model = 'fixture/model';
const lean = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0/bin');
let received = 0;
let server: ReturnType<typeof Bun.serve> | undefined;

try {
  execFileSync(
    'openssl',
    [
      'req',
      '-x509',
      '-newkey',
      'rsa:2048',
      '-nodes',
      '-days',
      '1',
      '-subj',
      '/CN=TheoremOS fixture CA',
      '-keyout',
      caKey,
      '-out',
      ca,
    ],
    { stdio: 'pipe' },
  );
  execFileSync(
    'openssl',
    ['req', '-new', '-newkey', 'rsa:2048', '-nodes', '-subj', '/CN=localhost', '-keyout', key, '-out', request],
    { stdio: 'pipe' },
  );
  fs.writeFileSync(extensions, 'subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n');
  execFileSync(
    'openssl',
    [
      'x509',
      '-req',
      '-in',
      request,
      '-CA',
      ca,
      '-CAkey',
      caKey,
      '-set_serial',
      '1',
      '-days',
      '1',
      '-extfile',
      extensions,
      '-out',
      cert,
    ],
    { stdio: 'pipe' },
  );
  server = Bun.serve({
    hostname: '127.0.0.1',
    port: 0,
    tls: { cert: Bun.file(cert), key: Bun.file(key) },
    async fetch(request) {
      assert.equal(new URL(request.url).pathname, '/v1/responses');
      assert.equal(request.headers.get('authorization'), 'Bearer ' + secret);
      const body = (await request.json()) as { model: string; reasoning: { effort: string }; store: boolean };
      assert.equal(body.model, model);
      assert.equal(body.reasoning.effort, 'high');
      assert.equal(body.store, false);
      received++;
      return Response.json({ text: secret, usage: { input_tokens: 3, output_tokens: 1, total_tokens: 4 } });
    },
  });
  const peer = nativeRoleFixture(
    path.join(fixtureRoot, 'peer'),
    `
def answer(data, params):
    request = urllib.request.Request('http://127.0.0.1:18888/v1/responses',
        data=json.dumps(dict(model='fixture/model', reasoning={'effort':'high'}, input='fixture', store=False)).encode(),
        headers={'Content-Type':'application/json','Authorization':'Bearer '+os.environ['FORMALIZATION_RELAY_CAPABILITY']})
    try:
        with urllib.request.urlopen(request, timeout=10) as result:
            assert json.load(result)['text'] == '[redacted]'
    except urllib.error.HTTPError as error:
        pathlib.Path('fixture-error').write_bytes(error.read())
        raise
    decision = dict(inputDigest=data['inputDigest'], decision='none', reason='No prerequisite',
        name=None, summary=None, sources=None, lean=None, target=None, application=None,
        remaining=None, consumerApplication=None)
    pathlib.Path('draft.json').write_text(json.dumps(decision))
    pathlib.Path('draft.json').rename('OUTPUT.json')
`,
  );
  fs.writeFileSync(
    path.join(peer.profile, 'config.toml'),
    `model = "${model}"
model_provider = "web_provider"

[model_providers.web_provider]
base_url = "https://127.0.0.1:${server.port}/v1"
wire_api = "responses"
env_key = "THEOREMOS_PROVIDER_API_KEY"
`,
  );
  const projection = path.join(fixtureRoot, 'empty.env');
  const source = path.join(fixtureRoot, 'challenge.lean');
  const directory = path.join(fixtureRoot, 'library-build');
  fs.writeFileSync(projection, '');
  fs.writeFileSync(source, 'theorem httpsFixture : True := by sorry\n');
  const env = {
    ...process.env,
    PATH: `${lean}:/usr/bin:/bin`,
    DEEPSCIENTIST_MATH_ENV_FILE: projection,
    THEOREMOS_LIBRARY_HOST_CONFIG: undefined,
    THEOREMOS_PROVIDER_API_KEY: secret,
    SSL_CERT_FILE: ca,
  };
  const run = async (...args: string[]) => {
    const child = spawn(binary, args, {
      cwd: fixtureRoot,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 45_000,
    });
    const chunks = { stdout: '', stderr: '' };
    child.stdout.on('data', chunk => (chunks.stdout += String(chunk)));
    child.stderr.on('data', chunk => (chunks.stderr += String(chunk)));
    const status = await new Promise((resolve, reject) => {
      child.once('error', reject);
      child.once('close', resolve);
    });
    const diagnostic = fs
      .globSync('modules/*/round-*/plan-*/fixture-error', { cwd: directory })
      .map(file => fs.readFileSync(path.join(directory, file), 'utf8'))
      .join('\n');
    assert.equal(status, 0, chunks.stdout + chunks.stderr + diagnostic);
    return JSON.parse(chunks.stdout);
  };
  const build = await run('build', '--native-only', '--state-root', path.join(fixtureRoot, 'build'));
  await run(
    'auto-library',
    '--phase',
    'prepare',
    '--directory',
    directory,
    '--environment',
    'standard',
    '--challenge-id',
    'https-fixture',
    '--challenge-file',
    source,
    '--pool',
    path.join(fixtureRoot, 'pool'),
    '--build-manifest',
    build.buildManifestRef,
    '--codex',
    peer.executable,
    '--profile',
    peer.profile,
    '--model',
    model,
    '--max-rounds',
    '1',
    '--planner-turn-seconds',
    '30',
  );
  const report = await run('auto-library', '--phase', 'run', '--directory', directory);
  assert.equal(report.status, 'none');
  assert.equal(received, 1);
  console.log('Native role used the pinned HTTPS endpoint and kept the bearer outside the sandbox.');
} finally {
  server?.stop(true);
  fs.rmSync(fixtureRoot, { recursive: true, force: true });
}
