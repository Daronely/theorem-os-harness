import type { WebCreation } from './storage';
import type { WebAgentAction, WebAgentActionBody, WebEvent, WebEventDetails, WebRun, WorkerMessage } from './shared';
import type { WebLibraryRestart, WebObservation, WebTaskSource } from './collaboration';
type StaticFiles = {
  serve(
    root: string,
    relative: string,
    acceptEncoding: string,
    ifNoneMatch: string,
    head: boolean,
  ): { status: number; headers: Record<string, string>; body?: Buffer; error?: string };
};

type AdmissionError = { status: number; error: string };
type WebBackend = {
  persistRun(root: string, owner: string, summary: unknown, observation?: WebObservation, creation?: WebCreation): void;
  persistRunAction(root: string, owner: string, run: string, action: WebAgentAction): void;
  storedTaskSource(
    root: string,
    owner: string,
    run: string,
    task: string,
    version?: string,
    commit?: string,
  ): WebTaskSource | null;
  projectRunObservation(run: unknown, observation: WebObservation): Partial<WebRun> | undefined;
  projectRunRestart(run: unknown, restart: WebLibraryRestart): WebRun['solverAttempt'];
  planWebQueue(
    queued: string[],
    running: number,
    slots: number,
    dispatch: boolean,
  ): { start: string[]; waiting: { id: string; queue: NonNullable<WebRun['queue']> }[] };
  projectRunEvent(
    state: unknown,
    kind: string,
    message: string,
    at: string,
    details?: WebEventDetails,
  ): { patch: Partial<WebRun>; event: WebEvent };
  projectRunWorkerMessage(
    message: Extract<WorkerMessage, { type: 'artifact' | 'result' | 'error' }>,
    hasResult: boolean,
    at: string,
  ): Partial<WebRun> | undefined;
  projectRunAction(
    tally: WebRun['actions'],
    action: WebAgentActionBody,
    at: string,
    limit: number,
  ): { tally: NonNullable<WebRun['actions']>; record?: WebAgentAction };
  projectRunEnd(
    state: Pick<WebRun, 'finishedAt' | 'formalization'>,
    phase: string,
    at: string,
  ): { patch: Partial<WebRun>; message: string };
  runCreationIdentity(input: unknown, provider: unknown, requestId: string): WebCreation;
  queueAdmission(
    closing: boolean,
    statuses: string[],
    owned: number,
    queueLimit: number,
    ownerLimit: number,
  ): string | undefined;
  initialRun(fields: unknown, at: string): WebRun;
  cancelRun(run: WebRun, at: string, eventLimit: number): WebRun | undefined;
  confirmFormalization(root: string, owner: string, id: string, evidenceSha256: string): string;
  archiveWebRun(root: string, owner: string, run: string, catalog?: string): string;
  readWebArchive(root: string, owner: string, id: string, archiveId: string): string;
  recoverCommunityAdmission(root: string): string | undefined;
  pendingCommunitySubmissions(root: string): string[];
  nextCommunityTask(root: string): string;
  publishCommunityTask(
    root: string,
    admin: boolean,
    task: unknown,
    activityFile: string,
  ): { status: 201 } | AdmissionError;
  enqueueCommunitySubmission(
    root: string,
    owner: string,
    input: unknown,
    now: number,
    activityFile: string,
    checkSource: () => string,
  ): { status: 202; id: string } | AdmissionError;
  finishCommunitySubmission(
    root: string,
    id: string,
    passed: boolean,
    reason: string | undefined,
    checkedAt: string,
    activityFile: string,
  ): unknown;
  CommunityWriteLock: new (root: string) => { release(): void };
  RunShareLock: new (root: string) => { release(): void };
  WebSessionWriter: new (socket: string) => { update(message: string): string };
  WorkbenchStatic: new () => StaticFiles;
  readCommunity(request: {
    root: string;
    path: string;
    now: number;
    actor?: string;
    admin: boolean;
    checker: boolean;
    locale: string;
    limits: Record<string, number>;
  }): { status: number; body: unknown };
};

let loaded: WebBackend | undefined;
export function nativeWeb(): WebBackend | undefined {
  const library = process.env.THEOREMOS_WEB_STATIC_ADDON;
  if (!library) return;
  if (!loaded) {
    const handle = { exports: {} as WebBackend };
    process.dlopen(handle, library);
    loaded = handle.exports;
  }
  return loaded;
}
