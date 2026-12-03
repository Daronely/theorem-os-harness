import { nativeProcess } from '../math/nativeProcess';

export function createTurnEvidence() {
  if (nativeProcess) return new nativeProcess.CodexTurnEvidence();
  let active: string | undefined,
    output = false;
  const early = new Set<string>();
  return {
    bind(id: string) {
      active = id;
      output ||= early.has(id);
      early.clear();
    },
    route(id: string) {
      return active === undefined ? 'early' : active === id ? 'active' : 'foreign';
    },
    recordOutput(id?: string) {
      if (id === undefined || id === active) output = true;
      else if (active === undefined) {
        if (early.size >= 32) early.delete(early.values().next().value!);
        early.add(id);
      }
    },
    outcome(status: string, submitted: boolean, checkpoint: boolean, finalItem: boolean) {
      if (status === 'completed' && !submitted && !output && !finalItem) return 'empty';
      if (status === 'interrupted' && submitted) return 'submitted';
      if (status === 'interrupted' && checkpoint) return 'checkpoint';
      return status;
    },
  };
}
