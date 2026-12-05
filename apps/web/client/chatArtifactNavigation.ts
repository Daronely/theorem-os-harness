import type { WebInspectedTask } from '../collaboration';
import type { WebRun } from '../shared';

export type ChatArtifactKind = 'roadmap' | 'original' | 'source' | 'live' | 'result' | 'plan';
export type ChatArtifactTarget = { taskId?: string; messageId?: string };

type Navigation = {
  clear(): void;
  remember(key: string, kind: ChatArtifactKind, messageId?: string): void;
  restore(key: string): boolean;
};
type ArtifactRuntime = {
  chat_artifact_task(run: WebRun | undefined, taskId: string): WebInspectedTask | undefined;
  chat_artifact_line(run: WebRun, taskId: string, source: string): number | undefined;
  ChatArtifactNavigation: new (thread: HTMLElement) => Navigation;
};
let runtime: ArtifactRuntime | undefined;

export function setChatArtifactRuntime(module: ArtifactRuntime) {
  runtime = module;
}

export function chatArtifactTask(run: WebRun | undefined, taskId?: string) {
  return taskId ? runtime?.chat_artifact_task(run, taskId) : undefined;
}

export function chatArtifactLine(run: WebRun, taskId: string, source: string) {
  return runtime?.chat_artifact_line(run, taskId, source);
}

export class ChatArtifactNavigation {
  private navigation?: Navigation;
  constructor(private readonly thread: HTMLElement) {}

  clear() {
    this.navigation?.clear();
  }

  remember(key: string, kind: ChatArtifactKind, target?: ChatArtifactTarget) {
    if (!this.navigation && runtime) this.navigation = new runtime.ChatArtifactNavigation(this.thread);
    this.navigation?.remember(key, kind, target?.messageId);
  }

  restore(key: string) {
    return this.navigation?.restore(key) ?? false;
  }
}
