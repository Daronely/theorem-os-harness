// Preserve the Lean queries and historical role contracts used by saved explanation runs.
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { informalizationExtractionQuery, informalizationGoalsQuery } from '../src/math/informalizationExtraction';
import { informalizationRoleInstructions, informalizationRoleOutputSchema } from '../src/math/informalization';

const nonce = 'fedefedefedefedefedefedefedefede';
const outline = informalizationExtractionQuery({
  nonce,
  rootModule: 'TheoremOSRootMarker',
  modules: ['TheoremOSRootMarker', 'TheoremOSModulesMarker'],
  target: 'TheoremOSTargetMarker',
});
const goals = informalizationGoalsQuery({
  nonce,
  module: 'TheoremOSModuleMarker',
  file: 'TheoremOSFileMarker.lean',
  index: 123456,
});
const lines: string[] = [];
const contracts: Record<string, { lines: number[]; schema: string }> = {};
for (const role of ['write', 'audit'] as const) {
  for (const alignment of [undefined, 'lean-phrase-alignment-v1', 'lean-phrase-alignment-v2'] as const) {
    for (const policy of [undefined, 'mathematical-steps-v1', 'mathematical-steps-v2'] as const) {
      for (const outline of [undefined, 'proof-outline-v1'] as const) {
        const name = [role, alignment ?? '', policy ?? '', outline ?? ''].join(':');
        const schema = [role, alignment ?? '', outline ?? ''].join(':');
        contracts[name] = {
          schema,
          lines: informalizationRoleInstructions(role, alignment, policy, outline)
            .split('\n')
            .map(line => {
              const index = lines.indexOf(line);
              return index >= 0 ? index : lines.push(line) - 1;
            }),
        };
      }
    }
  }
}
const schemas = Object.fromEntries(
  (['write', 'audit'] as const).flatMap(role =>
    ([undefined, 'lean-phrase-alignment-v1', 'lean-phrase-alignment-v2'] as const).flatMap(alignment =>
      ([undefined, 'proof-outline-v1'] as const).map(outline => [
        [role, alignment ?? '', outline ?? ''].join(':'),
        informalizationRoleOutputSchema(role, alignment, outline),
      ]),
    ),
  ),
);
const resources = {
  'outline.lean': outline.query,
  'goals.lean': goals.query,
  'role-contracts.json': JSON.stringify({ lines, contracts, schemas }) + '\n',
};
for (const [name, bytes] of Object.entries(resources)) {
  const file = fileURLToPath(new URL('../rust/cli/src/informalize/' + name, import.meta.url));
  if (process.argv.includes('--check')) {
    if (fs.readFileSync(file, 'utf8') !== bytes)
      throw new Error('Regenerate the Rust informalization protocol: ' + name);
  } else fs.writeFileSync(file, bytes);
}
