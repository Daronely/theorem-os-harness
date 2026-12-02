import fs from 'node:fs';
import { brotliCompressSync, constants } from 'node:zlib';
import { captureInstalledLeanSources, compareCodeUnits } from '../../src/math/installedPackageSearch';
import { inspectScopedLeanDeclarations } from '../../src/math/leanSource';
import { isSimpleLeanName } from '../../src/math/leanSyntax';
import { mathDigest, readMathText } from '../../src/math/mathRuntimeIo';

const [workspace, input, output] = process.argv.slice(2);
if (!workspace || !input || !output)
  throw new Error('Usage: bun packMathlibAdditive.ts WORKSPACE LEAN_EXPORT_JSON OUTPUT_JSON');

const sources = await captureInstalledLeanSources(workspace, ['mathlib']);
const revision = sources[0]?.packageRevision;
if (!revision || !sources.every(source => source.packageRevision === revision))
  throw new Error('Mathlib revision unavailable');

type Entry = [from: string, name: string, type: string];
const translations = new Map<string, Entry[]>();
const raw = JSON.parse(readMathText(input));
for (const [module, from, name, type] of raw as [string, ...Entry][]) {
  if (!isSimpleLeanName(from) || !isSimpleLeanName(name) || !type || type.length > 4000) continue;
  if (!translations.has(module)) translations.set(module, []);
  translations.get(module)!.push([from, name, type]);
}

const modules = sources.flatMap(source => {
  const entries = translations.get(source.sourceModule);
  if (!entries?.length) return [];
  const declared = new Set(inspectScopedLeanDeclarations(source.source).map(item => item.qualifiedName));
  const kept = new Map<string, Entry | null>();
  for (const entry of entries) {
    const [from, name] = entry;
    if (!declared.has(from) || declared.has(name)) continue;
    // `to_additive existing` can also point at a generated theorem. Skip a
    // target if the environment supplies more than one possible source.
    kept.set(name, kept.has(name) ? null : entry);
  }
  const sorted = [...kept.values()].filter(entry => entry !== null).sort((a, b) => compareCodeUnits(a[1], b[1]));
  if (!sorted.length) return [];
  return [[source.sourceModule, mathDigest(source.source), sorted] as const];
});
if (!modules.length) throw new Error('Mathlib export did not match the installed sources');
modules.sort((a, b) => compareCodeUnits(a[0], b[0]));
const count = modules.reduce((total, entry) => total + entry[2].length, 0);
const data = brotliCompressSync(JSON.stringify(modules), { params: { [constants.BROTLI_PARAM_QUALITY]: 6 } });
fs.writeFileSync(output, JSON.stringify({ revision, count, brotli: data.toString('base64') }) + '\n');
console.log(JSON.stringify({ revision, count, modules: modules.length, bytes: data.length }));
