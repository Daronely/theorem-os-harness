// Compare byte-derived source regions with the UTF-16 indexes in frozen host records.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import {
  inspectLeanDeclarations,
  inspectLeanDeclarationRegions,
  inspectLegacyLeanWhereSource,
  inspectLeanProjectionDeclarations,
  type LeanSourceDeclaration,
} from '../src/math/leanSource';

import { inspectProjectionNotations } from '../src/solver/projectionNotation';

const root = fileURLToPath(new URL('..', import.meta.url));
type Mode = 'named' | 'legacy-where' | 'projection';
const addon = {
  exports: {} as {
    scanLeanDeclarations(source: string, mode: Mode): LeanSourceDeclaration[];
    leanProjectionNotations: typeof inspectProjectionNotations;
    leanProjectionScopes(source: string): ReturnType<typeof inspectLeanProjectionDeclarations>;
  },
};
process.dlopen(addon, path.join(root, 'target/release/libtheoremos_process.so'));
const fixtures = execFileSync('git', ['ls-files', '-z', '--', '*.lean'], { cwd: root, encoding: 'utf8' })
  .split('\0')
  .filter(Boolean);
let count = 0;
function compare(source: string, file: string) {
  for (const mode of ['named', 'legacy-where', 'projection'] as const) {
    const legacy = mode === 'legacy-where' ? inspectLegacyLeanWhereSource(source) : undefined;
    const projected = mode === 'projection' ? inspectLeanProjectionDeclarations(source) : undefined;
    if (projected) {
      const scopes = addon.exports.leanProjectionScopes(source);
      assert.deepEqual(scopes, JSON.parse(JSON.stringify(projected)), file + ' scoped declarations');
      const notations = inspectProjectionNotations(source, projected);
      assert.deepEqual(
        addon.exports.leanProjectionNotations(
          source,
          projected.map(({ startOffset, endOffset }) => ({ startOffset, endOffset })),
        ),
        JSON.parse(JSON.stringify(notations)),
        file + ' notations',
      );
    }
    const headers = legacy?.declarations ?? (projected ? [] : inspectLeanDeclarations(source));
    const expected = (legacy?.regions ?? projected ?? inspectLeanDeclarationRegions(source)).map((r, i) => ({
      startOffset: r.startOffset,
      bodyOffset: r.bodyOffset,
      endOffset: r.endOffset,
      name: r.name ?? '',
      declarationType: r.declarationType,
      ...(projected ? { parametersOffset: projected[i]!.parametersOffset } : { kind: headers[i]!.kind }),
    }));
    const actual = addon.exports.scanLeanDeclarations(source, mode).map(r => ({
      startOffset: r.startOffset,
      bodyOffset: r.bodyOffset,
      endOffset: r.endOffset,
      name: r.name,
      declarationType: r.canonicalHeader,
      ...(projected ? { parametersOffset: r.parametersOffset } : { kind: r.kind }),
    }));
    assert.equal(actual.length, expected.length, file + ' ' + mode);
    for (const [i, record] of expected.entries()) assert.deepEqual(actual[i], record, file + ' ' + mode + ' #' + i);
    count += actual.length;
  }
}
compare(
  [
    '/- 🧮 -/ namespace A',
    'open Nat hiding add',
    'open Set renaming preimage → inv in',
    'instance empty : Inhabited Unit where',
    '-- preserved',
    'theorem 𝛂 : True :=',
    '/- 🐾 -/',
    'by trivial',
    'instance (priority := 200) : Inhabited Nat where',
    '  default := 1',
    'end A',
    'def table : Nat → Nat',
    '| 0 => 1',
    '| n + 1 => n',
  ].join('\n'),
  'source boundary fixtures',
);
for (const file of fixtures) compare(fs.readFileSync(path.join(root, file), 'utf8'), file);
console.log(
  'Declaration regions match for ' +
    count +
    ' entries across three modes in ' +
    fixtures.length +
    ' files and the boundary fixtures.',
);
