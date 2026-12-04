// Compile the S1 structural checks used by the native editor from the host's
// schema. Check this artifact in so installed binaries never need a JS runtime.
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { runState } from '../src/solver/archive';
import { z } from 'zod';

const rules: Record<string, string> = {
  usageAccounting: 'turn-usage',
  requestUsageAccounting: 'request-usage',
  'scheduling.wait': 'candidate-count',
  researchCompletion: 'research-identity',
  researchRecord: 'research-identity',
  typePreflight: 'projection-reuse',
  'searchCheckpoint.path': 'no-nul',
  'checkpoint.path': 'no-nul',
  'nextChecks[]': 'next-check-origin',
  'proofReadyRecords[]': 'proof-ready',
  personalExperts: 'expert-set',
  'personalExperts.cards': 'unique-assets',
  'personalExperts.cards[].knowledge': 'expert-knowledge',
  'proposedFoundationLemmas[].theoremName': 'lean-name',
  'foundationLemmas[].theoremName': 'lean-name',
};
const nodes: unknown[] = [];
const lookup = new Map<string, number>();
function encode(schema: z.ZodTypeAny, path: string): number {
  const d = schema._def;
  let node: unknown[];
  switch (d.typeName) {
    case 'ZodOptional':
    case 'ZodNullable':
      node = [d.typeName === 'ZodNullable' ? 'nullable' : 'optional', encode(d.innerType, path)];
      break;
    case 'ZodDefault':
      node = ['default', encode(d.innerType, path), d.defaultValue()];
      break;
    case 'ZodUnknown':
      node = ['any'];
      break;
    case 'ZodBoolean':
      node = ['boolean'];
      break;
    case 'ZodObject': {
      const fields = Object.entries(d.shape() as Record<string, z.ZodTypeAny>).map(([k, v]) => [
        k,
        encode(v, path + '.' + k),
      ]);
      node = ['object', fields, d.unknownKeys];
      break;
    }
    case 'ZodRecord':
      node = ['record', encode(d.keyType, path + ' key'), encode(d.valueType, path + '{}')];
      break;
    case 'ZodArray':
      node = ['array', encode(d.type, path + '[]'), d.minLength?.value ?? 0, d.maxLength?.value ?? null];
      break;
    case 'ZodEnum':
      node = ['enum', d.values];
      break;
    case 'ZodLiteral':
      node = ['literal', d.value];
      break;
    case 'ZodUnion':
      node = ['union', d.options.map((v: z.ZodTypeAny) => encode(v, path + '|'))];
      break;
    case 'ZodDiscriminatedUnion':
      node = [
        'discriminated',
        d.discriminator,
        Object.fromEntries([...d.optionsMap].map(([k, v]) => [k, encode(v, path + '|')])),
      ];
      break;
    case 'ZodString':
    case 'ZodNumber': {
      const checks = d.checks.map((check: { kind: string; value?: number; regex?: RegExp; inclusive?: boolean }) => {
        switch (check.kind) {
          case 'trim':
          case 'int':
            return [check.kind];
          case 'regex':
            return ['regex', check.regex!.source];
          case 'min':
          case 'max':
            return [check.kind, check.value, check.inclusive !== false];
          default:
            throw new Error('Unsupported check ' + check.kind);
        }
      });
      node = [d.typeName === 'ZodString' ? 'string' : 'number', checks];
      break;
    }
    case 'ZodEffects': {
      const inner = encode(d.schema, path);
      if (d.effect.type === 'transform') return inner; // Sanitizers do not reject input.
      const entry = Object.entries(rules).find(([field]) => path.endsWith('.' + field));
      if (!entry || d.effect.type !== 'refinement') throw new Error('Unknown archive refinement at ' + path);
      node = ['refine', entry[1], inner];
      break;
    }
    default:
      throw new Error('Unsupported archive schema ' + d.typeName + ' at ' + path);
  }
  const key = JSON.stringify(node);
  const previous = lookup.get(key);
  if (previous !== undefined) return previous;
  const id = nodes.push(node) - 1;
  lookup.set(key, id);
  return id;
}
const root = encode(runState, '');
const output = JSON.stringify({ root, nodes }) + '\n';
const file = fileURLToPath(new URL('../rust/solver/src/archive/schema.json', import.meta.url));
if (process.argv.includes('--check')) {
  if (fs.readFileSync(file, 'utf8') !== output)
    throw new Error('Regenerate the native archive schema with bun scripts/generate-native-archive-schema.ts');
} else fs.writeFileSync(file, output);
