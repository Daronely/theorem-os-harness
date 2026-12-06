import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { randomBytes } from 'node:crypto';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { parse as parseToml } from 'smol-toml';
import { prepareFormalizationSandbox, type FormalizationSandbox } from '../src/runtime/formalizationSandbox';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { MATH_PROOF_ENVIRONMENT_ENV } from '../src/math/mathProofEnvironment';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { compiledFormalizationLibrary, formalizationLibraryLean } from './helpers/formalizationLibraryFixture';

const mocks = vi.hoisted(() => ({
  relay: vi.fn(),
  cache: vi.fn(),
  resolve: vi.fn(),
  prepare: vi.fn(),
  lease: vi.fn(),
}));
vi.mock('../src/runtime/formalizationRelay', () => ({ startFormalizationRelay: mocks.relay }));
vi.mock('../src/math/verifier', () => ({ resolveMathematicsLakePackagesCache: mocks.cache }));
vi.mock('../src/math/mathProofEnvironment', () => ({
  MATH_PROOF_ENVIRONMENT_ENV: 'DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT',
  resolveMathProofEnvironment: mocks.resolve,
  prepareMathProofEnvironment: mocks.prepare,
  acquireMathProofEnvironmentLease: mocks.lease,
}));

// Real Linux namespaces and shell processes; all model traffic ends at a synthetic local
// Unix socket server. No provider credentials, model invocation or benchmark result is used.
const roots: string[] = [],
  sandboxes: FormalizationSandbox[] = [],
  relayClosers: (() => Promise<void>)[] = [];
const observed: { host: string | undefined; route: string | undefined; authorized: boolean }[] = [];
const nativePython = fs.existsSync('/usr/bin/python3') ? fs.realpathSync('/usr/bin/python3') : '';
const nativeRoleCli = process.env.THEOREMOS_TEST_CLI;
function useNativeRoleLauncher() {
  const file = fs.realpathSync(nativeRoleCli!);
  vi.stubGlobal('__THEOREMOS_ROLE_LAUNCHER__', { file, sha256: mathDigest(fs.readFileSync(file)) });
}
const legacyElanRoot = process.env.THEOREMOS_TEST_LEGACY_ELAN_ROOT;
const legacyPackages = process.env.THEOREMOS_TEST_LEGACY_PACKAGES;
const installedCodex = (process.env.PATH ?? '')
  .split(path.delimiter)
  .map(directory => path.join(directory, 'codex'))
  .find(file => fs.existsSync(file));
const protocolFiles = [
  { name: 'INPUT.json', text: '{"synthetic":"role input only"}', maxBytes: 8_000_000 },
  {
    name: 'ROLE.md',
    text: '# Synthetic role\nRead INPUT.json and write OUTPUT.json matching OUTPUT.schema.json.\n',
    maxBytes: 256_000,
  },
  {
    name: 'OUTPUT.schema.json',
    text: '{"type":"object","properties":{"synthetic":{"type":"string"}},"required":["synthetic"],"additionalProperties":false}',
    maxBytes: 1_000_000,
  },
] as const;
function fixture() {
  const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'formalization-sandbox-test-')));
  roots.push(directory);
  const workspace = path.join(directory, 'role'),
    profile = path.join(directory, 'host-profile');
  fs.mkdirSync(workspace);
  fs.mkdirSync(profile);
  for (const { name, text } of protocolFiles) fs.writeFileSync(path.join(workspace, name), text);
  fs.writeFileSync(path.join(profile, 'history.jsonl'), 'HOST_HISTORY_CANARY');
  fs.writeFileSync(path.join(profile, 'auth.json'), 'HOST_CREDENTIAL_CANARY');
  fs.writeFileSync(path.join(directory, 'gold.lean'), 'HOST_GOLD_CANARY');
  const sibling = path.join(directory, 'other-role');
  fs.mkdirSync(sibling);
  fs.writeFileSync(path.join(sibling, 'OUTPUT.json'), 'SIBLING_REVIEW_CANARY');
  return { directory, workspace, profile, sibling };
}
async function prepare(f: ReturnType<typeof fixture>, overrides: Record<string, unknown> = {}) {
  const sandbox = await prepareFormalizationSandbox({
    workspace: f.workspace,
    executable: nativePython,
    profile: f.profile,
    model: 'deepseek-flash',
    effort: 'max',
    environment: 'standard',
    env: { PATH: '/usr/bin:/bin', HOST_PRIVATE_CANARY: 'HOST_ENVIRONMENT_CANARY' },
    ...overrides,
  });
  sandboxes.push(sandbox);
  roots.push(path.dirname(sandbox.receipt.auditDirectory));
  return sandbox;
}
function runCommand(sandbox: FormalizationSandbox, command: string[], input = '', timeoutMs = 8000) {
  const helper = Math.max(
    sandbox.args.lastIndexOf('/opt/formalization/launch.py'),
    sandbox.args.lastIndexOf('__role-launch'),
  );
  expect(helper).toBeGreaterThan(sandbox.args.indexOf('--'));
  const args = [...sandbox.args.slice(0, helper + 1), ...command];
  return new Promise<{ status: number | null; stdout: string; stderr: string; namespaceInfo: string }>(
    (resolve, reject) => {
      const child = spawn(sandbox.command, args, {
        env: sandbox.env,
        detached: true,
        stdio: ['pipe', 'pipe', 'pipe', ...(sandbox.inheritedFds ?? []), 'pipe'],
      });
      let stdout = '',
        stderr = '',
        namespaceInfo = '';
      child.stdout!.on('data', chunk => {
        stdout += chunk;
      });
      child.stderr!.on('data', chunk => {
        stderr += chunk;
      });
      child.stdio[sandbox.infoDescriptor]?.on('data', chunk => {
        namespaceInfo += chunk;
      });
      const timer = setTimeout(() => {
        try {
          process.kill(-child.pid!, 'SIGKILL');
        } catch {}
      }, timeoutMs);
      child.once('error', error => {
        clearTimeout(timer);
        reject(error);
      });
      child.once('close', status => {
        clearTimeout(timer);
        resolve({ status, stdout, stderr, namespaceInfo });
      });
      child.stdin!.end(input);
    },
  );
}
const run = (sandbox: FormalizationSandbox, script: string) =>
  runCommand(sandbox, ['/usr/bin/python3', '-I', '-c', script]);

beforeEach(() => {
  observed.length = 0;
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.relay.mockImplementation(async ({ socketPath }: { socketPath: string }) => {
    const apiKey = randomBytes(24).toString('hex');
    const server = createServer((request, response) => {
      observed.push({
        host: request.headers.host,
        route: request.url,
        authorized: request.headers.authorization === 'Bearer ' + apiKey,
      });
      request.resume();
      const reply = () => {
        response.writeHead(200, { 'Content-Type': 'application/json', Connection: 'close' });
        response.end('{"synthetic":"no-model"}');
      };
      if (request.headers['x-fixture-delayed-response']) setTimeout(reply, 75);
      else reply();
    });
    await new Promise<void>((resolve, reject) => {
      server.once('error', reject);
      server.listen(socketPath, resolve);
    });
    let closing: Promise<void> | undefined;
    const close = () =>
      (closing ??= new Promise<void>((resolve, reject) => {
        server.close(error => (error ? reject(error) : resolve()));
        server.closeAllConnections();
      }));
    relayClosers.push(close);
    return {
      socketPath,
      apiKey,
      httpHost: 'formalization-relay.local',
      route: '/v1/responses',
      receipt: { providerId: 'sub2api' },
      close,
    };
  });
});
afterEach(async () => {
  vi.unstubAllGlobals();
  for (const sandbox of sandboxes.splice(0)) await sandbox.close();
  for (const close of relayClosers.splice(0)) await close();
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

describe.skipIf(process.platform !== 'linux' || !nativePython || !fs.existsSync('/usr/bin/bwrap'))(
  'formalization full-process sandbox',
  () => {
    it('binds a native final-response schema to the independently mounted frozen schema', async () => {
      const f = fixture(),
        outputSchema = JSON.parse(protocolFiles[2].text);
      const sandbox = await prepare(f, { outputSchema });
      expect(mocks.relay.mock.calls[0]![0].outputSchema).toEqual(outputSchema);
      expect(sandbox.receipt.outputSchemaSha256).toBe(mathDigest(protocolFiles[2].text));
      await expect(prepare(f, { outputSchema: { ...outputSchema, additionalProperties: true } })).rejects.toThrow(
        'formalization_sandbox_output_schema_mismatch',
      );
      expect(mocks.relay).toHaveBeenCalledOnce();
    });

    it('denies host gold, sibling reviews, history, host proc roots, networking and all three protocol writes', async () => {
      const f = fixture(),
        sandbox = await prepare(f);
      fs.symlinkSync(path.join(f.directory, 'gold.lean'), path.join(f.workspace, 'escape'));
      const result = await run(
        sandbox,
        `import json, os, socket, subprocess
blocked = {}
for name, file in ${JSON.stringify({
          gold: path.join(f.directory, 'gold.lean'),
          sibling: path.join(f.sibling, 'OUTPUT.json'),
          history: path.join(f.profile, 'history.jsonl'),
          credential: path.join(f.profile, 'auth.json'),
          proc: '/proc/1/root' + path.join(f.directory, 'gold.lean'),
          link: '/workspace/escape',
        })}.items():
    try:
        open(file).read()
        blocked[name] = False
    except OSError: blocked[name] = True
for name, file in [('input', '/workspace/INPUT.json'), ('role', '/workspace/ROLE.md'), ('schema', '/workspace/OUTPUT.schema.json'), ('configuration', '/profile/config.toml')]:
    try:
        open(file, 'a').write('changed')
        blocked[name] = False
    except OSError: blocked[name] = True
try:
    socket.create_connection(('1.1.1.1', 443), timeout=0.2).close()
    blocked['network'] = False
except OSError: blocked['network'] = True
blocked['environment'] = 'HOST_PRIVATE_CANARY' not in os.environ
blocked['descriptor'] = 'DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT' not in os.environ
assert subprocess.run(['/bin/bash', '--noprofile', '--norc', '-c', 'printf shell-works'], capture_output=True, text=True).stdout == 'shell-works'
open('/workspace/OUTPUT.json', 'w').write('{"synthetic":"shell output"}')
open('/profile/session-audit.json', 'w').write('{"synthetic":"role-owned audit"}')
print(json.dumps(blocked))`,
      );
      expect(result).toMatchObject({ status: 0, stderr: '' });
      expect(JSON.parse(result.stdout)).toEqual({
        gold: true,
        sibling: true,
        history: true,
        credential: true,
        proc: true,
        link: true,
        input: true,
        role: true,
        schema: true,
        configuration: true,
        network: true,
        environment: true,
        descriptor: true,
      });
      for (const { name, text } of protocolFiles)
        expect(fs.readFileSync(path.join(f.workspace, name), 'utf8')).toBe(text);
      expect(sandbox.receipt).toMatchObject({
        schema: 'theorem-os.formalization-sandbox.v2',
        inputSha256: mathDigest(protocolFiles[0].text),
        roleInstructionsSha256: mathDigest(protocolFiles[1].text),
        outputSchemaSha256: mathDigest(protocolFiles[2].text),
      });
      expect(fs.existsSync(path.join(f.workspace, 'OUTPUT.json'))).toBe(true);
      await sandbox.close();
      await sandbox.close();
      expect(fs.existsSync(path.join(sandbox.receipt.auditDirectory, 'session-audit.json'))).toBe(true);
      expect(fs.existsSync(path.join(path.dirname(sandbox.receipt.auditDirectory), 'model.sock'))).toBe(false);
      expect(JSON.stringify(sandbox.receipt)).not.toMatch(/HOST_(?:CREDENTIAL|HISTORY|ENVIRONMENT)_CANARY/u);
    });

    it('mounts independent immutable protocol snapshots after the host originals change', async () => {
      const f = fixture(),
        sandbox = await prepare(f);
      for (const { name } of protocolFiles)
        fs.writeFileSync(path.join(f.workspace, name), 'SYNTHETIC_HOST_REPLACEMENT');
      const result = await run(
        sandbox,
        `import json
expected = ${JSON.stringify(Object.fromEntries(protocolFiles.map(({ name, text }) => [name, text])))}
for name, text in expected.items():
    assert open('/workspace/' + name).read() == text
    try:
        import os
        os.unlink('/workspace/' + name)
        raise AssertionError('replaceable protocol snapshot: ' + name)
    except OSError: pass
print('independent snapshots passed')`,
      );
      expect(result).toMatchObject({ status: 0, stdout: 'independent snapshots passed\n', stderr: '' });
    });

    it('discovers bounded standard-library metadata before explicitly requesting full types in the namespace', async () => {
      const f = fixture(),
        sandbox = await prepare(f),
        missing = 'Nat.missing_library_api_fixture';
      const command = ['/usr/bin/python3', '-I', '/opt/formalization/library-api.py'];
      const literalQueries = ['Fin.cast.*', 'Fin.cast"', 'TheoremOS.不存在_🔍'];
      const discovery = await runCommand(
        sandbox,
        [
          ...command,
          '--query',
          'Fin.cast',
          '--query',
          'fIN.CAST',
          '--query',
          'NAT.ADD_ZERO',
          '--query',
          missing,
          ...literalQueries.flatMap(query => ['--query', query]),
          '--query',
          'Fin.cast',
          '--limit',
          '2',
        ],
        '',
        95_000,
      );
      expect(discovery.status, discovery.stderr + discovery.stdout).toBe(0);
      expect(discovery.stderr).toBe('');
      const discovered = JSON.parse(discovery.stdout),
        config = getLeanTaskEnvironment('standard');
      const identity = {
        schema: 'theorem-os.library-api.v2',
        authority: 'advisory-lean-process',
        environment: 'standard',
        toolchain: config.toolchain,
        environmentDigest: config.dependencyDigest,
        mathlibRevision: null,
      };
      expect(discovered).toMatchObject(identity);
      expect(discovered.symbols).toEqual([]);
      expect(discovered).not.toHaveProperty('queryModulePrefixes');
      const [upper, lower, exact, absent] = discovered.queries;
      expect(discovered.queries).toHaveLength(7);
      expect(upper.query).toBe('Fin.cast');
      expect(lower.query).toBe('fIN.CAST');
      expect(upper.names).toHaveLength(2);
      expect(upper.totalMatches).toBeGreaterThan(2);
      expect(upper.truncated).toBe(true);
      expect(lower).toEqual({ ...upper, query: 'fIN.CAST' });
      for (const query of discovered.queries) {
        expect(query.matches.map((match: any) => match.name)).toEqual(query.names);
        for (const match of query.matches) {
          expect(match).toEqual({
            name: expect.any(String),
            module: expect.any(String),
            kind: expect.any(String),
            class: expect.any(Boolean),
            structure: expect.any(Boolean),
          });
          expect(match.module).not.toBe('');
          expect(match.kind).not.toBe('');
          expect(match).not.toHaveProperty('type');
          expect(match).not.toHaveProperty('fields');
        }
      }
      for (const name of upper.names) expect(name.toLowerCase()).toContain('fin.cast');
      expect(exact.names[0]).toBe('Nat.add_zero');
      expect(exact.matches[0]).toMatchObject({ name: 'Nat.add_zero', kind: 'theorem', class: false, structure: false });
      expect(absent).toEqual({ query: missing, totalMatches: 0, truncated: false, names: [], matches: [] });
      expect(discovered.queries.slice(4)).toEqual(
        literalQueries.map(query => ({ query, totalMatches: 0, truncated: false, names: [], matches: [] })),
      );

      const names = ['Nat.add_zero', 'Nat', 'Inhabited', missing, 'nat.add_zero', upper.names[0], 'Nat.add_zero'];
      const result = await runCommand(
        sandbox,
        [...command, ...names.flatMap(name => ['--name', name]), '--query', 'Fin.cast', '--limit', '2'],
        '',
        95_000,
      );
      expect(result.status, result.stderr + result.stdout).toBe(0);
      expect(result.stderr).toBe('');
      const packet = JSON.parse(result.stdout);
      expect(packet).toMatchObject(identity);
      expect(packet).not.toHaveProperty('queryModulePrefixes');
      expect(packet.symbols.map((symbol: any) => symbol.name)).toEqual([...new Set(names)]);
      expect(packet.queries).toEqual([upper]);
      const inspected = packet.symbols.find((symbol: any) => symbol.name === upper.names[0]);
      expect(inspected).toMatchObject({
        ...upper.matches[0],
        exists: true,
        type: expect.any(String),
        fields: expect.any(Array),
      });
      expect(inspected.type.trim()).not.toBe('');
      const addition = packet.symbols.find((item: any) => item.name === 'Nat.add_zero');
      expect(addition).toMatchObject({ exists: true, kind: 'theorem', class: false, structure: false, fields: [] });
      expect(addition.module).toMatch(/^Init(?:\.|$)/u);
      expect(addition.type).toContain('Nat');
      expect(addition.type).toContain('Eq');
      expect(packet.symbols.find((item: any) => item.name === 'Nat')).toMatchObject({
        exists: true,
        kind: 'inductive',
        fields: [],
      });
      const inhabited = packet.symbols.find((item: any) => item.name === 'Inhabited');
      expect(inhabited).toMatchObject({
        exists: true,
        class: true,
        structure: true,
        fields: [expect.objectContaining({ name: 'Inhabited.default' })],
      });
      expect(inhabited.fields[0].type).toContain('Inhabited');
      for (const name of [missing, 'nat.add_zero'])
        expect(packet.symbols.find((item: any) => item.name === name)).toEqual({ name, exists: false });
      expect(packet.symbols.filter((item: any) => item.name === 'Nat.add_zero')).toHaveLength(1);
      for (const symbol of packet.symbols) {
        expect(symbol).not.toHaveProperty('value');
        expect(symbol).not.toHaveProperty('proof');
        if (symbol.exists) expect(symbol.type).not.toContain('⋯');
      }
      expect(fs.readdirSync(f.workspace).sort()).toEqual(protocolFiles.map(file => file.name).sort());
      expect(observed).toEqual([]);
    }, 100_000);

    it('filters query counts and matches by case-sensitive module boundaries while preserving exact-name inspection', async () => {
      const f = fixture(),
        sandbox = await prepare(f);
      const command = [
        '/usr/bin/python3',
        '-I',
        '/opt/formalization/library-api.py',
        '--name',
        'Nat.add_zero',
        '--name',
        'Inhabited',
        '--query',
        'NAT.ADD_ZERO',
        '--query',
        'Inhabited',
        '--limit',
        '1',
      ];
      const lookup = async (prefixes: string[] = []) => {
        const result = await runCommand(
          sandbox,
          [...command, ...prefixes.flatMap(prefix => ['--module-prefix', prefix])],
          '',
          95_000,
        );
        expect(result.status, result.stderr + result.stdout).toBe(0);
        expect(result.stderr).toBe('');
        return { packet: JSON.parse(result.stdout), text: result.stdout };
      };
      const baseline = await lookup();
      const modules = baseline.packet.symbols.map((symbol: any) => symbol.module) as string[];
      expect(modules[0]).toMatch(/^Init\./u);
      expect(modules[1]).toBe('Init.Prelude');
      expect(modules[0]).not.toBe(modules[1]);
      expect(baseline.packet).not.toHaveProperty('queryModulePrefixes');
      const scoped = [];
      for (const module of modules) {
        const { packet } = await lookup([module]);
        scoped.push(packet);
        expect(packet.queryModulePrefixes).toEqual([module]);
        expect(packet.symbols).toEqual(baseline.packet.symbols);
        for (const query of packet.queries) {
          expect(query.totalMatches).toBeGreaterThanOrEqual(query.names.length);
          expect(query.truncated).toBe(query.totalMatches > 1);
          expect(query.matches.map((match: any) => match.name)).toEqual(query.names);
          for (const match of query.matches) expect(match.module).toBe(module);
        }
      }
      expect(scoped[0].queries[0].names).toEqual(['Nat.add_zero']);
      expect(scoped[1].queries[1].names).toEqual(['Inhabited']);
      expect(scoped[1].queries[1].totalMatches).toBeGreaterThan(1);
      expect(scoped[1].queries[1].truncated).toBe(true);

      // Eight arguments are permitted and deduplicated in order. Disjoint defining
      // modules provide an independent union/count oracle for multiple-prefix OR.
      const { packet: union } = await lookup([...modules, ...Array<string>(6).fill(modules[0])]);
      expect(union.queryModulePrefixes).toEqual(modules);
      expect(union.symbols).toEqual(baseline.packet.symbols);
      expect(union.queries.map((query: any) => query.names[0])).toEqual(['Nat.add_zero', 'Inhabited']);
      for (let index = 0; index < union.queries.length; index++) {
        const query = union.queries[index];
        expect(query.totalMatches).toBe(scoped[0].queries[index].totalMatches + scoped[1].queries[index].totalMatches);
        expect(query.truncated).toBe(query.totalMatches > 1);
        for (const match of query.matches) expect(modules).toContain(match.module);
      }
      const { packet: subtree } = await lookup(['Init']);
      expect(subtree.queries.map((query: any) => query.names[0])).toEqual(['Nat.add_zero', 'Inhabited']);
      for (const query of subtree.queries)
        for (const match of query.matches) expect(match.module).toMatch(/^Init(?:\.|$)/u);
      for (const prefix of ['Ini', 'init', 'TheoremOS.不存在_🔍', '🔍'.repeat(128)]) {
        const { packet } = await lookup([prefix]);
        expect(packet.queryModulePrefixes).toEqual([prefix]);
        expect(packet.symbols).toEqual(baseline.packet.symbols);
        expect(packet.queries).toEqual(
          ['NAT.ADD_ZERO', 'Inhabited'].map(query => ({
            query,
            totalMatches: 0,
            truncated: false,
            names: [],
            matches: [],
          })),
        );
      }
      expect((await lookup()).text).toBe(baseline.text);
      expect(fs.readdirSync(f.workspace).sort()).toEqual(protocolFiles.map(file => file.name).sort());
      expect(observed).toEqual([]);
    }, 100_000);

    it('rejects excess, blank and oversized module prefixes before starting a lookup', async () => {
      const f = fixture(),
        sandbox = await prepare(f);
      const result = await runCommand(sandbox, [
        '/usr/bin/python3',
        '-I',
        '-c',
        `import json, pathlib, subprocess
command = ['/usr/bin/python3', '-I', '/opt/formalization/library-api.py', '--query', 'Nat.add_zero']
before = sorted(str(p) for p in pathlib.Path('/tmp').glob('library-api-*'))
invalid = [['--module-prefix', ' '], ['--module-prefix', '界' * 171], ['--module-prefix', 'Init'] * 9]
for arguments in invalid:
    result = subprocess.run(command + arguments, capture_output=True, text=True)
    assert result.returncode == 2, result.stdout + result.stderr
    assert not result.stdout, result.stdout
    assert 'module prefix' in result.stderr, result.stderr
assert sorted(str(p) for p in pathlib.Path('/tmp').glob('library-api-*')) == before
print('module prefix bounds passed')`,
      ]);
      expect(result).toMatchObject({ status: 0, stdout: 'module prefix bounds passed\n', stderr: '' });
      expect(observed).toEqual([]);
    });

    it.skipIf(!fs.existsSync(formalizationLibraryLean))(
      'discovers and imports the same frozen TheoremOS library through real Lean',
      async () => {
        const f = fixture(),
          installed = compiledFormalizationLibrary(path.join(f.directory, 'installed-library'));
        fs.writeFileSync(path.join(installed.root, 'HOST_PRIVATE_CANARY'), 'unlisted installed directory content');
        const sandbox = await prepare(f, { library: installed.access });
        expect(sandbox.receipt.library).toEqual({
          root: '/opt/theoremos-library',
          catalogDigest: installed.access.digest,
          buildReceiptSha256: mathDigest(fs.readFileSync(path.join(installed.root, 'build-receipt.json'))),
        });
        fs.writeFileSync(path.join(installed.root, installed.modules[0].file), '-- replaced host bytes after snapshot');
        const result = await runCommand(
          sandbox,
          [
            '/usr/bin/python3',
            '-I',
            '-c',
            `import json, os, subprocess
root = '/opt/theoremos-library'
assert root + '/.lake/build/lib/lean' in os.environ['LEAN_PATH'].split(':')
assert not os.path.exists(root + '/HOST_PRIVATE_CANARY')
assert not os.path.exists(${JSON.stringify(installed.root)})
source = root + '/Submission/Library/TheoremOS/Environment/Base.lean'
assert 'def successor' in open(source).read()
for file in [source, root + '/.lake/build/lib/lean/Submission/Library/TheoremOS/Environment/Base.olean']:
    try:
        open(file, 'ab')
        raise AssertionError('writable library file')
    except OSError: pass
lookup = subprocess.run(['/usr/bin/python3', '-I', '/opt/formalization/library-api.py',
    '--name', 'TheoremOS.Environment.successor_zero', '--name', 'TheoremOS.Environment.Witness',
    '--name', 'Nat.add_zero', '--query', 'successor', '--module-prefix', 'Submission.Library.TheoremOS', '--limit', '4'],
    capture_output=True, text=True, timeout=90)
assert lookup.returncode == 0, lookup.stdout + lookup.stderr
packet = json.loads(lookup.stdout)
open('/tmp/Consumer.lean', 'w').write('import Submission.Library.TheoremOS.Environment.Laws\\nexample : TheoremOS.Environment.successor 0 = 1 := TheoremOS.Environment.successor_zero\\n')
consumer = subprocess.run(['/opt/lean/bin/lean', '/tmp/Consumer.lean'], capture_output=True, text=True)
assert consumer.returncode == 0, consumer.stdout + consumer.stderr
print(json.dumps(packet))`,
          ],
          '',
          95_000,
        );
        expect(result.status, result.stdout + result.stderr).toBe(0);
        const packet = JSON.parse(result.stdout);
        expect(packet.symbols[0]).toMatchObject({
          name: 'TheoremOS.Environment.successor_zero',
          exists: true,
          module: 'Submission.Library.TheoremOS.Environment.Laws',
          kind: 'theorem',
          fields: [],
        });
        expect(packet.symbols[0].type).toContain('TheoremOS.Environment.successor');
        expect(packet.symbols[1]).toMatchObject({
          name: 'TheoremOS.Environment.Witness',
          exists: true,
          structure: true,
          fields: [{ name: 'TheoremOS.Environment.Witness.value', type: expect.stringContaining('Nat') }],
        });
        expect(packet.symbols[2]).toMatchObject({ name: 'Nat.add_zero', exists: true });
        expect(packet.queries[0].names).toContain('TheoremOS.Environment.successor');
        expect(
          packet.queries[0].matches.every((match: { module: string }) =>
            match.module.startsWith('Submission.Library.TheoremOS.'),
          ),
        ).toBe(true);
        expect(observed).toEqual([]);
      },
      120_000,
    );

    it('leaves the dedicated library unavailable for older requests without a library binding', async () => {
      const f = fixture(),
        sandbox = await prepare(f);
      expect(sandbox.receipt).not.toHaveProperty('library');
      const result = await run(
        sandbox,
        `import os
assert not os.path.exists('/opt/theoremos-library')
assert 'theoremos-library' not in os.environ['LEAN_PATH']
assert 'import Submission.Library.' not in open('/opt/formalization/library-api.lean').read()
print('legacy environment preserved')`,
      );
      expect(result).toMatchObject({ status: 0, stdout: 'legacy environment preserved\n', stderr: '' });
    });

    it.skipIf(!fs.existsSync(formalizationLibraryLean))(
      'reports a changed installed library as a sandbox failure before opening a model relay',
      async () => {
        const f = fixture(),
          installed = compiledFormalizationLibrary(path.join(f.directory, 'installed-library'));
        fs.appendFileSync(
          path.join(installed.build, installed.modules[0].file.replace(/\.lean$/u, '.olean')),
          'changed',
        );
        await expect(prepare(f, { library: installed.access })).rejects.toThrow(
          'formalization_sandbox_library_unavailable',
        );
        expect(mocks.relay).not.toHaveBeenCalled();
      },
    );

    it('keeps library tools read-only and malicious names inert without exposing host data or leaving queries', async () => {
      const f = fixture(),
        secret = 'sk-library-api-synthetic-upstream';
      const sandbox = await prepare(f, {
        env: {
          PATH: '/usr/bin:/bin',
          THEOREMOS_PROVIDER_API_KEY: secret,
          HOST_PRIVATE_CANARY: 'HOST_ENVIRONMENT_CANARY',
        },
      });
      const names = [
        'Nat.add_zero"\nrun_cmd Lean.Core.liftIOCore <| IO.FS.writeFile "/workspace/LEAN_INJECTION" "executed"\n--',
        'Nat.add_zero; touch /workspace/SHELL_INJECTION',
      ];
      const hidden = [
        f.directory,
        sandbox.receipt.auditDirectory,
        secret,
        'HOST_CREDENTIAL_CANARY',
        'HOST_HISTORY_CANARY',
        'HOST_ENVIRONMENT_CANARY',
      ];
      const result = await runCommand(
        sandbox,
        [
          '/usr/bin/python3',
          '-I',
          '-c',
          `import hashlib, json, os, pathlib, subprocess
identities = {}
for kind, filename in [('script', 'library-api.py'), ('program', 'library-api.lean')]:
    file = pathlib.Path('/opt/formalization') / filename
    contents = file.read_bytes()
    identities[kind + 'Sha256'] = hashlib.sha256(contents).hexdigest()
    for hidden in ${JSON.stringify(hidden)}:
        assert hidden.encode() not in contents
    for operation in [lambda: file.chmod(0o600), lambda: file.open('ab'), lambda: file.unlink()]:
        try:
            operation()
            raise AssertionError('Library tool is writable: ' + filename)
        except OSError: pass
before_workspace = sorted(os.listdir('/workspace'))
before_temporary = sorted(str(p) for p in pathlib.Path('/tmp').glob('library-api-*'))
assert 'THEOREMOS_PROVIDER_API_KEY' not in os.environ
assert 'HOST_PRIVATE_CANARY' not in os.environ
names = ${JSON.stringify(names)}
arguments = ['/usr/bin/python3', '-I', '/opt/formalization/library-api.py']
for name in names:
    arguments.extend(['--name', name])
    arguments.extend(['--module-prefix', name])
arguments.extend(['--query', 'Nat.add_zero'])
lookup = subprocess.run(arguments, capture_output=True, text=True, timeout=90)
assert lookup.returncode == 0, lookup.stderr + lookup.stdout
assert not lookup.stderr, lookup.stderr
packet = json.loads(lookup.stdout)
assert packet['symbols'] == [{'name': name, 'exists': False} for name in names]
assert packet['queryModulePrefixes'] == names
assert packet['queries'] == [{'query': 'Nat.add_zero', 'totalMatches': 0, 'truncated': False, 'names': [], 'matches': []}]
assert not pathlib.Path('/workspace/LEAN_INJECTION').exists()
assert not pathlib.Path('/workspace/SHELL_INJECTION').exists()
assert sorted(os.listdir('/workspace')) == before_workspace
assert sorted(str(p) for p in pathlib.Path('/tmp').glob('library-api-*')) == before_temporary
print(json.dumps({'identities': identities, 'packet': packet}))`,
        ],
        '',
        95_000,
      );
      expect(result.status, result.stderr + result.stdout).toBe(0);
      expect(result.stderr).toBe('');
      const value = JSON.parse(result.stdout);
      expect(value.packet.symbols).toEqual(names.map(name => ({ name, exists: false })));
      expect(sandbox.receipt).toMatchObject({ libraryApi: value.identities });
      for (const text of hidden) expect(result.stdout + result.stderr).not.toContain(text);
      expect(fs.readdirSync(f.workspace).sort()).toEqual(protocolFiles.map(file => file.name).sort());
      expect(observed).toEqual([]);
    }, 100_000);

    it.each(nativeRoleCli ? ['Python', 'Rust'] : ['Python'])(
      'forwards only the role model route through %s with a fixed Host and disposable capability',
      async implementation => {
        if (implementation === 'Rust') useNativeRoleLauncher();
        const f = fixture(),
          sandbox = await prepare(f);
        if (implementation === 'Rust')
          expect(sandbox.args.slice(sandbox.args.indexOf('--') + 1, sandbox.args.indexOf('--') + 3)).toEqual([
            '/opt/formalization/role-launcher',
            '__role-launch',
          ]);
        const result = await run(
          sandbox,
          `import http.client, json, os
connection = http.client.HTTPConnection('127.0.0.1', 18888)
connection.request('POST', '/v1/responses', '{}', {'Host': 'fixture.invalid', 'Authorization': 'Bearer ' + os.environ['FORMALIZATION_RELAY_CAPABILITY'], 'Content-Type': 'application/json'})
response = connection.getresponse()
assert response.status == 200
assert json.loads(response.read()) == {'synthetic': 'no-model'}
connection.close()
connection = http.client.HTTPConnection('127.0.0.1', 18888)
connection.request('CONNECT', 'example.com:443')
assert connection.getresponse().status == 403
connection.close()
connection = http.client.HTTPConnection('127.0.0.1', 18888)
connection.request('POST', '/v1/unlisted', '{}')
assert connection.getresponse().status == 403
print('synthetic relay passed')`,
        );
        expect(result).toMatchObject({ status: 0, stdout: 'synthetic relay passed\n', stderr: '' });
        expect(observed).toEqual([{ host: 'formalization-relay.local', route: '/v1/responses', authorized: true }]);
        const config = parseToml(fs.readFileSync(path.join(sandbox.receipt.auditDirectory, 'config.toml'), 'utf8'));
        expect(config.model_catalog_json).toBe('/profile/models.json');
        expect(config.model_providers.sub2api).toMatchObject({
          base_url: 'http://127.0.0.1:18888/v1',
          env_key: 'FORMALIZATION_RELAY_CAPABILITY',
        });
        expect(config.model_providers.sub2api.auth).toBeUndefined();
        expect(Object.keys(sandbox.env).sort()).toEqual(['LANG', 'PATH']);
      },
    );

    it.skipIf(!nativeRoleCli)('forwards SIGTERM and the exit status of the Codex role', async () => {
      useNativeRoleLauncher();
      const sandbox = await prepare(fixture());
      const role = await run(
        sandbox,
        `import os, signal, sys
signal.signal(signal.SIGTERM, lambda *_: sys.exit(37))
os.kill(os.getppid(), signal.SIGTERM)
signal.pause()`,
      );
      expect(role).toMatchObject({ status: 37, stderr: '' });
      expect(observed).toEqual([]);
    });

    it('reports the sealed PID namespace through the launcher info descriptor', async () => {
      const sandbox = await prepare(fixture());
      expect(sandbox.infoDescriptor).toBe(3);
      const role = await run(sandbox, 'print("sealed")');
      expect(role).toMatchObject({ status: 0, stdout: 'sealed\n', stderr: '' });
      expect(JSON.parse(role.namespaceInfo)['child-pid']).toBeGreaterThan(1);
    });

    it('delivers the complete delayed HTTP response after the Python relay client half-closes', async () => {
      const result = await run(
        await prepare(fixture()),
        String.raw`import http.client, json, os, socket
with socket.create_connection(('127.0.0.1', 18888), timeout=3) as client:
    key = os.environ['FORMALIZATION_RELAY_CAPABILITY']
    client.sendall(('POST /v1/responses HTTP/1.1\r\nHost: fixture.invalid\r\nAuthorization: Bearer ' + key + '\r\nContent-Length: 2\r\nX-Fixture-Delayed-Response: yes\r\n\r\n{}').encode())
    client.shutdown(socket.SHUT_WR)
    response = http.client.HTTPResponse(client)
    response.begin()
    assert response.status == 200
    assert json.loads(response.read()) == {'synthetic': 'no-model'}
print('complete')`,
      );
      expect(result).toMatchObject({ status: 0, stdout: 'complete\n', stderr: '' });
      expect(observed).toEqual([{ host: 'formalization-relay.local', route: '/v1/responses', authorized: true }]);
    });

    it('sheds excess Python relay connections and expires an active header drip', async () => {
      const sandbox = await prepare(fixture());
      const result = await runCommand(
        sandbox,
        [
          '/usr/bin/python3',
          '-I',
          '-c',
          String.raw`import http.client, os, socket, time
def connect():
    client = socket.create_connection(('127.0.0.1', 18888), timeout=2)
    client.sendall(b'P')
    return client
started = time.monotonic()
clients = [connect() for i in range(16)]
def assert_closed(client):
    try: assert client.recv(1) == b''
    except ConnectionResetError: pass
with connect() as excess: assert_closed(excess)
while time.monotonic() - started < 9:
    time.sleep(0.5)
    for client in clients: client.sendall(b'X')
for client in clients:
    assert_closed(client)
    client.close()
connection = http.client.HTTPConnection('127.0.0.1', 18888, timeout=2)
connection.request('POST', '/v1/responses', '{}', {'Authorization': 'Bearer ' + os.environ['FORMALIZATION_RELAY_CAPABILITY']})
assert connection.getresponse().status == 200
connection.close()
print('connections bounded')`,
        ],
        '',
        15_000,
      );
      expect(result).toMatchObject({ status: 0, stdout: 'connections bounded\n', stderr: '' });
      expect(observed).toHaveLength(1);
    }, 20_000);

    it('isolates HTTPS BYOK roles without exposing the upstream key, host profile or a Sub2API model catalog', async () => {
      const relay = mocks.relay.getMockImplementation()!;
      mocks.relay.mockImplementation(async input => ({
        ...(await relay(input)),
        receipt: { providerId: 'web_provider' },
      }));
      const secret = 'sk-upstream-https-fixture',
        f = fixture();
      const requestGate = vi.fn(() => ({ allowed: false, reason: 'math_total_token_limit' })),
        onUsageIncomplete = vi.fn();
      const sandbox = await prepare(f, {
        model: 'custom-reasoner',
        effort: 'high',
        requestGate,
        onUsageIncomplete,
        env: {
          PATH: '/usr/bin:/bin',
          THEOREMOS_PROVIDER_API_KEY: secret,
          SUB2API_WESTLAKE_API_KEY: 'other-upstream-fixture',
        },
      });
      expect(mocks.relay.mock.calls[0][0]).toMatchObject({
        profile: f.profile,
        model: 'custom-reasoner',
        effort: 'high',
        requestGate,
        onUsageIncomplete,
        env: { THEOREMOS_PROVIDER_API_KEY: secret },
      });
      const config = parseToml(fs.readFileSync(path.join(sandbox.receipt.auditDirectory, 'config.toml'), 'utf8'));
      expect(config).toMatchObject({
        model: 'custom-reasoner',
        model_provider: 'web_provider',
        model_reasoning_effort: 'high',
        model_providers: {
          web_provider: { base_url: 'http://127.0.0.1:18888/v1', env_key: 'FORMALIZATION_RELAY_CAPABILITY' },
        },
      });
      expect(config.model_catalog_json).toBeUndefined();
      expect(sandbox.modelCatalog).toBeUndefined();
      expect(sandbox.receipt).toMatchObject({
        providerId: 'web_provider',
        credentials: 'host-only',
        network: 'role-model-relay-only',
        canary: 'passed',
      });
      expect(JSON.stringify({ config, args: sandbox.args, env: sandbox.env, receipt: sandbox.receipt })).not.toMatch(
        /sk-upstream-https-fixture|other-upstream-fixture/,
      );
      const result = await run(
        sandbox,
        `import http.client, json, os
assert 'THEOREMOS_PROVIDER_API_KEY' not in os.environ
assert 'SUB2API_WESTLAKE_API_KEY' not in os.environ
assert not os.path.exists(${JSON.stringify(f.profile)})
assert not os.path.exists('/profile/auth.json')
connection = http.client.HTTPConnection('127.0.0.1', 18888)
connection.request('POST', '/v1/responses', '{}', {'Authorization': 'Bearer ' + os.environ['FORMALIZATION_RELAY_CAPABILITY']})
assert connection.getresponse().status == 200
print('HTTPS provider role isolated')`,
      );
      expect(result).toMatchObject({ status: 0, stdout: 'HTTPS provider role isolated\n', stderr: '' });
      expect(observed).toEqual([{ host: 'formalization-relay.local', route: '/v1/responses', authorized: true }]);
    });

    it('cannot reach a host loopback listener while the role relay remains available', async () => {
      const host = createServer((_request, response) => response.end('HOST_SERVICE_CANARY'));
      await new Promise<void>((resolve, reject) => {
        host.once('error', reject);
        host.listen(0, '127.0.0.1', resolve);
      });
      try {
        const port = (host.address() as { port: number }).port,
          sandbox = await prepare(fixture());
        const result = await run(
          sandbox,
          `import socket
try:
    socket.create_connection(('127.0.0.1', ${port}), timeout=0.2).close()
    raise AssertionError('host loopback reachable')
except OSError: pass
print('host loopback blocked')`,
        );
        expect(result).toMatchObject({ status: 0, stdout: 'host loopback blocked\n', stderr: '' });
      } finally {
        await new Promise<void>((resolve, reject) => {
          host.close(error => (error ? reject(error) : resolve()));
          host.closeAllConnections();
        });
      }
    });

    it('keeps concurrent role ports, profiles and audits separate', async () => {
      const first = await prepare(fixture()),
        second = await prepare(fixture());
      expect(first.receipt.auditDirectory).not.toBe(second.receipt.auditDirectory);
      const responses = await Promise.all(
        [first, second].map((sandbox, index) =>
          run(
            sandbox,
            `import http.client, json, os
assert not os.path.exists(${JSON.stringify(first.receipt.auditDirectory)})
assert not os.path.exists(${JSON.stringify(second.receipt.auditDirectory)})
connection = http.client.HTTPConnection('127.0.0.1', 18888)
connection.request('POST', '/v1/responses', '{}', {'Authorization': 'Bearer ' + os.environ['FORMALIZATION_RELAY_CAPABILITY']})
assert connection.getresponse().status == 200
open('/profile/role.json', 'w').write('${index}')
print('separate')`,
          ),
        ),
      );
      expect(responses.map(result => result.status)).toEqual([0, 0]);
      expect(observed).toHaveLength(2);
      expect(observed.every(request => request.authorized)).toBe(true);
      expect(fs.readFileSync(path.join(first.receipt.auditDirectory, 'role.json'), 'utf8')).toBe('0');
      expect(fs.readFileSync(path.join(second.receipt.auditDirectory, 'role.json'), 'utf8')).toBe('1');
    });

    it('keeps a source-only Mathlib planner isolated without preparing or exposing packages', async () => {
      const f = fixture(),
        raw = path.join(f.directory, 'unfiltered-cache');
      fs.mkdirSync(raw);
      fs.writeFileSync(path.join(raw, 'Mathlib.lean'), 'PRIVATE_PACKAGE_CANARY');
      const config = getLeanTaskEnvironment('mathlib');
      const sandbox = await prepare(f, {
        environment: 'mathlib',
        packages: 'none',
        env: {
          PATH: '/usr/bin:/bin',
          DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS: raw,
          [MATH_PROOF_ENVIRONMENT_ENV]: 'host-only-descriptor',
        },
      });
      expect(sandbox.receipt).toMatchObject({
        toolchain: config.toolchain,
        environmentDigest: config.dependencyDigest,
        packages: { kind: 'none' },
        canary: 'passed',
      });
      expect(sandbox.inheritedFds).toBeUndefined();
      expect(sandbox.args).not.toContain('--ro-bind-fd');
      for (const mock of [mocks.cache, mocks.resolve, mocks.prepare, mocks.lease]) expect(mock).not.toHaveBeenCalled();
      const result = await run(
        sandbox,
        `import os
assert not os.path.exists('/opt/lean-packages')
assert not os.path.exists(${JSON.stringify(raw)})
assert os.environ['LEAN_PATH'] == '/opt/lean/lib/lean'
assert 'MATHLIB_ROOT' not in os.environ
assert 'DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT' not in os.environ
print('source-only planner isolated')`,
      );
      expect(result).toMatchObject({ status: 0, stdout: 'source-only planner isolated\n', stderr: '' });
      expect(observed).toEqual([]);
    });

    for (const { environment, contents } of [
      { environment: 'mathlib' },
      { environment: 'mathlib-4.8' },
      { environment: 'mathlib', contents: 'sources' },
    ] as const) {
      it.skipIf(environment === 'mathlib-4.8' && !legacyElanRoot)(
        `attaches only sealed ${environment} ${contents ?? 'complete'} dependencies and holds their lease until close`,
        async () => {
          const f = fixture(),
            sealed = path.join(f.directory, 'synthetic-sealed-packages'),
            raw = path.join(f.directory, 'unfiltered-cache');
          fs.mkdirSync(sealed);
          fs.mkdirSync(raw);
          fs.writeFileSync(path.join(raw, 'gold.lean'), 'UNFILTERED_GOLD_CANARY');
          const config = getLeanTaskEnvironment(environment),
            libraryDirectory = config.packageLibraryDirectory ?? '.lake/build/lib/lean';
          const names = JSON.parse(config.files['lake-manifest.json']).packages.map(
            (item: { name: string }) => item.name,
          );
          for (const name of names)
            fs.mkdirSync(path.join(sealed, name, contents ? '' : libraryDirectory), { recursive: true });
          fs.writeFileSync(
            path.join(sealed, 'mathlib', 'Synthetic.lean'),
            '-- synthetic dependency mapping fixture only',
          );
          const release = vi.fn(async () => {}),
            dispose = vi.fn(async () => {}),
            verify = vi.fn();
          mocks.cache.mockReturnValue(raw);
          mocks.prepare.mockResolvedValue({ environmentValue: 'synthetic-sealed-descriptor', dispose });
          mocks.resolve.mockImplementation((_project, env) =>
            env[MATH_PROOF_ENVIRONMENT_ENV] === 'synthetic-sealed-descriptor'
              ? { packagesRoot: sealed, identity: 'a'.repeat(64), contents: contents ?? 'complete', verify }
              : undefined,
          );
          mocks.lease.mockResolvedValue({ packagesRoot: sealed, release });
          const sandbox = await prepare(f, {
            environment,
            ...(contents ? { packages: contents } : {}),
            ...(environment === 'mathlib-4.8' ? { env: { PATH: '/usr/bin:/bin', ELAN_HOME: legacyElanRoot } } : {}),
          });
          expect(mocks.prepare.mock.calls[0]![2]).not.toHaveProperty('deadlineAt');
          expect(mocks.prepare.mock.calls[0]![2].contents).toBe(contents);
          expect(mocks.resolve.mock.calls.every(call => call[2] === contents)).toBe(true);
          expect(mocks.lease.mock.calls[0]![4]).toBe(contents);
          expect(sandbox.receipt.toolchain).toBe(config.toolchain);
          expect(sandbox.receipt.environmentDigest).toBe(config.dependencyDigest);
          expect(sandbox.receipt.packages).toEqual({
            kind: 'sealed',
            root: '/opt/lean-packages',
            identity: 'a'.repeat(64),
            ...(contents ? { contents } : {}),
          });
          expect(sandbox.inheritedFds).toHaveLength(1);
          expect(sandbox.infoDescriptor).toBe(4);
          expect(sandbox.args).toContain('--ro-bind-fd');
          expect(sandbox.args).not.toContain(raw);
          expect(release).not.toHaveBeenCalled();
          const result = await run(
            sandbox,
            `import os
assert '/opt/lean-packages/mathlib/${libraryDirectory}' in os.environ['LEAN_PATH'].split(':')
assert open('/opt/lean-packages/mathlib/Synthetic.lean').read().startswith('-- synthetic')
assert os.path.exists('/opt/lean-packages/mathlib/.lake/build') == ${contents ? 'False' : 'True'}
assert not os.path.exists('/opt/lean-packages/gold.lean')
try:
    open('/opt/lean-packages/mathlib/Synthetic.lean', 'a').write('changed')
    raise AssertionError('writable packages')
except OSError: pass
print('sealed fixture passed')`,
          );
          expect(result).toMatchObject({ status: 0, stdout: 'sealed fixture passed\n', stderr: '' });
          await sandbox.close();
          expect(release).toHaveBeenCalledOnce();
          expect(dispose).toHaveBeenCalledOnce();
        },
      );
    }

    it.skipIf(!legacyElanRoot || !legacyPackages)(
      'elaborates source-era names and notation in a real sealed Mathlib 4.8 mount offline',
      async () => {
        const f = fixture();
        const proofEnvironment = await vi.importActual<typeof import('../src/math/mathProofEnvironment')>(
          '../src/math/mathProofEnvironment',
        );
        const verifier = await vi.importActual<typeof import('../src/math/verifier')>('../src/math/verifier');
        mocks.resolve.mockImplementation(proofEnvironment.resolveMathProofEnvironment);
        mocks.lease.mockImplementation(proofEnvironment.acquireMathProofEnvironmentLease);
        mocks.cache.mockImplementation(verifier.resolveMathematicsLakePackagesCache);
        mocks.prepare.mockImplementation((project, packages, options) =>
          proofEnvironment.prepareMathProofEnvironment(project, packages, {
            ...options,
            cacheRoot: path.join(f.directory, 'sealed-cache'),
          }),
        );
        const sandbox = await prepare(f, {
          environment: 'mathlib-4.8',
          env: {
            PATH: process.env.PATH ?? '/usr/bin:/bin',
            ELAN_HOME: legacyElanRoot,
            DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS: legacyPackages,
          },
        });
        const source =
          'import Mathlib\nopen scoped BigOperators\n#check @QuotientMap\n' +
          '#check isConnected_iff_connectedSpace\n#check fun (s : Finset ℕ) => ∏ x in s, x\n';
        const result = await runCommand(
          sandbox,
          [
            '/usr/bin/python3',
            '-I',
            '-c',
            `import os, subprocess
assert '/opt/lean-packages/mathlib/.lake/build/lib' in os.environ['LEAN_PATH'].split(':')
assert os.path.isfile('/opt/lean-packages/mathlib/.lake/build/lib/Mathlib.olean')
assert not os.path.exists(${JSON.stringify(legacyPackages)})
open('/tmp/Legacy.lean', 'w').write(${JSON.stringify(source)})
result = subprocess.run(['/opt/lean/bin/lean', '/tmp/Legacy.lean'], text=True, capture_output=True)
print(result.stdout, end='')
print(result.stderr, end='')
raise SystemExit(result.returncode)`,
          ],
          '',
          30_000,
        );
        expect(result.status, result.stderr + result.stdout).toBe(0);
        expect(result.stdout).toContain('QuotientMap');
        expect(result.stdout).toContain('isConnected_iff_connectedSpace');
        expect(sandbox.receipt).toMatchObject({
          toolchain: 'leanprover/lean4:v4.8.0',
          environmentDigest: getLeanTaskEnvironment('mathlib-4.8').dependencyDigest,
          packages: { kind: 'sealed', root: '/opt/lean-packages' },
          canary: 'passed',
        });
        expect(observed).toEqual([]);
      },
      180_000,
    );

    it.each(
      protocolFiles.flatMap(file => ['missing', 'symlink', 'hardlink', 'oversized'].map(kind => ({ ...file, kind }))),
    )('fails closed before opening a relay for $kind $name', async ({ name, maxBytes, kind }) => {
      const f = fixture(),
        file = path.join(f.workspace, name);
      fs.unlinkSync(file);
      if (kind === 'symlink') fs.symlinkSync(path.join(f.directory, 'gold.lean'), file);
      if (kind === 'hardlink') fs.linkSync(path.join(f.directory, 'gold.lean'), file);
      if (kind === 'oversized') fs.writeFileSync(file, Buffer.alloc(maxBytes + 1));
      await expect(prepare(f)).rejects.toThrow();
      expect(mocks.relay).not.toHaveBeenCalled();
      expect(mocks.prepare).not.toHaveBeenCalled();
    });

    it('fails closed before opening a relay for unsupported executable launchers', async () => {
      const valid = fixture(),
        shell = path.join(valid.directory, 'codex');
      fs.writeFileSync(shell, '#!/bin/sh\nexit 0\n', { mode: 0o700 });
      await expect(prepare(valid, { executable: shell })).rejects.toThrow(
        'formalization_sandbox_native_executable_required',
      );
      expect(mocks.relay).not.toHaveBeenCalled();
    });

    it('honors a pre-aborted owner and never starts an unisolated fallback', async () => {
      const controller = new AbortController();
      controller.abort();
      await expect(prepare(fixture(), { signal: controller.signal })).rejects.toThrow();
      expect(mocks.relay).not.toHaveBeenCalled();
    });

    it('closes the relay and removes preparation state when the isolated compiler canary fails', async () => {
      const f = fixture(),
        wrongToolchain = path.join(f.directory, 'wrong-native-toolchain');
      fs.mkdirSync(path.join(wrongToolchain, 'bin'), { recursive: true });
      fs.mkdirSync(path.join(wrongToolchain, 'lib', 'lean'), { recursive: true });
      for (const name of ['lean', 'lake']) fs.copyFileSync(nativePython, path.join(wrongToolchain, 'bin', name));
      await expect(prepare(f, { env: { PATH: '/usr/bin:/bin', ELAN_HOME: wrongToolchain } })).rejects.toThrow(
        'formalization_sandbox_canary_failed',
      );
      expect(mocks.relay).toHaveBeenCalledOnce();
      const temporary = path.dirname(mocks.relay.mock.calls[0]![0].socketPath);
      expect(fs.existsSync(temporary)).toBe(false);
      expect(observed).toEqual([]);
    });

    it.skipIf(!installedCodex)(
      'resolves the installed Node launcher and starts only native Codex --version offline',
      async () => {
        const sandbox = await prepare(fixture(), { executable: installedCodex });
        const result = await runCommand(sandbox, ['/opt/codex/bin/codex', '--version']);
        expect(result.status).toBe(0);
        expect(result.stdout).toMatch(/^codex-cli /u);
        expect(observed).toEqual([]);
      },
    );
  },
);
