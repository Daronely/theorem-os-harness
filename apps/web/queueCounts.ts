export function queueCounts(state: { running: number; waiting: string[] }, fifo = false) {
  const oldestQueuedAt = fifo ? state.waiting[0] : state.waiting.toSorted()[0];
  return { running: state.running, queued: state.waiting.length, ...(oldestQueuedAt ? { oldestQueuedAt } : {}) };
}
