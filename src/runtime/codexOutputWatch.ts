import fs from 'node:fs';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { mathDigest, readMathText } from '../math/mathRuntimeIo';
import { assertMathCanonicalPath, isMathPathWithin } from '../math/paths';
import type { MathAgentOptions, MathAgentSession } from './agentSession';
import type { CodexMessage, CodexRpc } from './codexRpc';

const maxOutputBytes = 2_000_000;

/** Watches each turn's output. Invalid bytes receive repair feedback at most once per session. */
export function createCodexOutputWatch(input: {
  output: NonNullable<MathAgentOptions['completedOutput']>;
  workspace: string;
  isolatedWorkspace?: string;
  signal?: AbortSignal;
  usesRequestReceipts: boolean;
  request: CodexRpc['request'];
  notify: NonNullable<MathAgentSession['notify']>;
  phase(): 'running' | 'stopping' | 'settled';
}) {
  const { output, workspace, isolatedWorkspace, signal, usesRequestReceipts, request, notify, phase } = input;
  const reportedInvalidOutputs = new Set<string>();
  return async function watchTurn(
    checkpointed: () => boolean,
    reject: (error: Error) => void,
    turnSignal: AbortSignal,
  ) {
    const file = path.resolve(output.file);
    const parent = path.dirname(file);
    if (isolatedWorkspace && !isMathPathWithin(workspace, file))
      throw new Error('math_codex_output_watch_outside_workspace');
    assertMathCanonicalPath(parent);
    fs.mkdirSync(parent, { recursive: true });
    assertMathCanonicalPath(parent);
    const nativeFile = isolatedWorkspace ? path.join(isolatedWorkspace, path.relative(workspace, file)) : file;
    const watchId = randomUUID();
    // Watch the parent before starting the writer. Atomic writes replace the file's inode.
    const watched = await request('fs/watch', { watchId, path: path.dirname(nativeFile) }, turnSignal);
    if (typeof watched.path !== 'string' || !path.isAbsolute(watched.path))
      throw new Error('math_codex_output_watch_path_missing');
    const watchedFile = path.join(watched.path, path.basename(nativeFile));

    let reviewedDigest: string | undefined;
    if (output.reviewIncomplete) {
      try {
        reviewedDigest = mathDigest(readMathText(file, maxOutputBytes));
      } catch {
        // A prior diagnostic is optional. Only review new output from this turn.
      }
    }
    let turn: { id: string; stopAfterRequests(): void } | undefined;
    let submittedDigest: string | undefined;
    let feedbackPending = false;
    return {
      close: () => request('fs/unwatch', { watchId }),
      matches: (params: CodexMessage) =>
        params.watchId === watchId && Array.isArray(params.changedPaths) && params.changedPaths.includes(watchedFile),
      bind: (id: string, stopAfterRequests: () => void) => {
        turn = { id, stopAfterRequests };
      },
      get digest() {
        return submittedDigest;
      },
      check(mode: 'accept' | 'review' | 'watch' | 'settled' = 'accept') {
        if (!turn || signal?.aborted) return;
        const settled = mode === 'settled';
        if (!settled && (submittedDigest || checkpointed())) return;
        const { id, stopAfterRequests } = turn;
        let text: string, value: unknown;
        try {
          text = readMathText(output.file, maxOutputBytes);
          // Once accepted, compare bytes after settlement without invoking the validator again.
          if (submittedDigest) {
            if (mathDigest(text) !== submittedDigest) submittedDigest = undefined;
            return;
          }
          value = JSON.parse(text);
        } catch {
          if (settled) submittedDigest = undefined;
          return; // Missing, partial or unsafe files are not submissions.
        }
        try {
          output.validate(value);
        } catch (error) {
          if (phase() !== 'running' || (mode !== 'watch' && mode !== 'review')) return;
          const digest = mathDigest(text);
          if (output.reviewIncomplete && digest !== reviewedDigest) {
            reviewedDigest = digest;
            const message = output.reviewIncomplete(value, id);
            if (message)
              void notify(message, usesRequestReceipts ? { waitForRequest: true } : { mode: 'advisory' }).catch(
                () => {},
              );
          }
          if (
            mode !== 'watch' ||
            !output.validationFeedback ||
            phase() !== 'running' ||
            feedbackPending ||
            reportedInvalidOutputs.has(digest)
          )
            return;
          reportedInvalidOutputs.add(digest);
          let message: string;
          try {
            message = output.validationFeedback(error, { text, turnId: id });
          } catch (cause) {
            reject(cause instanceof Error ? cause : new Error('math_codex_validation_feedback_failed'));
            return;
          }
          feedbackPending = true;
          void notify(message)
            .catch(() => {})
            .finally(() => {
              feedbackPending = false;
            });
          return;
        }
        submittedDigest = mathDigest(text);
        // Keep the receipt of an admitted model request before interrupting the writer.
        if (phase() !== 'settled') stopAfterRequests();
      },
    };
  };
}
