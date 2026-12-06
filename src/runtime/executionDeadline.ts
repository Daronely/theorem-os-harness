import { scheduleMathTimeout } from '../math/mathTimers';

// Execution and waiting durations are stored as whole milliseconds in run records.
const monotonicMs = () => Math.floor(performance.now());

/** A finite execution allowance that excludes time explicitly spent waiting for a person. */
export class ExecutionDeadline {
  private cancelTimer?: () => void;
  private activeSince = monotonicMs();
  private usedMs = 0;
  private waitedMs = 0;
  private waitingSince?: number;
  private stopped = false;

  constructor(
    private readonly limitMs: number,
    private readonly expire: () => void,
  ) {
    this.arm();
  }

  get waiting() {
    return this.waitingSince !== undefined;
  }
  executionMs() {
    return this.usedMs + (this.stopped || this.waiting ? 0 : monotonicMs() - this.activeSince);
  }
  waitingMs() {
    return this.waitedMs + (this.waitingSince === undefined ? 0 : monotonicMs() - this.waitingSince);
  }
  remainingMs() {
    return Math.max(0, this.limitMs - this.executionMs());
  }

  setWaiting(waiting: boolean) {
    if (this.stopped || waiting === this.waiting) return;
    const now = monotonicMs();
    if (waiting) {
      this.usedMs += now - this.activeSince;
      this.cancelTimer?.();
      // A late pause must not revive an execution allowance that already ran out.
      if (this.usedMs >= this.limitMs) {
        this.stopped = true;
        this.expire();
        return;
      }
      this.waitingSince = now;
    } else {
      this.waitedMs += now - this.waitingSince!;
      this.waitingSince = undefined;
      this.activeSince = now;
      this.arm();
    }
  }

  stop() {
    if (this.stopped) return;
    this.usedMs = this.executionMs();
    this.waitedMs = this.waitingMs();
    this.waitingSince = undefined;
    this.stopped = true;
    this.cancelTimer?.();
  }

  private arm() {
    this.cancelTimer = scheduleMathTimeout(() => {
      this.stop();
      this.expire();
    }, this.remainingMs());
  }
}
