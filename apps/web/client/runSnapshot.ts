import type { WebRun } from '../shared';

type Runtime = { retain_latest_run(run: WebRun, previous?: WebRun): WebRun };
let runtime: Runtime | undefined;

export function setRunSnapshotRuntime(module: Runtime) {
  runtime = module;
}

/** Chat reads and live list updates share one run; a late response must not revive its older state. */
export function retainLatestRun(run: WebRun, previous?: WebRun): WebRun {
  if (!runtime) throw new Error('The run snapshot runtime is unavailable');
  return runtime.retain_latest_run(run, previous);
}
