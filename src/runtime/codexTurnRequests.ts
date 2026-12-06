import type { MathAgentSession } from './agentSession';
import type { CodexRpc } from './codexRpc';
import type { ModelRequestGate } from './modelRequest';

type NotificationFence = { promise: Promise<void>; release(): void; steered: boolean };

/** Coordinates request receipts and notices that need a boundary between paid requests. */
export function createCodexTurnRequests(input: {
  upstream?: ModelRequestGate;
  running(): boolean;
  noticeTurn(): string | undefined;
  toolsBusy(): boolean;
  checkpoint(): boolean | undefined;
  reviewIncomplete: boolean;
  checkOutput(mode?: 'review'): void;
  request: CodexRpc['request'];
}) {
  const activeRequests = new Set<object>();
  let requestTurn = 0;
  let notificationFence: NotificationFence | undefined;
  let drain: { promise: Promise<void>; resolve(): void } | undefined;
  const requestGate: ModelRequestGate = identity => {
    // A tool can submit and immediately request more model work before fs/changed arrives.
    // Inspect that file synchronously before admitting another paid request.
    if (input.running()) input.checkOutput();
    input.checkpoint();
    if (!input.running()) return { allowed: false, reason: 'math_model_request_stopped' };
    const admission = input.upstream?.(identity) ?? { allowed: true as const, settle: () => {} };
    if (!admission.allowed) return admission;
    const request = {};
    activeRequests.add(request);
    return {
      allowed: true,
      settle: receipt => {
        if (!activeRequests.delete(request)) return;
        try {
          admission.settle(receipt);
        } finally {
          if (!activeRequests.size) drain?.resolve();
          flushNotifications();
        }
      },
    };
  };
  requestGate.beforeRequest = async signal => {
    const turn = requestTurn;
    const assertCurrentTurn = () => {
      signal.throwIfAborted();
      if (turn !== requestTurn || !input.running()) throw new Error('math_codex_notification_turn_settled');
    };
    assertCurrentTurn();
    if (input.checkpoint()) throw new Error('math_codex_turn_checkpoint');
    const fences = new Set<NotificationFence>();
    if (notificationFence) fences.add(notificationFence);
    await input.upstream?.beforeRequest?.(signal);
    assertCurrentTurn();
    // The next request can arrive before the file watcher reports a completed Lean check.
    if (input.reviewIncomplete) input.checkOutput('review');
    if (input.running() && [...notices].some(notice => notice.waitForRequest)) {
      // A settled response may still be executing its submission tool. The next
      // request proves those tools have finished; prefer their valid output to steer.
      if (!input.reviewIncomplete) input.checkOutput();
      const fence = flushNotifications(true);
      if (fence) fences.add(fence);
    }
    // A subsequent HTTP request may already be queued when steer is sent. Keep it outside
    // provider admission until Codex acknowledges the notice, so steer cannot cancel paid work.
    while (notificationFence) {
      signal.throwIfAborted();
      const fence = notificationFence;
      fences.add(fence);
      await new Promise<void>((resolve, reject) => {
        const abort = () => {
          signal.removeEventListener('abort', abort);
          reject(signal.reason ?? new Error('math_codex_request_aborted'));
        };
        signal.addEventListener('abort', abort, { once: true });
        void fence.promise.then(() => {
          signal.removeEventListener('abort', abort);
          resolve();
        });
      });
    }
    assertCurrentTurn();
    // This request predates the delivered instructions. Stdio acknowledgement can
    // beat its HTTP cancellation; only a new request can carry the updated context.
    if ([...fences].some(fence => fence.steered)) throw new Error('math_codex_notification_request_superseded');
  };
  type Notice = {
    message: string;
    waitForRequest: boolean;
    resolve(): void;
    reject(error: Error): void;
  };
  const notices = new Set<Notice>();
  let notificationFlush: NodeJS.Immediate | undefined;
  const releaseFence = (fence = notificationFence) => {
    if (!fence) return;
    if (notificationFence === fence) notificationFence = undefined;
    fence.release();
  };
  const cancelNotifications = () => {
    clearImmediate(notificationFlush);
    notificationFlush = undefined;
    for (const notice of notices) notice.reject(new Error('math_codex_notification_turn_settled'));
    notices.clear();
    releaseFence();
  };
  const flushNotifications = (atRequest = false): NotificationFence | undefined => {
    if (!notices.size || activeRequests.size || input.toolsBusy() || notificationFence) return;
    const turnId = input.noticeTurn();
    if (!turnId || ![...notices].some(notice => !notice.waitForRequest || atRequest)) return;
    const turn = requestTurn;
    let release!: () => void;
    const fence: NotificationFence = {
      promise: new Promise<void>(resolve => {
        release = resolve;
      }),
      release: () => release(),
      steered: false,
    };
    notificationFence = fence;
    // The bridge may settle accounting while writing its terminal event. Finish that write
    // before sending input, while the fence already protects the next provider request.
    notificationFlush = setImmediate(() => {
      notificationFlush = undefined;
      if (notificationFence !== fence) return;
      if (requestTurn !== turn || input.noticeTurn() !== turnId) {
        cancelNotifications();
        return;
      }
      // An admission already past its async transport hook may have won this same event-loop turn.
      // Let that request finish and retry the notice at its settlement boundary.
      if (activeRequests.size || input.toolsBusy()) {
        releaseFence(fence);
        return;
      }
      const batch = [...notices].filter(notice => !notice.waitForRequest || atRequest);
      fence.steered = true;
      const request = input.request('turn/steer', {
        expectedTurnId: turnId,
        input: batch.map(notice => ({ type: 'text', text: notice.message, text_elements: [] })),
      });
      void request
        .then(
          () => {
            for (const notice of batch) if (notices.delete(notice)) notice.resolve();
          },
          error => {
            for (const notice of batch) if (notices.delete(notice)) notice.reject(error);
          },
        )
        .finally(() => {
          releaseFence(fence);
          flushNotifications();
        });
    });
    return fence;
  };
  const notify: NonNullable<MathAgentSession['notify']> = async (message, notifyOptions) => {
    if (!input.noticeTurn()) {
      if (notifyOptions?.mode === 'advisory') throw new Error('math_codex_notification_turn_settled');
      if (notifyOptions?.waitForRequest === false) throw new Error('math_codex_notification_turn_settled');
      return;
    }
    if (notifyOptions?.mode === 'advisory') {
      // History injection queues behind the current response and tools without
      // starting a new turn if the current turn finishes during delivery.
      await input.request('thread/inject_items', {
        items: [{ type: 'message', role: 'user', content: [{ type: 'input_text', text: message }] }],
      });
      return;
    }
    if (notifyOptions?.waitForRequest === false && (activeRequests.size || notificationFence))
      throw new Error('math_codex_notification_request_active');
    return new Promise<void>((resolve, reject) => {
      notices.add({
        message,
        waitForRequest: notifyOptions?.waitForRequest === true,
        resolve,
        reject,
      });
      flushNotifications();
    });
  };
  return {
    gate: requestGate,
    notify,
    beginTurn() {
      requestTurn++;
      drain = undefined;
    },
    cancelNotifications,
    flushNotifications,
    drain() {
      if (drain) return drain.promise;
      let resolve!: () => void;
      const promise = new Promise<void>(done => {
        resolve = done;
      });
      drain = { promise, resolve };
      if (!activeRequests.size) resolve();
      return promise;
    },
    get busy() {
      return activeRequests.size > 0;
    },
  };
}
