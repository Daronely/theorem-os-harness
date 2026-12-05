import type { WebConversation, WebConversationSummary } from '../conversationTypes';
import type { WebFormalization } from '../formalizationTypes';
import type { ChatRequest } from './chatConversations';

type History = {
  readonly items: WebConversationSummary[];
  readonly loaded: boolean;
  readonly failed: boolean;
  clear(): void;
  refresh(): Promise<'loaded' | 'failed' | undefined>;
  rename(id: string, title: string): Promise<WebConversation | undefined>;
  remove(id: string): Promise<boolean>;
  remove_record(id: string): Promise<{ records?: WebFormalization[]; error?: unknown } | undefined>;
};
type Runtime = { ChatHistory: new (request: ChatRequest) => History };
let runtime: Runtime | undefined;

export function setChatHistoryRuntime(module: Runtime) {
  runtime = module;
}

export function chatHistory(request: ChatRequest): History {
  if (!runtime) throw new Error('The chat history runtime is unavailable');
  return new runtime.ChatHistory(request);
}
