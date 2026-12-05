import { researchExamples } from '../problemExamples';
import labels from './server.json';

// Keep the example translations in the existing server dictionary order.
const [first, ...remaining] = Object.entries(labels);
export const server: Record<string, string> = Object.fromEntries([
  first,
  ...researchExamples.flatMap(example => [
    [example.name, example.nameEn],
    [example.task, example.taskEn],
  ]),
  ...remaining,
]);
