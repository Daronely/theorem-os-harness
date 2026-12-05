export const chatReadingReveal = 'chat-reading-reveal';

type NativeReadingPosition = {
  bind(scope: string): void;
  select(id: string): void;
  capture(atBottom?: boolean): void;
  revealed(): void;
  rendered(): void;
  bottom(): void;
};
type Runtime = {
  ChatReadingPosition: new (thread: HTMLElement, latest: HTMLButtonElement, scope: string) => NativeReadingPosition;
};
let runtime: Runtime | undefined;

export function setChatReadingPositionRuntime(module: Runtime) {
  runtime = module;
}

/** The Rust controller keeps the same message in view as the thread changes. */
export class ChatReadingPosition {
  private readonly native?: NativeReadingPosition;
  constructor(thread: HTMLElement, latest: HTMLButtonElement, scope: string) {
    this.native = runtime && new runtime.ChatReadingPosition(thread, latest, scope);
  }
  bind(scope: string) {
    this.native?.bind(scope);
  }
  select(id: string) {
    this.native?.select(id);
  }
  capture(atBottom?: boolean) {
    this.native?.capture(atBottom);
  }
  revealed() {
    this.native?.revealed();
  }
  rendered() {
    this.native?.rendered();
  }
  bottom() {
    this.native?.bottom();
  }
}
