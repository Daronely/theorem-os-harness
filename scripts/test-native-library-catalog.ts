// Both tools publish to the same fresh fixture path so receipts and frozen bytes can be compared.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createHash } from 'node:crypto';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { readLibraryCatalog, writeLibraryCatalog, type LibrarySelection } from '../src/solver/libraryCatalog';
import { readLibraryPack } from '../src/math/libraryPacks';
const repo = fileURLToPath(new URL('..', import.meta.url));
const binary = process.env.THEOREMOS_TEST_CLI ?? path.join(repo, 'target/release/theorem-os');
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-library-catalog-')));
const source = path.join(tmp, 'statement.lean'),
  task = path.join(tmp, 'task.md'),
  pack = path.join(tmp, 'input.json'),
  release = path.join(tmp, 'release');
const catalog = path.join(release, 'catalog.json'),
  output = path.join(tmp, 'selected.json'),
  lock = output + '.lock.json';
const origin = { kind: 'upstream' as const, repository: 'fixture', commit: 'a'.repeat(40), file: 'Fixture.lean' };
const module = (file: string, source: string) => ({ file: 'Submission/Library/' + file + '.lean', source, origin });
const modules = [
  module('Base', 'namespace B\nstructure T where\n  n : Nat\nend B\n'),
  module(
    'Algebra/Obtain',
    'import Submission.Library.Base\nnamespace Algebra\nprivate lemma internal_helper : True := True.intro\ntheorem obtain (x : Nat) : x + 0 = x := by rfl\nend Algebra',
  ),
  module(
    'Auto/One',
    'module\n/-! # TheoremOS auto-library module `One`\nA reusable identity for integers.\n-/\nprivate def internal := 3\npublic section\nnamespace Extra\npublic protected theorem one : (1 : Nat) = 1 := rfl\nend Extra\nend\n',
  ),
  module('Alpha', 'namespace Z\ninductive State where\n  | empty\ndef alpha (x: Nat := 0) : Nat := x\nend Z'),
];
const build = [
  'build',
  '--pack',
  pack,
  '--id',
  'offline/library',
  '--revision',
  'v1',
  '--environment',
  'standard',
  '--output',
  release,
];
let count = 0;
function launch(native: boolean, args: string[]) {
  return spawnSync(
    native ? binary : process.execPath,
    [...(native ? ['library-catalog'] : [path.join(repo, 'scripts/mathematics/libraryCatalog.ts')]), ...args],
    { encoding: 'utf8', timeout: 30000, maxBuffer: 8 * 1024 * 1024 },
  );
}
function compare(args: string[], options: { prepare?: () => void; files?: () => string[]; error?: string } = {}) {
  const values = [false, true].map(native => {
    options.prepare?.();
    const result = launch(native, args);
    assert.ifError(result.error);
    assert.equal(result.status, options.error ? 1 : 0, result.stderr);
    if (options.error) assert.ok(result.stderr.includes(options.error), result.stderr);
    return {
      stdout: args[0] === 'search' ? result.stdout : undefined,
      packet: result.stdout ? JSON.parse(result.stdout) : undefined,
      files: options.files?.().map(file => ({
        file,
        digest: createHash('sha256').update(fs.readFileSync(file)).digest('hex'),
        mode: fs.statSync(file).mode & 0o777,
      })),
    };
  });
  assert.deepEqual(values[1], values[0], args.join(' '));
  count++;
  return values[1]!.packet;
}
try {
  fs.writeFileSync(pack, JSON.stringify({ schema: 'theorem-os.library-pack.v1', modules }));
  const built = compare(build, {
    prepare: () => fs.rmSync(release, { recursive: true, force: true }),
    files: () => [
      catalog,
      ...fs
        .readdirSync(path.join(release, 'objects'))
        .sort()
        .map(f => path.join(release, 'objects', f)),
    ],
  });
  const original = readLibraryCatalog(catalog, built.digest);
  assert.equal(original.moduleCount, 4);
  compare(build, { error: 'math_library_catalog_destination_exists' });
  const pinned = ['--catalog', catalog, '--sha256', built.digest];
  compare(['inspect', ...pinned]);
  compare(['inspect', '--catalog', catalog, '--sha256', '0'.repeat(64)], { error: 'math_library_catalog_changed' });
  for (const args of [
    ['--query', 'Algebra.obtain'],
    ['--query', 'integer identity'],
    ['--goal', '∀ x : Nat, x + 0 = x'],
    ['--query', 'B.T'],
    ['--query', 'unrelated'],
  ])
    compare(['search', ...pinned, ...args]);
  compare(['search', ...pinned], { error: 'math_knowledge_invalid_query' });
  // The JS API slices in UTF-16 code units; a split astral character must survive JSON output.
  const previewCatalog = path.join(tmp, 'preview-catalog.json');
  const preview = JSON.parse(fs.readFileSync(catalog, 'utf8')) as {
    modules: { entries: { name: string; type: string; description: string }[] }[];
  };
  const entry = preview.modules.flatMap(m => m.entries).find(e => e.name === 'Algebra.obtain')!;
  entry.type = 'x'.repeat(799) + '🧮';
  entry.description = 'y'.repeat(499) + '🧮';
  fs.writeFileSync(previewCatalog, JSON.stringify(preview));
  const clipped = compare(['search', '--catalog', previewCatalog, '--query', entry.name]).hits[0];
  assert.equal(clipped.typePreview, entry.type.slice(0, 800));
  assert.equal(clipped.description, entry.description.slice(0, 500));
  const select = (statement: string, prompt: string, expected?: string) => {
    fs.writeFileSync(source, statement);
    fs.writeFileSync(task, prompt);
    return compare(['select', ...pinned, '--source', source, '--task', task, '--output', output], {
      prepare: () => {
        fs.rmSync(output, { force: true });
        fs.rmSync(lock, { force: true });
      },
      files: expected ? undefined : () => [output, lock],
      error: expected,
    });
  };
  select('import Submission.Library.Algebra.Obtain\n', '');
  assert.equal(readLibraryPack(output).modules.length, 2);
  select('theorem target (x : Nat): x + 0 = x := by sorry', 'Try Extra.one and Z.State');
  select('', 'B.T');
  select('namespace B\nstructure T where\n  n : Nat\nend B', 'B.T', 'No matching');
  select(
    'import Submission.Library.Base\nnamespace B\nstructure T where\n  n : Nat\nend B',
    '',
    'math_library_catalog_declaration_conflict',
  );
  select('import Submission.Library.Absent', '', 'math_library_catalog_module_missing');
  const baseObject = path.join(
    release,
    'objects',
    createHash('sha256').update(modules[0]!.source).digest('hex') + '.lean',
  );
  fs.unlinkSync(baseObject);
  fs.writeFileSync(baseObject, 'changed');
  compare(['search', ...pinned, '--query', 'Algebra.obtain']);
  select('import Submission.Library.Algebra.Obtain', '', 'math_library_catalog_source_changed');
  for (const [incorrect, code] of [
    [[module('Unsafe', 'theorem bad : True := by sorry')], 'math_library_pack_forbidden_token'],
    [[module('Unsafe', 'import Submission.Private\n')], 'math_library_pack_import_outside_pack'],
    [[module('Unsafe', 'import Submission.Library.Unsafe\n')], 'math_library_pack_import_cycle'],
    [[module('Tests', 'def x := 1')], 'math_library_pack_path_invalid'],
  ] as const) {
    fs.writeFileSync(pack, JSON.stringify({ schema: 'theorem-os.library-pack.v1', modules: incorrect }));
    compare(build, { error: code });
  }
  // A resumed task can pin older bytes and have imports outside the current catalog.
  const host = {
    exports: {} as {
      writeLibraryRelease: typeof writeLibraryCatalog;
      openLibraryRelease: (
        file: string,
        text: string,
        digest: string,
      ) => {
        select: ReturnType<typeof readLibraryCatalog>['select'];
        materialize: (
          selection: LibrarySelection,
        ) => ReturnType<ReturnType<typeof readLibraryCatalog>['materialize']> | null;
      };
    },
  };
  process.dlopen(
    host,
    process.env.THEOREMOS_TEST_PROCESS_ADDON ?? path.join(repo, 'target/release/libtheoremos_process.so'),
  );
  const retained = {
    schema: 'theorem-os.library-pack.v1' as const,
    modules: [module('Base', 'namespace B\nstructure Retained where\n  n : Nat\nend B\n')],
  };
  const options = {
    id: 'offline/resumed',
    revision: 'v1',
    environment: 'standard' as const,
    packs: [{ schema: 'theorem-os.library-pack.v1' as const, modules }],
    retainedPack: retained,
  };
  fs.rmSync(release, { recursive: true, force: true });
  const published = writeLibraryCatalog(release, options);
  fs.rmSync(release, { recursive: true, force: true });
  assert.deepEqual(host.exports.writeLibraryRelease(release, options), published);
  count++;
  const legacy = readLibraryCatalog(catalog, published.digest),
    held = host.exports.openLibraryRelease(catalog, fs.readFileSync(catalog, 'utf8'), published.digest);
  const retainedOnly = 'Submission/Library/LegacyOnly.lean',
    retainedSources = { [retainedOnly]: 'namespace Cached\ntheorem ok : True := trivial\nend Cached' };
  const oldState = {
    source: 'import Submission.Library.LegacyOnly\n',
    task: 'B.Retained',
    environmentDigest: legacy.identity.environmentDigest,
    retainedSources,
  };
  for (const input of [
    oldState,
    { ...oldState, automatic: false },
    { ...oldState, requiredFiles: [retainedOnly, modules[1]!.file], automatic: false },
    { ...oldState, rootLimit: 1, task: 'Extra.one and Algebra.obtain' },
    { ...oldState, source: '', task: '', automatic: false },
  ]) {
    const selected = legacy.select(input);
    assert.deepEqual(held.select(input), selected);
    assert.deepEqual(held.materialize(selected) ?? undefined, legacy.materialize(selected));
    count++;
  }
  for (const [input, code] of [
    [{ ...oldState, rootLimit: 33 }, 'math_library_catalog_root_limit'],
    [{ ...oldState, environmentDigest: 'wrong' }, 'math_library_catalog_environment_changed'],
    [
      {
        ...oldState,
        requiredFiles: [modules[1]!.file],
        retainedSources: { [retainedOnly]: retained.modules[0]!.source },
      },
      'math_library_catalog_declaration_conflict',
    ],
    [
      {
        ...oldState,
        requiredFiles: [modules[1]!.file],
        retainedSources: { [retainedOnly]: '-'.repeat(16 * 1024 * 1024) },
      },
      'math_library_catalog_installation_budget',
    ],
  ] as const) {
    for (const library of [legacy, held]) assert.throws(() => library.select(input), new RegExp(code));
    count++;
  }
  const shipped = path.join(repo, 'resources/theorem-os-library/release');
  const shippedText = fs.readFileSync(path.join(shipped, 'catalog.json'), 'utf8');
  const snapshot = JSON.parse(shippedText) as {
    id: string;
    revision: string;
    environment: string;
    modules: { file: string; origin: unknown; sha256: string }[];
  };
  fs.writeFileSync(
    pack,
    JSON.stringify({
      schema: 'theorem-os.library-pack.v1',
      modules: snapshot.modules.map(({ file, origin, sha256 }) => ({
        file,
        origin,
        source: fs.readFileSync(path.join(shipped, 'objects', sha256 + '.lean'), 'utf8'),
      })),
    }),
  );
  const rebuilt = compare(
    [
      'build',
      '--pack',
      pack,
      '--id',
      snapshot.id,
      '--revision',
      snapshot.revision,
      '--environment',
      snapshot.environment,
      '--output',
      release,
    ],
    {
      prepare: () => fs.rmSync(release, { recursive: true, force: true }),
      files: () => [catalog, ...snapshot.modules.map(m => path.join(release, 'objects', m.sha256 + '.lean'))],
    },
  );
  assert.equal(rebuilt.digest, createHash('sha256').update(shippedText).digest('hex'), 'shipped catalog digest');
  pinned[3] = rebuilt.digest;
  for (const query of ['有限凸组合', 'finite sums', 'TheoremOS.Analysis.FiniteConvexity.normalized_sum_mem'])
    compare(['search', ...pinned, '--query', query]);
  compare(['search', ...pinned, '--goal', '∀ (n : ℕ), 0 ≤ n']);
  select('import Submission.Library.TheoremOS.Algebra.FiniteSums', 'finite sums and convexity');
  select('', 'TheoremOS.Analysis.FiniteConvexity.normalized_sum_mem');
  console.log(`Native library catalog passed ${count} cross-runtime cases`);
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
