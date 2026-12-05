import fs from 'node:fs';
import path from 'node:path';
import { DEFAULT_LEAN_LIBRARY_CACHE_ROOT } from '../math/leanCompilationCache';
import { prepareLeanDiagnosticOverrides, runLeanDiagnostics } from '../math/leanDiagnostics';
import { checkResolvedLeanToolchainReadiness } from '../math/leanToolchainReadiness';
import { prepareMathProofEnvironment, MATH_PROOF_ENVIRONMENT_ENV } from '../math/mathProofEnvironment';
import { DEFAULT_MATH_PROOF_ENVIRONMENT_CACHE_ROOT } from '../math/mathProofEnvironmentCache';
import { writeMathJsonDurable } from '../math/mathRuntimeIo';
import { assertMathCanonicalPath } from '../math/paths';
import type { RuntimeSolverModules } from './modules/runtime';
import type { SolverProblem } from './problem';

/** Check the runnable project before admitting a model turn. The caller owns the prepared environment on success. */
export async function prepareSolverLean(input: {
  problem: SolverProblem;
  project: string;
  sourcePackages?: string;
  env: NodeJS.ProcessEnv;
  signal: AbortSignal;
  deadlineAt: number;
  directory: string;
  cacheRoot?: string;
  checkStatement?: boolean;
  checkPreparedSources?: RuntimeSolverModules['M2']['checkPreparedSources'];
  emit: (event: string, details: Record<string, unknown>) => void;
}) {
  const { problem, project, sourcePackages, signal, deadlineAt, directory, emit } = input;
  let { env } = input;
  const readiness = checkResolvedLeanToolchainReadiness({ projectRoot: project, env, timeoutMs: 180_000 });
  writeMathJsonDurable(path.join(directory, 'toolchain-readiness.json'), readiness);
  if (readiness.status !== 'ready') {
    emit('preparation_failed', { workerId: 'solver', diagnostics: readiness.diagnostics });
    throw new Error('math_lean_toolchain_unavailable');
  }

  let proofEnvironment: Awaited<ReturnType<typeof prepareMathProofEnvironment>> | undefined;
  try {
    if (sourcePackages) {
      // Model-side paths must not change the proof environment cache identity on resume.
      const overrides = path.join(project, '.lake', 'package-overrides.json');
      assertMathCanonicalPath(overrides);
      fs.rmSync(overrides, { force: true });
      proofEnvironment = await prepareMathProofEnvironment(project, sourcePackages, {
        env,
        signal,
        deadlineAt,
        cacheRoot: input.cacheRoot || DEFAULT_MATH_PROOF_ENVIRONMENT_CACHE_ROOT,
        onProgress: phase => emit('proof_environment', { phase }),
      });
      env = { ...env, [MATH_PROOF_ENVIRONMENT_ENV]: proofEnvironment.environmentValue };
      prepareLeanDiagnosticOverrides(project);
    }

    const diagnosticInput = (files: readonly string[]) => ({
      projectRoot: project,
      files,
      env,
      signal,
      timeoutMs: deadlineAt - Date.now(),
    });
    const persistDiagnostic = (
      name: string,
      result: { exitCode: number | null; timedOut: boolean; stdout: string; stderr: string },
      code: string,
      fallback: string,
      rejection?: string,
    ) => {
      writeMathJsonDurable(path.join(directory, name + '-diagnostics.json'), result);
      if (result.exitCode === 0 && !result.timedOut && !rejection) return;
      emit('preparation_failed', {
        workerId: 'solver',
        timedOut: result.timedOut,
        diagnostics: (rejection || result.stderr || result.stdout || fallback).slice(0, 2000),
      });
      throw new Error(code);
    };

    const targets = [...new Set(problem.targets.map(target => target.proofPath))];
    const dependencies = await runLeanDiagnostics({
      ...diagnosticInput(targets),
      dependenciesOnly: true,
      excludedFiles: problem.ownedFiles,
      onProgress: file => emit('dependency_check', { workerId: 'solver', file }),
    });
    persistDiagnostic(
      'preparation',
      dependencies,
      'math_lean_dependencies_failed',
      'Lean dependency check did not finish.',
    );

    const checkSources = input.checkPreparedSources?.bind(undefined, problem.baseCommit) ?? runLeanDiagnostics;
    // Frozen library sources only become usable after Lean checks them without sorry.
    const frozenFiles = problem.frozenFiles;
    const files = Object.keys(frozenFiles ?? {});
    if (frozenFiles && files.length) {
      emit('library_pack_check', { files });
      const library = await checkSources({
        ...diagnosticInput(files),
        onProgress: file => emit('library_pack_check', { file }),
        sharedLibraryCache: { root: DEFAULT_LEAN_LIBRARY_CACHE_ROOT, files: frozenFiles },
        onSharedCache: (phase, file) => emit('library_pack_cache', { phase, ...(file ? { file } : {}) }),
      });
      const sorry =
        'messages' in library && library.messages?.find(message => /declaration uses '?sorry'?/u.test(message.message));
      persistDiagnostic(
        'library-pack',
        library,
        'math_library_pack_failed',
        'Library-pack check did not finish.',
        sorry ? `${sorry.file ?? ''} ${sorry.message}` : undefined,
      );
    }
    if (input.checkStatement) {
      const statement = await checkSources({
        ...diagnosticInput(targets),
        onProgress: file => emit('statement_check', { file }),
      });
      persistDiagnostic('statement', statement, 'math_statement_check_failed', 'Statement check did not finish.');
    }
    return { env, proofEnvironment, dependencies: dependencies.phases };
  } catch (error) {
    // A failed preparation still owns any mount it opened.
    try {
      await proofEnvironment?.dispose();
    } catch {
      // Keep the preparation failure as the reported cause.
    }
    throw error;
  }
}
