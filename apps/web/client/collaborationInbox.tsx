import { render, type ComponentChildren } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { researchContextHref } from '../shared';
import { locale } from '../i18n';
import type { WebApi } from './collaborationUi';
import { withPeopleReturn } from './researchPeopleReturn';
import { api, errorText, stamp, tx, type ResearchContext } from './researchShared';
import { RichProse } from './richText';

type InboxPanel = {
  empty_slot(): Element;
  free(): void;
};
type Runtime = {
  CollaborationInboxPanel: new (
    root: Element,
    english: boolean,
    selfId: string,
    heading: boolean,
    customEmpty: boolean,
    request: (path: string, signal: AbortSignal, body?: string) => Promise<unknown>,
    route: (href: string, filter: string) => string,
    prose: (slot: Element, text?: string) => void,
    date: typeof stamp,
  ) => InboxPanel;
};
let runtime: Runtime | undefined;

export function setCollaborationInboxRuntime(value: Runtime) {
  runtime = value;
}

export function CollaborationInbox({
  context,
  request = api,
  heading = true,
  emptyState,
}: {
  context: ResearchContext;
  request?: WebApi;
  heading?: boolean;
  emptyState?: ComponentChildren;
}) {
  const host = useRef<HTMLElement>(null);
  const empty = useRef<Element>();
  const selfId = context.session.researcherId ?? '';
  const customEmpty = emptyState != null;
  useLayoutEffect(() => {
    if (!runtime || !host.current) return;
    const panel = new runtime.CollaborationInboxPanel(
      host.current,
      locale === 'en',
      selfId,
      heading,
      customEmpty,
      async (path, signal, body) => {
        try {
          return await request(path, body === undefined ? { signal } : { signal, method: 'POST', body });
        } catch (cause) {
          throw errorText(cause);
        }
      },
      (href, filter) => {
        const source = new URL(location.href);
        source.searchParams.set('inbox', filter);
        source.hash = 'collaboration-inbox';
        return withPeopleReturn(
          researchContextHref(href, location.search),
          source.pathname + source.search + source.hash,
        );
      },
      (slot, text) => render(text === undefined ? null : <RichProse text={text} />, slot),
      stamp,
    );
    const slot = panel.empty_slot();
    empty.current = slot;
    return () => {
      render(null, slot);
      empty.current = undefined;
      panel.free();
    };
  }, [selfId, request, heading, customEmpty]);
  useLayoutEffect(() => {
    if (empty.current) render(emptyState, empty.current);
  }, [emptyState, selfId, request, heading, customEmpty]);

  return (
    <section
      ref={host}
      class="collaboration-inbox"
      id="collaboration-inbox"
      data-collaboration-inbox
      aria-label={tx('个人处理中心', 'Personal inbox')}
    />
  );
}
