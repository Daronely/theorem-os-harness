import fs from 'node:fs';
import path from 'node:path';
import { readMathText } from '../../src/math/mathRuntimeIo';
import { autoBuildOperation } from '../../src/solver/autoLibraryControl';
import type { MathAgentOptions, MathAgentSession } from '../../src/runtime/codexSession';
import { runAutoLibraryBuild } from '../../src/solver/autoLibrary';

type Seen = {
  module: number;
  round: number;
  feedback: string | null;
  library: string[];
  autoTheorems: string[];
  taken: string[];
};
function replayPlanner(seen: Seen[], opened: string[], host: string, directory: string) {
  // The first planner turn stops at a checkpoint once, so the build must continue it in the same thread.

  return async (options: MathAgentOptions): Promise<MathAgentSession> => {
    const threadId = `preset-planner-${opened.length + 1}`;
    opened.push(threadId);
    return {
      threadId,
      run: async (_message, _id, workspace, onStarted) => {
        onStarted(`preset-plan-${seen.length + 1}`);
        const input = JSON.parse(readMathText(path.join(workspace, 'INPUT.json'), 8_000_000)) as {
          inputDigest: string;
          module: number;
          round: number;
          feedback: string | null;
          library: { module: string; theorems: string[] }[];
          takenNames: string[];
        };
        seen.push({
          module: input.module,
          round: input.round,
          feedback: input.feedback,
          library: input.library.map(item => item.module),
          autoTheorems: input.library.flatMap(item => item.theorems),
          taken: input.takenNames,
        });
        const output = autoBuildOperation(host, directory, 'replay-plan', { input, turn: seen.length });
        if (output === null) {
          options.onUsage({ inputTokens: 0, outputTokens: 0, totalTokens: 0 });
          return 'checkpoint';
        }
        options.completedOutput?.validate(output);
        fs.writeFileSync(options.completedOutput!.file, JSON.stringify(output), { mode: 0o600 });
        options.onUsage({ inputTokens: 0, outputTokens: 0, totalTokens: 0 });
        return 'completed';
      },
      interrupt: async () => {},
      close: async () => {},
    };
  };
}

// The Rust replay driver owns inputs, admission, bookkeeping, and verification of the final report.
export async function replayEffect(args: string[], root: string): Promise<number> {
  const [phase, directory, host, observations] = args;
  if (phase !== 'build') throw new Error('auto_library_replay_phase_invalid');
  const seen: Seen[] = [];
  const opened: string[] = [];
  const build = path.join(directory, 'build');
  const summary = await runAutoLibraryBuild(build, root, {
    nativeHost: host,
    openSession: replayPlanner(seen, opened, host, directory),
    solve: async (args: string[]) => autoBuildOperation<number>(host, build, 'replay-round', { args, root }),
  });
  fs.writeFileSync(observations, JSON.stringify({ seen, opened, summary }), { mode: 0o600, flag: 'wx' });
  return 0;
}
