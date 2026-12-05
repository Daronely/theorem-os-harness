import type { ResearcherProfile } from '../researchProjectTypes';
import type { WebSession } from '../shared';
import { locale, localizeMessage } from '../i18n';
import { webDraftOwner } from './ownedDrafts';

export type ResearchSession = {
  researcherId: string | null;
  profile: ResearcherProfile | null;
  authenticated: boolean;
};

export class ResearchHttpError extends Error {
  constructor(
    message: string,
    readonly status: number,
    readonly retryAt = 0,
  ) {
    super(message);
  }
}

export class ResearchSessionChangedError extends ResearchHttpError {
  constructor() {
    super(
      locale === 'en' ? 'Your session changed. Reloading the research space.' : '会话已更新，正在重新读取研究空间。',
      401,
    );
    this.name = 'ResearchSessionChangedError';
  }
}

export type NativeTransport = {
  bind(web: WebSession, changed: () => void): void;
  clear(): void;
  is_bound(): boolean;
  reset_cooldowns(): void;
  read_web(signal?: AbortSignal): Promise<WebSession>;
  read_research(web: WebSession, signal?: AbortSignal): Promise<ResearchSession>;
  request<T>(url: string, init: RequestInit): Promise<T>;
};

export type MutationRequest = {
  method: string;
  url: string;
  body: string;
  free(): void;
};

type NativeMutation = {
  begin(method: string, url: string, input: Record<string, unknown>): MutationRequest | undefined;
  retry(): MutationRequest | undefined;
  finish(received: boolean, errorStatus?: number): void;
  reset(): void;
  can_retry(): boolean;
};

type Runtime = {
  ResearchMutation: new () => NativeMutation;
  ResearchTransport: new (
    english: boolean,
    ownerOf: typeof webDraftOwner,
    localize: typeof localizeMessage,
    error: (message: string, status: number, retryAt: number) => ResearchHttpError,
    changedError: () => ResearchSessionChangedError,
  ) => NativeTransport;
};

let native: NativeTransport | undefined;
let Mutation: Runtime['ResearchMutation'] | undefined;
export function setResearchTransportRuntime(runtime: Runtime) {
  Mutation = runtime.ResearchMutation;
  native ??= new runtime.ResearchTransport(
    locale === 'en',
    webDraftOwner,
    localizeMessage,
    (message, status, retryAt) => new ResearchHttpError(message, status, retryAt),
    () => new ResearchSessionChangedError(),
  );
}

export function createResearchMutation() {
  if (!Mutation) throw new Error(locale === 'en' ? 'Research workspace could not be loaded.' : '无法加载研究空间。');
  return new Mutation();
}

export function researchTransport() {
  if (!native) throw new Error(locale === 'en' ? 'Research workspace could not be loaded.' : '无法加载研究空间。');
  return native;
}

export const bindResearchSession = (web: WebSession, changed: () => void) => researchTransport().bind(web, changed);
export const clearResearchSession = () => native?.clear();
export const hasResearchSession = () => native?.is_bound() ?? false;
export const resetResearchCooldowns = () => native?.reset_cooldowns();
export const readResearchWebSession = async (signal?: AbortSignal) => researchTransport().read_web(signal);
export const readResearchSession = async (web: WebSession, signal?: AbortSignal) =>
  researchTransport().read_research(web, signal);
export const api = async <T>(url: string, init: RequestInit = {}) => researchTransport().request<T>(url, init);
