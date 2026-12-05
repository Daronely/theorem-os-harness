import type { WebObservation } from '../collaboration';
import { localizeText, t } from '../i18n';
import { resultDescription } from '../presentation';
import type { WebRun } from '../shared';

type NativeReviewView = {
  readonly element: HTMLElement;
  update(observation: string, status: string, verdict: string | undefined, description: string): void;
  show_for_task(id: string): void;
  free(): void;
};

export type ReviewViewRuntime = {
  WorkbenchReviewView: new (
    runId: string,
    translate: typeof t,
    localize: typeof localizeText,
    appendReference: (text: string) => boolean,
  ) => NativeReviewView;
};

let runtime: ReviewViewRuntime;

export function setReviewViewRuntime(module: ReviewViewRuntime) {
  runtime = module;
}

export class ReviewView {
  readonly element: HTMLElement;
  private native: NativeReviewView;
  private observed?: WebObservation;
  private serialized = '';

  constructor(runId: string, appendReference: (text: string) => boolean) {
    this.native = new runtime.WorkbenchReviewView(runId, t, localizeText, appendReference);
    this.element = this.native.element;
  }

  update(observation: WebObservation, run: WebRun) {
    if (this.observed !== observation) {
      const { webRunId, solverRunId, sequence, snapshot, observedAt, evidence, acceptance, inspection, history } =
        observation;
      const contracts = (tasks: typeof inspection.tasks) => tasks.map(({ id, version }) => ({ id, version }));
      this.serialized = JSON.stringify({
        webRunId,
        solverRunId,
        sequence,
        stateDigest: snapshot.stateDigest,
        observedAt,
        evidence,
        acceptance,
        statementReviews: inspection.statementReviews,
        review: inspection.review,
        tasks: contracts(inspection.tasks),
        history: history && contracts(history),
      });
      this.observed = observation;
    }
    this.native.update(this.serialized, run.status, run.result?.status, resultDescription(run));
  }

  showForTask(id = '') {
    this.native.show_for_task(id);
  }

  free() {
    this.native.free();
  }
}
