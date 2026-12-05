import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import { formatTokens, readableDuration } from '../presentation';
import { webDraftOwner } from './ownedDrafts';
import {
  api,
  errorText,
  nameOf,
  ResearchHttpError,
  ResearchSessionChangedError,
  stamp,
  type ResearchContext,
} from './researchShared';
import { hasResearchSession } from './researchTransport';
import { Rich } from './richText';

type Runtime = {
  WorkspaceUsageView: new (
    root: HTMLElement,
    english: boolean,
    authenticated: boolean,
    request: (path: string, signal: AbortSignal, body?: string) => Promise<unknown>,
    format: (kind: string, value: string | number) => string,
    rich: (slot: Element, text?: string) => void,
  ) => { free(): void };
};
let runtime: Runtime | undefined;

export function setWorkspaceUsageRuntime(value: Runtime) {
  runtime = value;
}

export function WorkspaceUsage({ context }: { context: ResearchContext }) {
  const root = useRef<HTMLDivElement>(null);
  const owner = webDraftOwner(context.web);
  const authenticated = context.session.authenticated;
  useLayoutEffect(() => {
    if (!runtime || !root.current) return;
    const view = new runtime.WorkspaceUsageView(
      root.current,
      locale === 'en',
      authenticated,
      async (path, signal, body) => {
        try {
          return await api(path, body === undefined ? { signal } : { signal, method: 'PUT', body });
        } catch (error) {
          const status = error instanceof ResearchHttpError ? error.status : undefined;
          const retryAt = error instanceof ResearchHttpError ? error.retryAt : undefined;
          const renewed =
            body === undefined &&
            !signal.aborted &&
            hasResearchSession() &&
            (error instanceof ResearchSessionChangedError ||
              (error instanceof DOMException && error.name === 'AbortError'));
          throw { message: errorText(error), status, retryAt, renewed };
        }
      },
      (kind, value) => {
        switch (kind) {
          case 'tokens':
            return formatTokens(Number(value));
          case 'duration':
            return readableDuration(Number(value));
          case 'date':
            return stamp(String(value));
          default:
            return nameOf(String(value));
        }
      },
      (slot, text) => render(text === undefined ? null : <Rich text={text} />, slot),
    );
    return () => view.free();
  }, [owner, authenticated]);
  return <div ref={root} style={{ display: 'contents' }} />;
}
