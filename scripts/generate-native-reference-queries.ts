// Each receipt version names the exact program and Lean environment used by its writer.
import fs from 'node:fs';
import { formalizationReferenceFiles as v1 } from '../src/math/formalizationReferenceV2';
import { formalizationReferenceFiles as v2 } from '../src/math/formalizationReferenceV3';
import { formalizationReferenceFiles as v3 } from '../src/math/formalizationReferenceV4';
import {
  referenceFiles,
  formalizationIdentityReferenceFiles,
  type FormalizationReferenceInput,
} from '../src/math/formalizationReference';
import { getLeanTaskEnvironment, supersededLeanTaskEnvironments } from '../src/math/leanTaskEnvironment';

const texts: string[] = [];
const programs: Record<string, number[][]> = {};
const environments = ['standard', 'mathlib', 'mathlib-4.8'] as const;
for (const version of [1, 2, 3, 4, 5, 6, 7]) {
  for (const env of environments) {
    if (version < 4 && env === 'mathlib-4.8') continue;
    const purposes: FormalizationReferenceInput['purpose'][] =
      version < 4 ? [undefined] : version === 4 ? [undefined, 'task-fidelity-v1'] : ['task-fidelity-v2'];
    for (const purpose of purposes) {
      function query(count: number) {
        const pairs = Array.from({ length: count }, (_, i) => ({
          candidateTarget: 'CandidateMarker' + i,
          referenceTarget: 'ReferenceMarker' + i,
        }));
        const source = (side: 'candidateTarget' | 'referenceTarget') =>
          pairs.map(pair => 'theorem ' + pair[side] + ' : True := by sorry\n').join('');
        const input = {
          candidateSource: source('candidateTarget'),
          referenceSource: source('referenceTarget'),
          environment: env,
          pairs,
          ...(purpose && { purpose }),
        };
        const legacy = { ...input, environment: env as 'standard' | 'mathlib' };
        const files =
          version === 1
            ? v1(legacy)
            : version === 2
              ? v2(legacy)
              : version === 3
                ? v3(legacy)
                : version === 7
                  ? formalizationIdentityReferenceFiles(input)
                  : referenceFiles(input, version === 5);
        return files['ReferenceComparison.lean']!;
      }
      const lines = query(1).split('\n');
      const start = lines.findIndex(line => line.startsWith('  let pairReport ←'));
      const end = lines.indexOf('  reports := reports.push pairReport') + 1;
      if (start < 0 || end <= start) throw new Error('Reference query pair block changed.');
      const prefix = lines.slice(0, start),
        suffix = lines.slice(end);
      const body = lines.slice(start, end).map(line =>
        line
          .replaceAll('CandidateMarker0', '@C@')
          .replaceAll('ReferenceMarker0', '@R@')
          .replaceAll(/(candidateToReference|referenceToCandidate)0/g, '$1@I@'),
      );
      const expand = (i: number) =>
        body.map(line =>
          line
            .replaceAll('@I@', String(i))
            .replaceAll('@C@', 'CandidateMarker' + i)
            .replaceAll('@R@', 'ReferenceMarker' + i),
        );
      if ([...prefix, ...expand(0), ...expand(1), ...suffix].join('\n') !== query(2))
        throw new Error('Reference query template does not reproduce the writer.');
      programs[[version, env, purpose ?? 'direct'].join('/')] = [prefix, body, suffix].map(part =>
        part.map(line => {
          const i = texts.indexOf(line);
          return i === -1 ? texts.push(line) - 1 : i;
        }),
      );
    }
  }
}
const configs = Object.fromEntries(
  [...environments.map(id => getLeanTaskEnvironment(id)), ...supersededLeanTaskEnvironments].map(env => [
    env.dependencyDigest,
    Object.entries(env.files),
  ]),
);
const output = JSON.stringify({ texts, programs, configs }) + '\n';
const file = new URL('../rust/library/src/formalization/reference/programs.json', import.meta.url);
if (process.argv.includes('--check')) {
  if (fs.readFileSync(file, 'utf8') !== output) throw new Error('Regenerate the reference programs.');
} else fs.writeFileSync(file, output);
