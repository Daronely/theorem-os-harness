#!/usr/bin/env bun
import { parseArgs } from 'node:util';
import fs from 'node:fs';
import path from 'node:path';
import { runLeanDiagnostics } from '../../src/math/leanDiagnostics';
import { parseLeanDiagnosticOutput, renderLeanDiagnosticMessage } from '../../src/math/leanDiagnosticMessages';
import { checkLeanType } from '../../src/math/leanTypeDiagnostics';
import { readMathJson } from '../../src/math/mathRuntimeIo';
import { assertSolverProjectSources, SolverSourceError, type SolverSourceConstraints } from '../../src/solver/problem';
import {
  currentWorkerProject,
  defaultWorkerWorktree,
  normalizeWorkerProjectFile,
  WorkerProjectArgumentError,
} from '../../src/solver/workerProject';
import { checkLeanEnvironmentHealth, leanEnvironmentFailure } from '../../src/math/leanEnvironmentHealth';
import { assertMathConstructionSources } from '../../src/math/mathConstructionSources';
import { teamEvidenceRefSchema } from '../../src/solver/agentTeamEvidenceRef';

let stage: 'usage' | 'project' | 'source' | 'diagnostics' = 'usage';
let usageExitCode = 1;
let project: string | undefined;
let compilationAttempted = false;
let brief = false;
const briefDetails: string[] = [];
const publish = <
  T extends { classification: string; error?: { code: string; message: string; file?: string; recovery?: string } },
>(
  result: T,
  exitCode: number,
) => {
  if (brief) {
    const { error } = result;
    console.log(
      [
        `check-lean: ${result.classification} (exit ${exitCode})`,
        ...(error ? [`${error.file ? `${error.file}: ` : ''}${error.code}: ${error.message}`, error.recovery] : []),
        ...briefDetails,
      ]
        .filter(Boolean)
        .join('\n'),
    );
  } else console.log(JSON.stringify(result));
  process.exitCode = exitCode;
};
const quote = (value: string) => "'" + value.replaceAll("'", "'\\''") + "'";

async function main() {
  const args = process.argv.slice(2);
  if (args[0] === 'check-lean') args.shift();
  const { values } = parseArgs({
    args,
    options: {
      workspace: { type: 'string' },
      worktree: { type: 'string' },
      file: { type: 'string', multiple: true },
      brief: { type: 'boolean' },
      type: { type: 'string' },
      context: { type: 'string' },
      expression: { type: 'string' },
      candidate: { type: 'string' },
      'timeout-seconds': { type: 'string', default: '0' },
      health: { type: 'boolean' },
      help: { type: 'boolean' },
    },
  });
  brief = Boolean(values.brief);
  if (values.help)
    console.log(
      'Usage: theorem-os check-lean [--workspace DIR | --worktree ROOT] --file FILE [--brief] [--file FILE --timeout-seconds N]\n' +
        '--workspace is the Lean project directory. --worktree reads .scratch/worker-project.json and defaults to the current directory when that file is present.\n' +
        '--file is relative to the Lean project, e.g. Submission.lean. Worktree mode also accepts the project prefix, e.g. generated/problem/Submission.lean.\n' +
        "Give each temporary Lean probe its own path under the Lean project's .scratch/tmp/ and pass that path to --file.\n" +
        'Use --brief for plain file diagnostics with positions, goals and the full diagnostic index.\n' +
        'Optional: --type TYPE --context DECLARATION elaborates one closed type in a proof-erased snapshot of the single --file context.\n' +
        'Add --expression TERM to check one selected closed application against that type. Local theorem bodies are erased; this is advisory sufficiency, not proof acceptance.\n' +
        'Use --health instead of --file to verify the current namespace, sealed lease and pinned compiler without compiling sources.\n' +
        'Optional: --candidate REF tags a saved single-file probe with a stored evidence reference such as research:ID. The tag is advisory metadata in the diagnostic output.\n' +
        'Checks saved sources against pinned packages. Timeout 0 waits until completion. Diagnostics and type elaboration are advisory, not proof acceptance.',
    );
  else {
    if (
      brief &&
      (values.health || values.type !== undefined || values.context !== undefined || values.expression !== undefined)
    )
      throw new Error('--brief applies only to ordinary --file checks');
    const timeout = Number(values['timeout-seconds']);
    const omittedLocation = values.workspace === undefined && values.worktree === undefined;
    const worktree = omittedLocation ? defaultWorkerWorktree() : values.worktree;
    if (
      Boolean(values.workspace) === Boolean(worktree) ||
      (!values.health && !values.file?.length) ||
      !Number.isSafeInteger(timeout) ||
      timeout < 0
    ) {
      if (omittedLocation && !worktree) usageExitCode = 2;
      throw new Error(
        'Exactly one of --workspace/--worktree, --file (or --health) and a nonnegative --timeout-seconds are required',
      );
    }
    if (
      values.health &&
      (values.file?.length ||
        values.type !== undefined ||
        values.context !== undefined ||
        values.expression !== undefined)
    )
      throw new Error('--health checks the environment only; omit --file, --type, --context and --expression');
    if (
      (values.type !== undefined || values.context !== undefined) &&
      (!values.type || !values.context || values.file?.length !== 1)
    )
      throw new Error('--type requires --context and exactly one --file');
    if (values.expression !== undefined && !values.type) throw new Error('--expression requires --type and --context');
    if (
      values.candidate !== undefined &&
      (values.file?.length !== 1 ||
        values.type !== undefined ||
        !teamEvidenceRefSchema.safeParse(values.candidate).success)
    )
      throw new Error('--candidate requires a team evidence reference and one saved --file probe');
    stage = 'project';
    const projectRoot = values.workspace ? fs.realpathSync(values.workspace) : currentWorkerProject(worktree!);
    project = projectRoot;
    stage = 'source';
    const files = (values.file ?? []).map(file =>
      worktree ? normalizeWorkerProjectFile(worktree, projectRoot, file) : file,
    );
    const constraints = path.join(project, '.lake/source-constraints.json');
    if (!values.health && fs.existsSync(constraints))
      assertSolverProjectSources(readMathJson(constraints) as SolverSourceConstraints, project);
    if (!values.health) assertMathConstructionSources(project, files);
    const controller = new AbortController();
    const abort = () => controller.abort();
    process.once('SIGINT', abort);
    process.once('SIGTERM', abort);
    let result;
    const shared = {
      projectRoot: project,
      timeoutMs: timeout === 0 ? Infinity : timeout * 1000,
      signal: controller.signal,
      onProgress: (file: string) => {
        compilationAttempted = true;
        if (!brief) console.error(JSON.stringify({ event: 'lean_check_started', file }));
      },
    };
    try {
      const health = await checkLeanEnvironmentHealth(shared);
      if (values.health || health.status !== 'ready') return publish(health, health.exitCode);
      stage = 'diagnostics';
      result = values.type
        ? await checkLeanType({
            ...shared,
            file: files[0],
            type: values.type,
            context: values.context!,
            expression: values.expression,
          })
        : await runLeanDiagnostics({
            ...shared,
            files,
            ...(brief && {
              onLockProgress: () => {},
              onCompilerOutput: (stdout: string, stderr: string) => {
                for (const stream of [stdout, stderr]) {
                  const { messages, unlocated } = parseLeanDiagnosticOutput(stream);
                  for (const message of messages) {
                    const line = renderLeanDiagnosticMessage(message);
                    briefDetails.push(
                      message.severity === 'warning' && line.length > 480
                        ? line.slice(0, 480) + '… [see diagnostics]'
                        : line,
                    );
                  }
                  briefDetails.push(...unlocated);
                }
              },
            }),
          });
    } finally {
      process.removeListener('SIGINT', abort);
      process.removeListener('SIGTERM', abort);
    }
    const startupFailed = !result.timedOut && !result.aborted && 'started' in result && result.started === false;
    if (brief && 'diagnosticArtifacts' in result) {
      // A startup failure already reports stderr through its structured infrastructure error.
      const startupDetail = startupFailed ? briefDetails.lastIndexOf(result.stderr.trimEnd()) : -1;
      if (startupDetail !== -1) briefDetails.splice(startupDetail, 1);
      if (result.stderr.startsWith('math_diagnostics_source_changed:')) briefDetails.push(result.stderr);
      if (values.candidate) briefDetails.push(`candidate: ${values.candidate} (${files[0]})`);
      if (result.diagnosticArtifacts.some(artifact => artifact.captureComplete === false))
        briefDetails.push('Compiler output capture was truncated.');
      briefDetails.push(`diagnostics: ${path.join(project, '.lake/lean-diagnostics-latest.json')}`);
    }
    publish(
      {
        ...result,
        classification: result.timedOut
          ? 'timeout'
          : result.aborted
            ? 'cancelled'
            : result.exitCode === 0
              ? 'success'
              : startupFailed
                ? 'infrastructure'
                : 'lean',
        ...(values.candidate && { candidate: { ref: values.candidate, file: files[0] } }),
        ...(startupFailed
          ? {
              status: 'infrastructure-error',
              leanStarted: false,
              error: leanEnvironmentFailure(
                'toolchain',
                new Error(result.stderr || 'Lean compiler process did not start'),
              ),
            }
          : {}),
      },
      result.timedOut ? 124 : (result.exitCode ?? 1),
    );
  }
}
void main().catch(async error => {
  if (error instanceof WorkerProjectArgumentError)
    return publish(
      {
        status: 'usage-error',
        classification: 'usage',
        exitCode: 1,
        timedOut: false,
        leanStarted: false,
        error: {
          code: error.code,
          message: error.message,
          recovery:
            `Use check-lean --worktree ${quote(error.worktreeRoot)} --file 'OWNED_FILE.lean', or ` +
            `check-lean --workspace ${quote(error.projectRoot)} --file 'OWNED_FILE.lean'. ` +
            'File paths are relative to the Lean project, without its prefix.',
        },
      },
      1,
    );
  if (stage === 'diagnostics' && project) {
    const health = await checkLeanEnvironmentHealth({ projectRoot: project });
    if (health.status !== 'ready') return publish({ ...health, leanStarted: compilationAttempted ? null : false }, 1);
  }
  const message = error instanceof Error ? error.message : 'math_diagnostics_failed';
  if (stage === 'project')
    return publish(
      {
        status: 'infrastructure-error',
        classification: 'infrastructure',
        exitCode: 1,
        timedOut: false,
        leanStarted: false,
        error: leanEnvironmentFailure('project', error),
      },
      1,
    );
  const exitCode = stage === 'usage' ? usageExitCode : 1;
  publish(
    {
      status:
        stage === 'usage'
          ? 'usage-error'
          : error instanceof SolverSourceError || stage === 'source'
            ? 'source-error'
            : 'diagnostics-error',
      classification:
        stage === 'usage' ? 'usage' : error instanceof SolverSourceError || stage === 'source' ? 'source' : 'tooling',
      exitCode,
      timedOut: false,
      leanStarted: compilationAttempted ? null : false,
      error: {
        code: error instanceof SolverSourceError ? error.message : 'math_diagnostics_failed',
        message,
        ...(stage === 'source' && project
          ? {
              recovery:
                `Inspect the requested saved sources and their imports in ${quote(project)}. ` +
                '--file paths are relative to this Lean project; do not repeat the project directory prefix. ' +
                `Save temporary probes under ${quote(path.join(project, '.scratch/tmp'))} and use --file '.scratch/tmp/Probe.lean'. ` +
                `For example: check-lean --workspace ${quote(project)} --file 'Submission.lean'.`,
            }
          : {}),
        ...(error instanceof SolverSourceError ? { file: error.proofPath, recovery: error.recovery } : {}),
      },
    },
    exitCode,
  );
});
