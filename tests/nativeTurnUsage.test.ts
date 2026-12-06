import { describe, expect, it } from 'vitest';
import type { SolverRunState } from '../src/solver/archive';
import { ResearchUsage } from '../src/solver/researchUsage';
import { buildTokenBudget, initializeUsageAccounting } from '../src/solver/usageBudget';

const receipt = (inputTokens: number, outputTokens: number) => ({
  inputTokens,
  outputTokens,
  totalTokens: inputTokens + outputTokens,
});
function fixture(prior?: SolverRunState) {
  const state = prior ?? ({ turns: 0 } as SolverRunState);
  initializeUsageAccounting(state);
  const usage = new ResearchUsage({
    state,
    research: state,
    signal: new AbortController().signal,
    remainingMs: () => Infinity,
    changed: () => {
      state.tokenBudget = buildTokenBudget(100, [state]);
    },
    emit: () => {},
  });
  const open = (id: string) => {
    const callbacks = usage.bindSession(id, () => undefined);
    usage.sessionOpened({
      threadId: 'same-native-conversation',
      usageSource: 'native-thread-totals',
      run: async () => 'completed',
      close: async () => {},
      interrupt: async () => {},
    });
    return callbacks;
  };
  return { state, usage, open };
}

describe('native thread usage at the shared solver boundary', () => {
  it('keeps cumulative totals across same-conversation reopening and a serialized host restart', () => {
    const f = fixture(),
      first = f.open('process-1');
    f.usage.begin();
    f.usage.turnStarted('turn-1');
    first.onUsage(receipt(20, 5), { turnId: 'turn-1' });
    first.onUsage(receipt(20, 5), { turnId: 'turn-1' });
    f.usage.finish(true);
    f.usage.sessionClosed('process-1');
    const second = f.open('process-2');
    f.usage.begin();
    f.usage.turnStarted('turn-2');
    second.onUsage(receipt(23, 7), { turnId: 'turn-2' });
    f.usage.finish(true);
    expect(f.state.usage).toEqual(receipt(23, 7));
    const restored = fixture(JSON.parse(JSON.stringify(f.state)) as SolverRunState),
      third = restored.open('process-3');
    restored.usage.begin();
    restored.usage.turnStarted('turn-3');
    third.onUsage(receipt(83, 22), { turnId: 'turn-3' });
    restored.usage.finish(true);
    expect(restored.state.usage).toEqual(receipt(83, 22));
    expect(restored.state.tokenBudget).toMatchObject({
      status: 'exhausted',
      reportedTotalTokens: 105,
      usageComplete: true,
    });
    expect(restored.state.requestUsageAccounting).toBeUndefined();
  });

  it('applies a prior thread baseline to a new native thread', () => {
    const f = fixture(),
      callbacks = f.open('codex');
    f.state.usage = f.state.usageBeforeThread = { totalTokens: 20 };
    for (const [id, tokens] of [
      ['a', 10],
      ['b', 15],
    ] as const) {
      f.usage.begin();
      f.usage.turnStarted(id);
      callbacks.onUsage({ totalTokens: tokens }, { turnId: id });
      f.usage.finish(true);
    }
    expect(f.state.usage!.totalTokens).toBe(35);
    expect(f.state.tokenBudget!.usageComplete).toBe(true);
  });

  it.each(['missing', 'invalid', 'regressed', 'late'] as const)(
    'blocks finite dispatch with %s native usage without inventing zero consumption',
    kind => {
      const f = fixture(),
        callbacks = f.open('old');
      f.usage.begin();
      f.usage.turnStarted('a');
      if (kind === 'invalid') callbacks.onUsage({ totalTokens: -1 }, { turnId: 'a' });
      if (kind === 'regressed') {
        f.state.usage = receipt(5, 2);
        callbacks.onUsage(receipt(4, 2), { turnId: 'a' });
      }
      f.usage.finish(true);
      if (kind === 'late') {
        f.usage.sessionClosed('old');
        f.open('new');
        callbacks.onUsage(receipt(4, 2), { turnId: 'a' });
      }
      expect(f.state.tokenBudget).toMatchObject({ status: 'usage-unavailable', usageComplete: false });
      expect(f.state.usage?.totalTokens).toBe(kind === 'regressed' ? 7 : undefined);
    },
  );

  it('retains reported consumption and marks accounting incomplete after a failed native turn', () => {
    const f = fixture(),
      callbacks = f.open('native');
    f.usage.begin();
    f.usage.turnStarted('failed');
    callbacks.onUsage(receipt(6, 3), { turnId: 'failed' });
    f.usage.finish(false);
    expect(f.state.tokenBudget).toMatchObject({ reportedTotalTokens: 9, usageComplete: false });
  });
});
