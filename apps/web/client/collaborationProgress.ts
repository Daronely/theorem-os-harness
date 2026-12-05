import type { WebInspectedTask, WebObservation, WebRecordedBlocker } from '../collaboration';
import type { WebRun } from '../shared';
import { locale, t } from '../i18n';

type Summary = {
  set_observation(json: string): void;
  update(status: string, result?: string): void;
  free(): void;
};

export type CollaborationProgressRuntime = {
  WorkbenchCollaborationProgress: new (root: HTMLElement, translate: typeof t, english: boolean) => Summary;
};

let runtime: CollaborationProgressRuntime;
export function setCollaborationProgressRuntime(module: CollaborationProgressRuntime) {
  runtime = module;
}

type Inspection = WebObservation['inspection'];
type ProgressObservation = {
  tasks: readonly (Pick<
    WebInspectedTask,
    'id' | 'version' | 'theorem' | 'status' | 'control' | 'finding' | 'feedback'
  > & {
    kind: string;
    proof: Pick<WebInspectedTask['proof'], 'status'>;
  })[];
  mathematics: {
    snapshot: { blockers: readonly Pick<WebRecordedBlocker, 'mechanism' | 'status' | 'taskId' | 'taskDigest'>[] };
  };
  waiting?: Pick<NonNullable<Inspection['waiting']>, 'reason'>;
  workers: readonly unknown[];
  progress: Pick<Inspection['progress'], 'checkedProofTasks' | 'conditionalProofTasks' | 'completedResearchTasks'>;
  scheduling: Pick<
    Inspection['scheduling'],
    'working' | 'idle' | 'preparing' | 'stopping' | 'stopped' | 'observedWorkers'
  >;
};

export function createCollaborationProgress(root: HTMLElement) {
  const native = new runtime.WorkbenchCollaborationProgress(root, t, locale === 'en');
  let last: ProgressObservation | undefined;
  return {
    update(run: Pick<WebRun, 'status' | 'result'>, observation?: ProgressObservation) {
      if (last !== observation) {
        native.set_observation(
          JSON.stringify(
            observation
              ? {
                  tasks: observation.tasks.map(
                    ({ id, version, kind, theorem, status, control, proof, finding, feedback }) => ({
                      id,
                      version,
                      kind,
                      theorem,
                      status,
                      control,
                      proof: { status: proof.status },
                      finding,
                      feedback,
                    }),
                  ),
                  blockers: observation.mathematics.snapshot.blockers,
                  waiting: observation.waiting?.reason,
                  workers: observation.workers.length,
                  progress: observation.progress,
                  scheduling: observation.scheduling,
                }
              : null,
          ),
        );
        last = observation;
      }
      native.update(run.status, run.result?.status);
    },
    free: () => native.free(),
  };
}
