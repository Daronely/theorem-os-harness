import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { canonicalLibraryJson } from '../../src/math/libraryRelease';
import { mathDigest } from '../../src/math/mathRuntimeIo';
import { getLeanTaskEnvironment } from '../../src/math/leanTaskEnvironment';
import type { LibraryHostConfig } from '../../src/math/libraryHostConfig';

/** Synthetic serialization fixture, never release or kernel evidence. */
export function writeLibraryHostFixture(
  root: string,
  tasks: LibraryHostConfig['tasks'],
  largeModule = false,
  environmentId: 'openai-math' | 'mathlib' = 'openai-math',
) {
  const source = fileURLToPath(new URL('../fixtures/library-release/', import.meta.url));
  const releaseDirectory = path.join(root, 'release');
  fs.mkdirSync(releaseDirectory, { recursive: true });
  const sourceLakeManifest = path.join(root, 'lake-manifest.json');
  const environment = getLeanTaskEnvironment(environmentId);
  fs.writeFileSync(sourceLakeManifest, environment.files['lake-manifest.json']!);
  const lockDigest = mathDigest(fs.readFileSync(sourceLakeManifest));
  const releaseEnvironment = {
    lake_manifest_sha256: lockDigest,
    mathlib: environment.mathlibRevision,
    toolchain: environment.toolchain,
  };
  const encode = (value: unknown) => canonicalLibraryJson(value) + '\n';
  for (const name of [
    'pack.json',
    'library.json',
    'verification.json',
    'declaration-metadata.jsonl',
    'search-index-manifest.json',
  ]) {
    let bytes = fs.readFileSync(path.join(source, name));
    if (['library.json', 'verification.json', 'search-index-manifest.json'].includes(name)) {
      const data = JSON.parse(bytes.toString());
      data.environment = releaseEnvironment;
      if (name === 'library.json') {
        data.toolchain = environment.toolchain;
        data.mathlib = environment.mathlibRevision;
      }
      if (name === 'verification.json') data.replay.coverage.environment = releaseEnvironment;
      bytes = Buffer.from(encode(data));
    }
    fs.writeFileSync(path.join(releaseDirectory, name), bytes);
  }
  const metadataPath = path.join(releaseDirectory, 'declaration-metadata.jsonl');
  if (largeModule || environmentId === 'mathlib') {
    const read = (name: string) => JSON.parse(fs.readFileSync(path.join(releaseDirectory, name), 'utf8'));
    const write = (name: string, value: unknown) => fs.writeFileSync(path.join(releaseDirectory, name), encode(value));
    const pack = read('pack.json'),
      library = read('library.json'),
      verification = read('verification.json');
    const manifest = read('search-index-manifest.json');
    const coverage = verification.replay.coverage;
    const changed = new Map<string, string>();
    for (const record of library.modules) {
      if (record.imports.length !== 1 || record.imports[0] !== 'Mathlib') continue;
      const module = pack.modules.find((item: { file: string }) => item.file === record.file);
      // The two leaves have no rewritten imports, so original and installed bytes match.
      if (environmentId === 'mathlib') {
        const leaf = 'Mathlib.Tactic.Linter.DirectoryDependency';
        module.source = module.source.replace('import Mathlib\n', `import ${leaf}\n`);
        record.imports = [leaf];
      }
      if (largeModule && record.source_file === 'TheoremOS/Fixture/E.lean') {
        module.source += '\n-- ' + 'x'.repeat(2 * 1024 * 1024) + '\n';
      }
      record.sha256 = record.source_sha256 = mathDigest(module.source);
      const sourceName = record.source_file.slice(0, -5).replaceAll('/', '.');
      coverage.modules.find((item: { module: string }) => item.module === sourceName).source_sha256 =
        record.source_sha256;
      changed.set(sourceName, record.source_sha256);
    }
    coverage.module_set_sha256 = mathDigest(canonicalLibraryJson(coverage.modules));
    manifest.module_set.sha256 = mathDigest(
      canonicalLibraryJson(
        library.modules.map(({ file, module, sha256 }: { file: string; module: string; sha256: string }) => ({
          file,
          module,
          sha256,
        })),
      ),
    );
    const rows = fs
      .readFileSync(metadataPath, 'utf8')
      .trimEnd()
      .split('\n')
      .map(line => {
        const item = JSON.parse(line);
        if (changed.has(item.source.module)) item.source.sha256 = changed.get(item.source.module);
        return encode(item);
      });
    fs.writeFileSync(metadataPath, rows.join(''));
    write('pack.json', pack);
    write('library.json', library);
    write('verification.json', verification);
    write('search-index-manifest.json', manifest);
  }
  const verificationDigest = mathDigest(fs.readFileSync(path.join(releaseDirectory, 'verification.json')));
  const declarations = fs
    .readFileSync(metadataPath, 'utf8')
    .trimEnd()
    .split('\n')
    .map(line => {
      const item = JSON.parse(line);
      for (const ref of item.verification_refs) ref.sha256 = verificationDigest;
      return encode(item);
    });
  fs.writeFileSync(metadataPath, declarations.join(''));
  const manifestPath = path.join(releaseDirectory, 'search-index-manifest.json');
  const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
  for (const name of Object.keys(manifest.artifacts)) {
    const bytes = fs.readFileSync(path.join(releaseDirectory, name));
    manifest.artifacts[name] = { bytes: bytes.length, sha256: mathDigest(bytes) };
  }
  fs.writeFileSync(manifestPath, encode(manifest));
  const config: LibraryHostConfig = {
    schema: 'theorem-os.library-host-config.v1',
    releaseDirectory,
    sourceLakeManifest,
    manifestSha256: mathDigest(fs.readFileSync(manifestPath)),
    tasks,
  };
  const configPath = path.join(root, 'host-config.json');
  fs.writeFileSync(configPath, encode(config));
  return { config, configPath, environment };
}
