import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { assertMathCanonicalPath, isMathPathWithin } from './paths';
import { mathFileIdentity, readMathJson } from './mathRuntimeIo';

const hash = z.string().regex(/^[a-f0-9]{64}$/u);
const fileSchema = z.object({ path: z.string(), bytes: z.number().int().nonnegative(), sha256: hash }).strict();
type MathBuildFile = z.infer<typeof fileSchema>;
const sourceSchema = z
  .object({
    root: z.string(),
    commit: z.string().regex(/^[a-f0-9]{40,64}$/u),
    submodules: z.array(z.object({ path: z.string(), commit: z.string() }).strict()),
    inputs: z.array(fileSchema),
  })
  .strict();
export const MATH_RUNTIME_BUNDLES = ['math-solver.js', 'search-lean.js', 'check-lean.js'] as const;
const schema = z
  .object({
    schema: z.literal('deepscientist.math.build-manifest.v1'),
    buildId: z.string().uuid(),
    startedAt: z.string().datetime(),
    finishedAt: z.string().datetime(),
    source: sourceSchema,
    bundleRoot: z.string(),
    bundles: z.array(fileSchema).length(MATH_RUNTIME_BUNDLES.length),
  })
  .strict();
export type MathBuildManifest = Readonly<z.infer<typeof schema>>;
export const MATH_BUILD_INPUTS = [
  'bun.lock',
  'package.json',
  'tsconfig.json',
  'extraction.json',
  'scripts/build.ts',
  'bin/math.ts',
  'scripts/mathematics/searchLean.ts',
] as const;
const checkedFiles = new Map<string, { identity: string; value: MathBuildFile }>();

export function mathBuildFile(file: string): MathBuildFile {
  assertMathCanonicalPath(file);
  const fd = fs.openSync(file, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW);
  try {
    const stat = fs.fstatSync(fd, { bigint: true });
    if (!stat.isFile() || stat.nlink !== BigInt(1)) throw new Error('math_build_file_invalid');
    const identity = mathFileIdentity(stat),
      previous = checkedFiles.get(file);
    if (previous?.identity === identity && mathFileIdentity(fs.lstatSync(file, { bigint: true })) === identity)
      return { ...previous.value };
    const digest = crypto.createHash('sha256');
    const buffer = Buffer.alloc(64 * 1024);
    let bytes = 0;
    for (;;) {
      const count = fs.readSync(fd, buffer, 0, buffer.length, bytes);
      if (!count) break;
      digest.update(buffer.subarray(0, count));
      bytes += count;
    }
    const after = fs.fstatSync(fd, { bigint: true });
    const named = fs.lstatSync(file, { bigint: true });
    if (identity !== mathFileIdentity(after) || identity !== mathFileIdentity(named) || after.nlink !== BigInt(1))
      throw new Error('math_build_file_changed');
    const value = { path: file, bytes, sha256: digest.digest('hex') };
    if (checkedFiles.size >= 1024) checkedFiles.delete(checkedFiles.keys().next().value!);
    checkedFiles.set(file, { identity, value });
    return { ...value };
  } finally {
    fs.closeSync(fd);
  }
}

export function mathBuildSource(
  root: string,
  inputPaths: readonly string[] = MATH_BUILD_INPUTS,
): z.infer<typeof sourceSchema> {
  assertMathCanonicalPath(root);
  const provenance = z
    .object({
      schema: z.literal('deepscientist.math.extraction.v1'),
      sourceCommit: z.string().regex(/^[a-f0-9]{40,64}$/u),
    })
    .parse(readMathJson(path.join(root, 'extraction.json')));
  const paths = new Set(inputPaths);
  const collect = (directory: string): void => {
    const absolute = path.join(root, directory);
    assertMathCanonicalPath(absolute);
    for (const entry of fs.readdirSync(absolute, { withFileTypes: true })) {
      const relative = path.join(directory, entry.name);
      if (entry.isSymbolicLink()) throw new Error('math_build_source_symlink');
      if (entry.isDirectory()) collect(relative);
      else if (entry.isFile()) paths.add(relative);
      else throw new Error('math_build_source_invalid');
    }
  };
  for (const directory of ['src', 'scripts', 'bin', 'resources', 'skills'])
    if (fs.existsSync(path.join(root, directory))) collect(directory);
  const inputs = [...paths].toSorted().map(relative => {
    const file = path.resolve(root, relative);
    if (!isMathPathWithin(root, file) || file === root) throw new Error('math_build_input_invalid');
    return mathBuildFile(file);
  });
  return { root, commit: provenance.sourceCommit, submodules: [], inputs };
}

function sameBuildFile(expected: MathBuildFile, actual: MathBuildFile): boolean {
  return expected.path === actual.path && expected.bytes === actual.bytes && expected.sha256 === actual.sha256;
}

export function readMathBuildManifest(file: string, root: string, bundleRoot: string): MathBuildManifest {
  assertMathCanonicalPath(file);
  if ((fs.lstatSync(file).mode & 0o222) !== 0) throw new Error('math_build_manifest_not_frozen');
  const parsed = schema.safeParse(readMathJson(file));
  if (!parsed.success) throw new Error('math_build_manifest_invalid');
  const manifest = parsed.data;
  if (
    manifest.source.root !== root ||
    manifest.bundleRoot !== bundleRoot ||
    MATH_RUNTIME_BUNDLES.some(name => !manifest.bundles.some(item => item.path === path.join(bundleRoot, name)))
  )
    throw new Error('math_build_manifest_identity');
  const source = mathBuildSource(root);
  if (
    manifest.source.commit !== source.commit ||
    manifest.source.submodules.length !== 0 ||
    manifest.source.inputs.length !== source.inputs.length ||
    manifest.source.inputs.some((entry, index) => !sameBuildFile(entry, source.inputs[index]))
  )
    throw new Error('math_build_source_changed');
  for (const entry of manifest.bundles)
    if (!sameBuildFile(entry, mathBuildFile(entry.path))) throw new Error('math_build_artifact_changed');
  return manifest;
}
