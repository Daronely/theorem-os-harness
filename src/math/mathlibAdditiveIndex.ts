import { brotliDecompressSync } from 'node:zlib';
import snapshot from './mathlibAdditiveData.json';

export type MathlibAdditiveTheorem = Readonly<{ from: string; name: string; type: string }>;
type Module = readonly [module: string, sha256: string, entries: readonly (readonly [string, string, string])[]];

let modules: ReadonlyMap<string, { sha256: string; entries: readonly MathlibAdditiveTheorem[] }> | undefined;

/** The snapshot contains Lean's printed types, bound to the exact Mathlib source bytes. */
export function mathlibAdditiveTheorems(revision: string | undefined, moduleName: string, sha256: string) {
  if (revision !== snapshot.revision) return undefined;
  if (!modules) {
    const exported = JSON.parse(
      brotliDecompressSync(Buffer.from(snapshot.brotli, 'base64')).toString('utf8'),
    ) as readonly Module[];
    modules = new Map(
      exported.map(([module, digest, entries]) => [
        module,
        {
          sha256: digest,
          entries: entries.map(([from, name, type]) => ({ from, name, type })),
        },
      ]),
    );
  }
  const module = modules.get(moduleName);
  return module?.sha256 === sha256 ? module.entries : undefined;
}
