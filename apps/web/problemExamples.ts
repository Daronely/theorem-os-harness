import type { WebEnvironment } from './shared';
import examples from './problemExamples.json';

/** The same complete problems can begin with an original statement or a Lean declaration. */
export type ResearchExample = {
  id: string;
  name: string;
  nameEn: string;
  summary: string;
  summaryEn: string;
  original: string;
  originalEn: string;
  environment: WebEnvironment;
  source: string;
  task: string;
  taskEn: string;
};

export const researchExamples: readonly ResearchExample[] = examples as ResearchExample[];
