import type { WebFormalizationActivity } from '../formalizationTypes';
import type { WebRun } from '../shared';

export type ChatMathematicalTask = {
  id: string;
  name: string;
  statement: string;
  status?: 'running' | 'delivered' | 'conditional';
};
export type ChatMathematics = {
  checked: ChatMathematicalTask[];
  working: ChatMathematicalTask[];
  blockers: { id: string; text: string }[];
  latest?: { text: string; at?: string; kind: 'statement' | 'finding' };
};

type Runtime = {
  chat_mathematics(run: WebRun | undefined, activity: readonly WebFormalizationActivity[]): ChatMathematics;
  chat_mathematics_summary(work: ChatMathematics, statements: readonly string[]): ChatMathematics | undefined;
};
let runtime: Runtime | undefined;

export function setChatMathematicsRuntime(module: Runtime) {
  runtime = module;
}

function mathematicsRuntime() {
  if (!runtime) throw new Error('The chat mathematics runtime is unavailable');
  return runtime;
}

/** Keep the compact reading useful without removing the original record from the details. */
export function chatMathematicsSummary(
  work: ChatMathematics | undefined,
  statements: readonly string[],
): ChatMathematics | undefined {
  if (!work) return;
  return mathematicsRuntime().chat_mathematics_summary(work, statements);
}

/** A reading of recorded mathematical work; a checked helper never means the whole problem was accepted. */
export function chatMathematics(run?: WebRun, activity: readonly WebFormalizationActivity[] = []): ChatMathematics {
  return mathematicsRuntime().chat_mathematics(run, activity);
}
