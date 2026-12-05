type ChatComposerInput = {
  update(newProblem: boolean, canSend: boolean, promptForKey: boolean): void;
  update_preview(available: boolean): void;
  resize(compact: boolean): void;
  focus_budget(field: string): void;
  free(): void;
};

type Runtime = {
  chat_composer_has_text(text: string): boolean;
  chat_composer_can_send(
    hasInput: boolean,
    model: string,
    hasConversation: boolean,
    configuredProblem: boolean,
    available: boolean,
    missingKey: boolean,
  ): boolean;
  ChatComposerInput: new (
    input: HTMLTextAreaElement,
    change: (text: string) => void,
    send: () => void,
    stop: () => void,
    renderPreview: (visible: boolean) => void,
    openLean: () => void,
  ) => ChatComposerInput;
};

let runtime: Runtime | undefined;

export function setChatComposerInputRuntime(module: Runtime) {
  runtime = module;
}

export function hasComposerText(text: string): boolean {
  return runtime?.chat_composer_has_text(text) ?? false;
}

export function canSendComposer(...options: Parameters<Runtime['chat_composer_can_send']>) {
  return runtime?.chat_composer_can_send(...options) ?? false;
}

export function mountChatComposerInput(...args: ConstructorParameters<Runtime['ChatComposerInput']>) {
  return runtime && new runtime.ChatComposerInput(...args);
}
