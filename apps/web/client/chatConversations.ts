import type { WebConversation } from '../conversationTypes';
import type { WebFormalization } from '../formalizationTypes';
import { t } from '../i18n';
import type { WebRun } from '../shared';
import type { ChatPendingMessage } from './chatDraft';

export type TaskLinks = Pick<WebConversation, 'runId' | 'formalizationId' | 'followFormalization'>;
type ReadOptions = RequestInit & { firstResponseTimeoutMs?: number };
export type ChatRequest = {
  <T>(url: string, init?: ReadOptions): Promise<T>;
  <T>(url: string, init: ReadOptions, etag: (value: string | null) => void): Promise<T | undefined>;
};
type Snapshot = { conversation: WebConversation; etag: string | null };
type ConversationReads = {
  get(id: string): Snapshot | undefined;
  remember(conversation: WebConversation, etag?: string): void;
  forget(id: string): void;
  clear(): void;
  read(id: string, signal: AbortSignal): Promise<Snapshot>;
  send(id: string, message: ChatPendingMessage, key: string): Promise<WebConversation>;
  read_task(
    links: TaskLinks,
    signal: AbortSignal,
    synchronizedRuns: () => readonly WebRun[] | undefined,
    current: () => boolean,
  ): Promise<{ formalization?: WebFormalization; run?: WebRun } | undefined>;
};
type ConversationRuntime = {
  ChatConversations: new (request: ChatRequest, missing: string) => ConversationReads;
  same_chat_task_links(left?: TaskLinks, right?: TaskLinks): boolean;
  prepare_chat_message(text: string): ChatPendingMessage;
  chat_message_received(conversation: WebConversation, attempt: ChatPendingMessage): boolean;
  chat_send_refused(error: unknown, pending: ChatPendingMessage | undefined, attempt: ChatPendingMessage): boolean;
  chat_read_retry_at(error: unknown, now: number, previous: number): number;
};
let wasm: ConversationRuntime | undefined;

export function setChatConversationRuntime(module: ConversationRuntime) {
  wasm = module;
}

function runtime() {
  if (!wasm) throw new Error(t('服务器返回了无法读取的响应'));
  return wasm;
}

export function conversationReads(request: ChatRequest) {
  return new (runtime().ChatConversations)(request, t('服务器返回了无法读取的响应'));
}

export const sameTaskLinks = (left?: TaskLinks, right?: TaskLinks) => runtime().same_chat_task_links(left, right);
export const prepareChatMessage = (text: string) => runtime().prepare_chat_message(text);
export const chatMessageReceived = (conversation: WebConversation, attempt: ChatPendingMessage) =>
  runtime().chat_message_received(conversation, attempt);
export const chatSendRefused = (error: unknown, pending: ChatPendingMessage | undefined, attempt: ChatPendingMessage) =>
  runtime().chat_send_refused(error, pending, attempt);
export const chatReadRetryAt = (error: unknown, now: number, previous: number) =>
  runtime().chat_read_retry_at(error, now, previous);
