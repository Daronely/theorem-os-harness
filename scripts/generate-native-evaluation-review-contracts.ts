// Archived roles bind the exact instructions and output schema to each run.
import fs from 'node:fs';
import {
  FORMALIZATION_SEMANTIC_REVIEW_INSTRUCTIONS,
  FORMALIZATION_SEMANTIC_REVIEW_OUTPUT_SCHEMA,
} from '../src/math/formalizationReview';
import {
  structuredSemanticReviewSchema,
  taskPreservingSemanticReviewSchema,
  formalizationReviewInstructions,
} from '../src/math/formalizationSemanticReview';
import { fidelityReviewInstructions } from '../src/math/formalizationFidelity';
import { formalizationTranslationSchema } from '../src/math/formalization';
import { deriveFormalizationRoleOutputJsonSchema as derive } from '../src/math/formalizationRoleContract';

const instructions = Object.fromEntries(
  ([undefined, 'kernel-v1', 'kernel-v2', 'kernel-v3'] as const).map(protocol => {
    const structure = protocol === 'kernel-v3' ? 'bounded' : protocol === 'kernel-v2';
    return [
      protocol ?? 'legacy',
      Object.fromEntries(
        (['review', 'backtranslate'] as const).map(role => [
          role,
          formalizationReviewInstructions(role, Boolean(protocol), structure),
        ]),
      ),
    ];
  }),
);
for (const [name, value] of Object.entries({
  legacy: {
    instructions: FORMALIZATION_SEMANTIC_REVIEW_INSTRUCTIONS,
    outputSchema: FORMALIZATION_SEMANTIC_REVIEW_OUTPUT_SCHEMA,
  },
  structured: {
    instructions,
    fidelityInstructions: Object.fromEntries(
      (['task-preserving-v1', 'task-preserving-v2'] as const).map(policy => [
        policy,
        fidelityReviewInstructions(policy),
      ]),
    ),
    fidelityReview: {
      ...derive(taskPreservingSemanticReviewSchema),
      $schema: 'https://json-schema.org/draft/2020-12/schema',
    },
    translation: derive(formalizationTranslationSchema),
    review: { ...derive(structuredSemanticReviewSchema), $schema: 'https://json-schema.org/draft/2020-12/schema' },
  },
})) {
  const file = new URL('../rust/cli/src/formal_eval/review/' + name + '.json', import.meta.url);
  const text = JSON.stringify(value) + '\n';
  if (process.argv.includes('--check')) {
    if (fs.readFileSync(file, 'utf8') !== text) throw new Error('Regenerate the saved evaluation review contract.');
  } else fs.writeFileSync(file, text);
}
