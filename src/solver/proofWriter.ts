import type { MathAgentSession } from '../runtime/agentSession';
import type { SolverRunState } from './archive';
import { confirmHarnessProcessStopped } from '../runtime/harnessProcess';

/** Refuse to reuse a proof workspace while its previous writer may still be running. */
export function assertProofWriterStopped(state: Pick<SolverRunState, 'writerProcess' | 'writerStopUnconfirmed'>) {
  if (state.writerStopUnconfirmed) throw new Error('math_writer_stop_unconfirmed:lead');
  if (state.writerProcess && confirmHarnessProcessStopped(state.writerProcess).status !== 'stopped')
    throw new Error('math_writer_stop_unconfirmed:lead:previous-process-active');
}

/** Opening can fail before the caller has a session to stop. */
export function recordUnconfirmedWriterStartup(
  record: Pick<SolverRunState, 'writerStopUnconfirmed'>,
  error: unknown,
  save: () => void,
): boolean {
  if (!(error instanceof Error) || error.message !== 'math_codex_startup_shutdown_unconfirmed') return false;
  record.writerStopUnconfirmed = { at: Date.now(), reason: error.message };
  save();
  return true;
}

/** Confirm that every writer has stopped before any caller freezes proof sources. */
export async function stopProofWriter(input: {
  session: MathAgentSession;
  record: Pick<SolverRunState, 'writerStopUnconfirmed'>;
  workerId: string;
  close: () => Promise<void>;
  save: () => void;
  deferred: (reason: string) => void;
  /** The writer was confirmed stopped only after `close` cancelled its pending work. */
  confirmed?: (reason: string) => void;
}): Promise<void> {
  const stopped = await confirmStopped(input.session);
  if (stopped?.status !== 'stopped') {
    const reason = stopped?.reason ?? 'writer-stop-confirmation-unavailable';
    // Persist the quarantine before closing, so a crash during shutdown cannot reuse a live writer.
    input.record.writerStopUnconfirmed = { at: Date.now(), reason };
    input.deferred(reason);
    input.save();
    let closed = true;
    try {
      await input.close();
    } catch {
      closed = false; /* Persisted quarantine controls subsequent reuse. */
    }
    // An interrupted turn can leave host callbacks pending. Closing cancels them and
    // stops the process, so ask again instead of failing a writer that has stopped.
    if (closed && (await confirmStopped(input.session))?.status === 'stopped') {
      input.record.writerStopUnconfirmed = undefined;
      input.save();
      input.confirmed?.(reason);
      return;
    }
    throw new Error('math_writer_stop_unconfirmed:' + input.workerId + ':' + reason);
  }
  await input.close();
}

async function confirmStopped(session: MathAgentSession) {
  try {
    return await session.stopForFreeze?.();
  } catch {
    return { status: 'unconfirmed', reason: 'shutdown-failed' } as const;
  }
}
