import { describe, expect, it, vi } from 'vitest';
import type { MathAgentSession } from '../src/runtime/agentSession';
import { stopProofWriter } from '../src/solver/proofWriter';

type Stop = Awaited<ReturnType<NonNullable<MathAgentSession['stopForFreeze']>>>;
const unsettled: Stop = { status: 'unconfirmed', reason: 'turn-not-settled' };

function writer(stops: Stop[], close: () => Promise<void> = async () => {}) {
  const stopForFreeze = vi.fn(async () => stops.shift() ?? unsettled);
  const record: { writerStopUnconfirmed?: { at: number; reason: string } } = {};
  const saved: (typeof record.writerStopUnconfirmed)[] = [];
  const events: string[] = [];
  const closeSpy = vi.fn(close);
  const input = {
    session: { stopForFreeze } as unknown as MathAgentSession,
    record,
    workerId: 'lead',
    close: closeSpy,
    save: () => {
      saved.push(record.writerStopUnconfirmed && { ...record.writerStopUnconfirmed });
    },
    deferred: (reason: string) => events.push('deferred:' + reason),
    confirmed: (reason: string) => events.push('confirmed:' + reason),
  };
  return { input, record, saved, events, stopForFreeze, close: closeSpy };
}

describe('stopProofWriter', () => {
  it('closes a settled writer once without quarantine', async () => {
    const w = writer([{ status: 'stopped' }]);
    await stopProofWriter(w.input);
    expect(w.close).toHaveBeenCalledOnce();
    expect(w.stopForFreeze).toHaveBeenCalledOnce();
    expect(w.events).toEqual([]);
    expect(w.saved).toEqual([]);
  });

  it('accepts a writer confirmed stopped after close cancels its pending work', async () => {
    const w = writer([unsettled, { status: 'stopped' }]);
    await stopProofWriter(w.input);
    expect(w.close).toHaveBeenCalledOnce();
    expect(w.events).toEqual(['deferred:turn-not-settled', 'confirmed:turn-not-settled']);
    // The quarantine is durable while shutdown runs and cleared only after confirmation.
    expect(w.saved[0]).toMatchObject({ reason: 'turn-not-settled' });
    expect(w.saved.at(-1)).toBeUndefined();
    expect(w.record.writerStopUnconfirmed).toBeUndefined();
  });

  it('keeps the quarantine when the writer is still unconfirmed after close', async () => {
    const w = writer([unsettled, { status: 'unconfirmed', reason: 'shutdown-failed' }]);
    await expect(stopProofWriter(w.input)).rejects.toThrow('math_writer_stop_unconfirmed:lead:turn-not-settled');
    expect(w.record.writerStopUnconfirmed).toMatchObject({ reason: 'turn-not-settled' });
    expect(w.events).toEqual(['deferred:turn-not-settled']);
  });

  it('does not trust a second answer when close itself failed', async () => {
    const w = writer([unsettled, { status: 'stopped' }], async () => {
      throw new Error('close failed');
    });
    await expect(stopProofWriter(w.input)).rejects.toThrow('math_writer_stop_unconfirmed:lead:turn-not-settled');
    expect(w.stopForFreeze).toHaveBeenCalledOnce();
    expect(w.record.writerStopUnconfirmed).toMatchObject({ reason: 'turn-not-settled' });
  });

  it('treats a throwing confirmation as unconfirmed', async () => {
    const w = writer([]);
    w.stopForFreeze.mockRejectedValue(new Error('rpc closed'));
    await expect(stopProofWriter(w.input)).rejects.toThrow('math_writer_stop_unconfirmed:lead:shutdown-failed');
  });
});
