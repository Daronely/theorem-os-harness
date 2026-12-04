import type { WebCreation } from './storage';
import type { WebRun } from './shared';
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
  persistRun(root: string, owner: string, summary: unknown, observation?: number, creation?: WebCreation): void;
  planWebQueue(
    queued: string[],
    running: number,
    slots: number,
    dispatch: boolean,
  ): { start: string[]; waiting: { id: string; queue: NonNullable<WebRun['queue']> }[] };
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
