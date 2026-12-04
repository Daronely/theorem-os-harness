// Pin the protected files in each supported environment without embedding copies of the Lean sources.
import fs from 'node:fs';
import { getLeanTaskEnvironment, supersededLeanTaskEnvironments } from '../src/math/leanTaskEnvironment';
import { mathDigest } from '../src/math/mathRuntimeIo';

const ids = [
  'standard',
  'mathlib',
  'mathlib-4.8',
  'openai-math',
  'openai-math-cartier-reviewed-v1',
  'openai-math-character-reviewed-v1',
] as const;
const all = [...ids.map(id => getLeanTaskEnvironment(id)), ...supersededLeanTaskEnvironments];
const environments = all.map(({ id, dependencyDigest, toolchain, mathlibRevision, files }) => ({
  id,
  dependencyDigest,
  toolchain,
  mathlibRevision,
  files: Object.fromEntries(Object.entries(files).map(([name, bytes]) => [name, mathDigest(bytes)])),
}));
const file = new URL('../rust/library/src/lean_task/environments.json', import.meta.url);
const text = JSON.stringify(environments, null, 2) + '\n';
if (process.argv.includes('--check')) {
  if (fs.readFileSync(file, 'utf8') !== text) throw new Error('Regenerate native task environment identities.');
} else fs.writeFileSync(file, text);
