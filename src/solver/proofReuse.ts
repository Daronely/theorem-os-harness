import { nativeProcess } from '../math/nativeProcess';
import fs from 'node:fs';
import path from 'node:path';
import { canonicalMathJson, mathDigest } from '../math/mathRuntimeIo';
import { resolveMathProofEnvironment } from '../math/mathProofEnvironment';
import { resolveMathematicsRuntimeEnvironment } from '../math/mathRuntimeEnvironment';
import { isMathFoundationalLeanAxiom } from '../math/contracts';
import { LAKE_CONFIGURATION_FILES } from '../math/mathConstructionSources';
import { parseLeanDiagnosticOutput } from '../math/leanDiagnosticMessages';
import { LEAN_MEMORY_LIMIT_ERROR, LEAN_STACK_LIMIT_ERROR, type MathematicsVerifierBatchResult } from '../math/verifier';

/** Mutable search paths cannot establish that the same Lean input was checked. */
export function proofReuseEnvironment(
  projectRoot: string,
  env: NodeJS.ProcessEnv,
): {
  env: NodeJS.ProcessEnv;
  digest?: string;
  reusable: boolean;
} {
  let runtime = env;
  try {
    runtime = resolveMathematicsRuntimeEnvironment(env);
    const sealed = resolveMathProofEnvironment(projectRoot, runtime);
    const packages = fs.lstatSync(path.join(projectRoot, '.lake', 'packages'), { throwIfNoEntry: false });
    if (
      runtime.LEAN_PATH?.trim() ||
      runtime.LEAN_SYSROOT?.trim() ||
      (!sealed && (packages || runtime.DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS?.trim()))
    )
      return { env: runtime, reusable: false };
    const configuration = LAKE_CONFIGURATION_FILES.map(file => {
      // A validated seal supplies sandbox-generated overrides, independent of source worktree paths.
      if (sealed && file === '.lake/package-overrides.json') return [file, null];
      try {
        return [file, mathDigest(fs.readFileSync(path.join(projectRoot, file)))];
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') return [file, null];
        throw error;
      }
    });
    return {
      env: runtime,
      reusable: true,
      digest: mathDigest(
        canonicalMathJson({ environment: runtime, packages: sealed?.identity ?? null, configuration }),
      ),
    };
  } catch {
    // Cache preparation cannot replace the verifier's own environment checks.
    return { env: runtime, reusable: false };
  }
}

export const proofVerificationDigest = (verification: MathematicsVerifierBatchResult): string =>
  mathDigest(canonicalMathJson(verification));

/** Use the same raw/JSON diagnostic formats as the local Lean tools. */
export const hasLeanSourceDiagnostic = (output: string): boolean =>
  parseLeanDiagnosticOutput(output).messages.some(
    message =>
      message.severity === 'error' &&
      message.file?.endsWith('.lean') &&
      message.line !== undefined &&
      message.column !== undefined,
  );

/** Omit events and unrelated receipt fields from the native decision input. */
export function verificationFailureInput({ status, targetCommit, results }: MathematicsVerifierBatchResult) {
  return {
    status,
    targetCommit,
    results: results.map(
      ({
        status,
        targetCommit,
        error,
        stdoutPreview,
        stderrPreview,
        sorryCount,
        admitCount,
        axioms,
        cleanupError,
      }) => ({
        status,
        targetCommit,
        error,
        stdoutPreview,
        stderrPreview,
        sorryCount,
        admitCount,
        axioms,
        cleanupError,
      }),
    ),
  };
}

/** A batch can aggregate to failed while another target timed out or was blocked. */
export function hasDeterministicLeanFailure(verification: MathematicsVerifierBatchResult): boolean {
  if (nativeProcess) return nativeProcess.deterministicLeanFailure(verificationFailureInput(verification));
  return (
    verification.status === 'failed' &&
    verification.results.some(result => result.status === 'failed') &&
    verification.results.every(result => {
      const output = `${result.error || ''}\n${result.stdoutPreview || ''}\n${result.stderrPreview || ''}`;
      const sourceRejection =
        ((result.error === 'Proof source contains sorry or admit.' ||
          result.error === 'Helper source contains sorry or admit.') &&
          ((Number.isSafeInteger(result.sorryCount) && result.sorryCount > 0) ||
            (Number.isSafeInteger(result.admitCount) && result.admitCount > 0))) ||
        Boolean(
          result.axioms?.length &&
          result.error === `Proof source declares explicit axioms: ${result.axioms.join(', ')}.`,
        ) ||
        Boolean(
          result.error?.startsWith('Theorem depends on non-foundational Lean axioms: ') &&
          result.axioms?.some(axiom => !isMathFoundationalLeanAxiom(axiom)),
        );
      // Invocation failures are bound by status and error; Lean text may name a variable "timeout".
      return (
        result.targetCommit === verification.targetCommit &&
        !result.cleanupError &&
        (result.status === 'kernel_verified' ||
          (result.status === 'failed' &&
            (sourceRejection ||
              ((!result.error || /^Lean exited with status 1\.?$/u.test(result.error.trim())) &&
                hasLeanSourceDiagnostic(output)))))
      );
    })
  );
}

/** Lean itself reported exhausting a fixed sandbox limit; a batch failure does not identify one member. */
export function hasLeanResourceLimitFailure(verification: MathematicsVerifierBatchResult): boolean {
  if (nativeProcess) return nativeProcess.leanResourceLimitFailure(verificationFailureInput(verification));
  return (
    verification.status === 'failed' &&
    verification.results.some(
      result =>
        result.status === 'failed' &&
        result.targetCommit === verification.targetCommit &&
        !result.cleanupError &&
        (result.error === LEAN_MEMORY_LIMIT_ERROR || result.error === LEAN_STACK_LIMIT_ERROR),
    )
  );
}
