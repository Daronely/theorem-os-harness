import fs from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import type { MathAgentOptions } from '../runtime/agentSession';
import { LAKE_CONFIGURATION_FILES, mathLocalModuleBuildOrder } from '../math/mathConstructionSources';
import { inspectLeanSource } from '../math/leanSource';
import { mathDigest, readMathFile, readMathText } from '../math/mathRuntimeIo';
import type { SolverProblem } from './problem';

const digest = z.string().regex(/^[a-f0-9]{64}$/u);
const diagnosticSchema = z.object({
  schema: z.literal('theoremos.lean-diagnostics-latest.v1'),
  authority: z.literal('advisory-lean-process'),
  exitCode: z.number().int().nullable(),
  timedOut: z.boolean(),
  aborted: z.boolean(),
  sourceDigest: digest,
  environmentDigest: digest,
  requestedFiles: z.array(z.string()).min(1),
  sourceFiles: z.array(z.object({ file: z.string(), digest })).min(1),
  configuration: z.array(z.object({ file: z.string(), digest: digest.nullable() })),
});
const completionSchema = diagnosticSchema.extend({
  exitCode: z.literal(0),
  timedOut: z.literal(false),
  aborted: z.literal(false),
});
const progressSchema = diagnosticSchema.extend({
  blockingError: z.object({ file: z.string(), fingerprint: digest, attempt: z.string().uuid() }).optional(),
});

export type SingleSolverProofSubmission = { sourceDigest: string; environmentDigest: string };

/** Successful local diagnostics yield writing; only the host's later check can accept a proof. */
export class SingleSolverProofHandoff {
  readonly output: NonNullable<MathAgentOptions['completedOutput']>;
  private provisional?: SingleSolverProofSubmission;
  private pending?: { submission: SingleSolverProofSubmission; outputDigest: string };
  private submitted = new Set<string>();

  constructor(
    problem: SolverProblem,
    worktree: string,
    onReady: (submission: SingleSolverProofSubmission) => void,
    onStall?: (details: { file: string; failures: number; repeatedDiagnostic: boolean }) => void,
  ) {
    const project = path.join(worktree, problem.projectRelative);
    let streak:
      | { turnId: string; environment: string; file: string; fingerprint: string; count: number; warned: boolean }
      | undefined;
    this.output = {
      file: path.join(project, '.lake/lean-diagnostics-latest.json'),
      ...(onStall && {
        reviewIncomplete: (value, turnId) => {
          const parsed = progressSchema.safeParse(value);
          if (!parsed.success) return;
          const { exitCode, timedOut, aborted, environmentDigest, blockingError, sourceFiles } = parsed.data;
          if (aborted || timedOut) return;
          if (exitCode === 0) {
            streak = undefined;
            return;
          }
          if (!exitCode || !blockingError || !sourceFiles.some(file => file.file === blockingError.file)) return;
          const { file, fingerprint } = blockingError;
          const previous =
            streak?.turnId === turnId && streak.environment === environmentDigest && streak.file === file
              ? streak
              : undefined;
          const count = (previous?.count ?? 0) + 1;
          const repeatedDiagnostic = previous?.fingerprint === fingerprint;
          streak = {
            turnId,
            environment: environmentDigest,
            file,
            fingerprint,
            count,
            warned: previous?.warned ?? false,
          };
          if (streak.warned || (!repeatedDiagnostic && count < 3)) return;
          streak.warned = true;
          onStall({ file, failures: count, repeatedDiagnostic });
          const delivery =
            ' When moving a passing probe into a proof-only submission, keep its helper facts inside the original proof body.';
          return (
            (repeatedDiagnostic
              ? 'Lean returned the same blocking diagnostic on consecutive checks. Before another proof edit, isolate the failing step in a scratch probe and inspect the goal before and after one change. Choose the next proof step using that result.'
              : 'Lean checks have failed three times in the same file. Before another proof edit, identify the unresolved step and run one focused scratch probe that can distinguish your current approach from an alternative. Use the result to decide which approach to continue.') +
            delivery
          );
        },
      }),
      validate: value => {
        const diagnostic = completionSchema.parse(value);
        const identity = diagnostic.sourceDigest + ':' + diagnostic.environmentDigest;
        // A rejected candidate must be repaired before the same advisory result can yield another turn.
        if (this.submitted.has(identity)) throw new Error('math_single_solver_submission_already_checked');
        if (problem.targets.some(target => !diagnostic.requestedFiles.includes(target.proofPath)))
          throw new Error('math_single_solver_diagnostics_incomplete');
        const configuration = LAKE_CONFIGURATION_FILES.map(file => ({
          file,
          digest: fs.existsSync(path.join(project, file))
            ? mathDigest(readMathFile(path.join(project, file)).bytes)
            : null,
        }));
        const sourceFiles = mathLocalModuleBuildOrder(project, diagnostic.requestedFiles).map(({ file }) => ({
          file,
          digest: mathDigest(readMathFile(path.join(project, file)).bytes),
        }));
        const sourceDigest = mathDigest(
          JSON.stringify([
            configuration.map(item => item.digest ?? ''),
            sourceFiles.map(item => [item.file, item.digest]),
          ]),
        );
        if (
          diagnostic.sourceDigest !== sourceDigest ||
          JSON.stringify(diagnostic.configuration) !== JSON.stringify(configuration) ||
          JSON.stringify(diagnostic.sourceFiles) !== JSON.stringify(sourceFiles)
        )
          throw new Error('math_single_solver_diagnostics_stale');
        for (const file of problem.ownedFiles) {
          const inspected = inspectLeanSource(readMathText(path.join(project, file)));
          if (inspected.sorryCount || inspected.admitCount) throw new Error('math_single_solver_proof_incomplete');
        }
        this.provisional = { sourceDigest, environmentDigest: diagnostic.environmentDigest };
        onReady(this.provisional);
      },
      settled: outputDigest => {
        this.pending = outputDigest && this.provisional ? { submission: this.provisional, outputDigest } : undefined;
        this.provisional = undefined;
      },
    };
  }

  get pendingSubmission(): SingleSolverProofSubmission | undefined {
    return this.pending?.submission;
  }

  takeSubmission(): SingleSolverProofSubmission | undefined {
    const pending = this.pending;
    this.pending = undefined;
    if (!pending) return;
    // A writer descendant can still touch the diagnostic between turn settlement and process shutdown.
    try {
      if (mathDigest(readMathText(this.output.file, 2_000_000)) !== pending.outputDigest) return;
    } catch {
      return;
    }
    const { sourceDigest, environmentDigest } = pending.submission;
    this.submitted.add(sourceDigest + ':' + environmentDigest);
    return pending.submission;
  }
}
