#!/usr/bin/env bun
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { z } from 'zod';
import {
  runLeanTacticProbe,
  type LeanTacticProbeInput,
  type LeanTacticProbeResult,
} from '../../src/math/leanTacticProbe';
import { limitMathOutput } from '../../src/math/mathProcess';
import { readMathText } from '../../src/math/mathRuntimeIo';
import {
  currentWorkerProject,
  defaultWorkerWorktree,
  normalizeWorkerProjectFile,
  WorkerProjectArgumentError,
} from '../../src/solver/workerProject';

const help = `Usage: theorem-os tactic-probe [--workspace DIR | --worktree ROOT] --file FILE
  (--declaration NAME | --goal TYPE [--context DECLARATION])
  [--tactic TACTIC]... [--suggest] [--json JSON | --input FILE] [--brief] [--timeout-seconds N]

--file is a project-relative .lean path. Worktree mode also accepts its project prefix.
--worktree reads .scratch/worker-project.json and defaults to the current directory when that file is present.
Use --declaration to probe the full type, including its binders. The script is for that full type.
Use --goal with a closed Lean type. --context NAME loads the prefix before a declaration.
Without --context, --goal loads the file's import header.
Repeat --tactic for independent one-step branches. Use --json or --input for multi-step branches:
  {"branches":[{"name":"example","tactics":["intro n","rfl"]}]}
--suggest adds a bounded set of standard local tactics.
Default output is JSON. --brief shows goals, branch outcomes, messages, and the shortest closed proof.
The timeout defaults to 30 seconds and must be greater than 0 and at most 300.
Exit 0: closed or progressed. Exit 1: failed, unavailable backend, or other error.
Exit 2: invalid usage. Exit 124: timeout. Exit 130: cancelled.
Requires a configured Pantograph backend in an isolated worker environment.
Results are advisory. Save the proof in an editable Lean file and run check-lean.
`;

const maxJsonBytes = 1_000_000;
const exitCodes: Partial<Record<LeanTacticProbeResult['classification'], number>> = {
  closed: 0,
  progressed: 0,
  usage: 2,
  timeout: 124,
  cancelled: 130,
};
const branchInput = z
  .object({ branches: z.array(z.object({ name: z.string().optional(), tactics: z.array(z.string()) }).strict()) })
  .strict();

function publish(result: LeanTacticProbeResult, brief: boolean) {
  const exitCode = exitCodes[result.classification] ?? 1;
  process.exitCode = exitCode;
  if (!brief) return console.log(JSON.stringify(result));

  const lines = [`tactic-probe: ${result.classification} (exit ${exitCode}, advisory)`];
  if (result.error) {
    lines.push(`${result.error.code}: ${result.error.message}`);
    if (result.error.recovery) lines.push(result.error.recovery);
  }
  if (result.initialGoals?.length) lines.push('Initial goals:', ...result.initialGoals);
  let bestProof: string | undefined;
  for (const [index, branch] of result.branches.entries()) {
    lines.push(`${branch.name ?? `Branch ${index + 1}`}: ${branch.classification}`);
    if (branch.error) lines.push(branch.error);
    for (const step of branch.steps) {
      lines.push(...(step.messages ?? []));
      if (step.error && step.error !== branch.error) lines.push(step.error);
    }
    const remaining = branch.steps.findLast(step => step.remainingGoals !== undefined)?.remainingGoals;
    if (remaining?.length) lines.push('Remaining goals:', ...remaining);
    if (branch.proofScript && (!bestProof || branch.proofScript.length < bestProof.length))
      bestProof = branch.proofScript;
  }
  if (bestProof) lines.push('Closed proof:', bestProof);
  if (result.truncated) lines.push('Output truncated.');
  console.log(lines.join('\n'));
}

const args = process.argv.slice(2);
if (args[0] === 'tactic-probe') args.shift();
let brief = args.includes('--brief');
let stage: 'usage' | 'source' | 'error' = 'usage';

async function main() {
  const { values } = parseArgs({
    args,
    options: {
      workspace: { type: 'string' },
      worktree: { type: 'string' },
      file: { type: 'string' },
      declaration: { type: 'string' },
      context: { type: 'string' },
      goal: { type: 'string' },
      tactic: { type: 'string', multiple: true },
      suggest: { type: 'boolean' },
      json: { type: 'string' },
      input: { type: 'string' },
      brief: { type: 'boolean' },
      'timeout-seconds': { type: 'string', default: '30' },
      help: { type: 'boolean', short: 'h' },
    },
  });
  if (values.help) return console.log(help.trimEnd());
  brief = Boolean(values.brief);
  const worktree = values.workspace === undefined ? (values.worktree ?? defaultWorkerWorktree()) : values.worktree;
  if ((values.workspace === undefined) === (worktree === undefined) || !(values.workspace || worktree))
    throw new Error('Supply exactly one of --workspace or --worktree.');
  if (!values.file) throw new Error('--file is required.');
  if (values.json !== undefined && values.input !== undefined) throw new Error('Use either --json or --input.');
  const timeout = Number(values['timeout-seconds']);
  if (!Number.isFinite(timeout) || timeout <= 0 || timeout > 300)
    throw new Error('--timeout-seconds must be greater than 0 and at most 300.');
  const branches: NonNullable<LeanTacticProbeInput['branches']> = (values.tactic ?? []).map(tactic => ({
    name: limitMathOutput(tactic.trim().split('\n', 1)[0]!, 80, 'head'),
    tactics: [tactic],
  }));
  const json = values.input === undefined ? values.json : readMathText(path.resolve(values.input), maxJsonBytes);
  if (json !== undefined) {
    if (Buffer.byteLength(json) > maxJsonBytes) throw new Error('Branch JSON exceeds 1 MB.');
    const parsed = branchInput.safeParse(JSON.parse(json));
    if (!parsed.success)
      throw new Error('Expected a JSON object with branches, each with a tactics array and optional name.');
    for (const branch of parsed.data.branches) branches.push({ name: branch.name, tactics: branch.tactics! });
  }
  stage = 'source';
  const projectRoot = values.workspace
    ? fs.realpathSync(values.workspace)
    : currentWorkerProject(worktree!, { allowLegacy: false });
  const file = worktree ? normalizeWorkerProjectFile(worktree, projectRoot, values.file) : values.file;
  const controller = new AbortController();
  const abort = () => controller.abort();
  process.once('SIGINT', abort);
  process.once('SIGTERM', abort);
  try {
    stage = 'error';
    publish(
      await runLeanTacticProbe({
        projectRoot,
        file,
        declaration: values.declaration,
        goal: values.goal,
        context: values.context,
        branches,
        suggest: values.suggest,
        timeoutMs: Math.max(1, Math.round(timeout * 1000)),
        signal: controller.signal,
      }),
      brief,
    );
  } finally {
    process.removeListener('SIGINT', abort);
    process.removeListener('SIGTERM', abort);
  }
}

void main().catch(error => {
  const wrongRoot = error instanceof WorkerProjectArgumentError;
  publish(
    {
      advisory: true,
      classification: wrongRoot ? 'usage' : stage,
      branches: [],
      error: {
        code: wrongRoot ? error.code : `tactic_probe_${stage}`,
        message: limitMathOutput(error instanceof Error ? error.message : String(error), 2000, 'head'),
        ...(wrongRoot && { recovery: `Use --worktree ${error.worktreeRoot} or --workspace ${error.projectRoot}.` }),
      },
    },
    brief,
  );
});
