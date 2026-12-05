import type { WebObservation } from '../collaboration';
import { t } from '../i18n';
import { observedTime } from './collaborationUi';

type MathematicalChanges = {
  readonly element: HTMLElement;
  update(observation: string): void;
  show_for_task(id: string): void;
  free(): void;
};

export type MathematicalChangesRuntime = {
  WorkbenchMathematicalChanges: new (
    runId: string,
    translate: typeof t,
    observedTime: (at: number) => string,
    appendReference: (text: string) => boolean,
  ) => MathematicalChanges;
};

let runtime: MathematicalChangesRuntime;

export function setMathematicalChangesRuntime(module: MathematicalChangesRuntime) {
  runtime = module;
}

export class MathematicalChangesView {
  private readonly native: MathematicalChanges;

  constructor(runId: string, appendReference: (text: string) => boolean) {
    this.native = new runtime.WorkbenchMathematicalChanges(runId, t, observedTime, appendReference);
  }

  get element() {
    return this.native.element;
  }

  update(observation: WebObservation) {
    const { webRunId, solverRunId, sequence, observedAt, snapshot, inspection, history } = observation;
    const contracts = (tasks: WebObservation['inspection']['tasks']) =>
      tasks.map(({ id, version }) => ({ id, version }));
    this.native.update(
      JSON.stringify({
        webRunId,
        solverRunId,
        sequence,
        observedAt,
        stateDigest: snapshot.stateDigest,
        records: inspection.mathematics.recentChanges,
        retainedChangeLimit: inspection.mathematics.retainedChangeLimit,
        tasks: contracts(inspection.tasks),
        history: contracts(history ?? []),
      }),
    );
  }

  showForTask(id: string) {
    this.native.show_for_task(id);
  }

  free() {
    this.native.free();
  }
}
