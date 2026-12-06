import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ExecutionDeadline } from '../src/runtime/executionDeadline';

describe('execution time with human approval waits', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(1_000);
  });
  afterEach(() => vi.useRealTimers());

  it('excludes repeated waits and expires after the remaining execution time', async () => {
    const expire = vi.fn(),
      clock = new ExecutionDeadline(1_000, expire);
    await vi.advanceTimersByTimeAsync(200);
    clock.setWaiting(true);
    await vi.advanceTimersByTimeAsync(3_600_000);
    clock.setWaiting(true);
    expect(clock.remainingMs()).toBe(800);
    expect(clock.waitingMs()).toBe(3_600_000);
    expect(expire).not.toHaveBeenCalled();
    clock.setWaiting(false);
    await vi.advanceTimersByTimeAsync(300);
    clock.setWaiting(true);
    await vi.advanceTimersByTimeAsync(60_000);
    clock.setWaiting(false);
    await vi.advanceTimersByTimeAsync(499);
    expect(expire).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(expire).toHaveBeenCalledOnce();
    expect(clock.executionMs()).toBe(1_000);
    expect(clock.waitingMs()).toBe(3_660_000);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('cannot pause an exhausted allowance, and stopping while paused removes every timer', () => {
    const expire = vi.fn(),
      clock = new ExecutionDeadline(100, expire);
    // The clock can observe an exhausted allowance before its callback is serviced.
    const now = vi.spyOn(performance, 'now').mockReturnValueOnce(101);
    clock.setWaiting(true);
    now.mockRestore();
    expect(expire).toHaveBeenCalledOnce();
    expect(clock.waiting).toBe(false);
    expect(clock.remainingMs()).toBe(0);
    const waiting = new ExecutionDeadline(500, expire);
    waiting.setWaiting(true);
    vi.advanceTimersByTime(8_899);
    waiting.stop();
    expect(waiting.executionMs()).toBe(0);
    expect(waiting.waitingMs()).toBe(8_899);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('ignores wall clock jumps during both execution and approval waits', () => {
    const expire = vi.fn(),
      clock = new ExecutionDeadline(300, expire);
    vi.advanceTimersByTime(100);
    vi.setSystemTime(10_000);
    clock.setWaiting(true);
    vi.advanceTimersByTime(500);
    vi.setSystemTime(0);
    expect(clock.waitingMs()).toBe(500);
    expect(clock.remainingMs()).toBe(200);
    clock.setWaiting(false);
    vi.advanceTimersByTime(199);
    expect(expire).not.toHaveBeenCalled();
    expect(clock.executionMs()).toBe(299);
    vi.advanceTimersByTime(1);
    expect(expire).toHaveBeenCalledOnce();
  });

  it('keeps unlimited runs cancellable without scheduling an infinite timer', () => {
    const clock = new ExecutionDeadline(Infinity, vi.fn());
    clock.setWaiting(true);
    vi.setSystemTime(5_000);
    clock.setWaiting(false);
    expect(clock.remainingMs()).toBe(Infinity);
    expect(vi.getTimerCount()).toBe(0);
    clock.stop();
  });

  it('uses the full long execution allowance across a pause without expiring at the timer limit', async () => {
    const limitMs = 3_000_000_000;
    const expire = vi.fn(),
      clock = new ExecutionDeadline(limitMs, expire);
    await vi.advanceTimersByTimeAsync(125);
    expect(expire).not.toHaveBeenCalled();
    clock.setWaiting(true);
    await vi.advanceTimersByTimeAsync(limitMs);
    expect(expire).not.toHaveBeenCalled();
    expect(clock.remainingMs()).toBe(limitMs - 125);
    clock.setWaiting(false);
    await vi.advanceTimersByTimeAsync(limitMs - 126);
    expect(expire).not.toHaveBeenCalled();
    expect(clock.remainingMs()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(expire).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
  });
});
