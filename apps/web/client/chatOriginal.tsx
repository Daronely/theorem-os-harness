import { render } from 'preact';
import type { WebFormalization } from '../formalizationTypes';
import { locale, t } from '../i18n';
import { statementConfirmation } from '../presentation';
import type { WebRun } from '../shared';
import { Rich } from './richText';

type View = { update(formalization?: WebFormalization, run?: WebRun): void };
type Runtime = {
  ChatOriginalView: new (
    root: HTMLElement,
    translate: typeof t,
    rich: (root: HTMLElement, text: string) => void,
    confirm: (confirmation: NonNullable<WebRun['formalization']>['confirmation'], reviewMode?: 'direct') => string,
    english: boolean,
  ) => View;
};
let runtime: Runtime | undefined;

export function setChatOriginalRuntime(module: Runtime) {
  runtime = module;
}

export function chatOriginalView(root: HTMLElement) {
  if (!runtime) throw new Error('The original statement view is unavailable');
  return new runtime.ChatOriginalView(
    root,
    t,
    (node, text) => render(<Rich text={text} />, node),
    (confirmation, reviewMode) => statementConfirmation(confirmation, false, reviewMode),
    locale === 'en',
  );
}
