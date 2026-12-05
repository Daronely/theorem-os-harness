import { createElement, render } from 'preact';
import { ArrowLeft, Ellipsis, createIcons } from 'lucide';
import { locale, mountLocaleSwitch } from '../i18n';
import { researchContextHref, researchNavigation, type WebSession } from '../shared';
import { webDraftOwner } from './ownedDrafts';
import { ResearchRunNotifications } from './researchRunNotifications';
import {
  researchTransport,
  setResearchTransportRuntime,
  type NativeTransport,
  type ResearchSession,
} from './researchTransport';
import { Rich, RichProse } from './richText';
import { loadLeanSource } from './sourceText';

const english = locale === 'en';
const root = document.querySelector<HTMLElement>('#main')!;
const reminders = document.querySelector<HTMLElement>('#invite-notifications')!;
const navigation = {
  ...researchNavigation(location.search),
  help: researchContextHref('workspace.html?tab=help', location.search),
};
for (const link of document.querySelectorAll<HTMLAnchorElement>('[data-invite-nav]')) {
  link.href = navigation[link.dataset.inviteNav as keyof typeof navigation];
}
if (english) {
  for (const element of document.querySelectorAll<HTMLElement>('[data-invite-en]')) {
    element.textContent = element.dataset.inviteEn!;
  }
  for (const element of document.querySelectorAll<HTMLElement>('[data-invite-label-en]')) {
    element.setAttribute('aria-label', element.dataset.inviteLabelEn!);
  }
}
mountLocaleSwitch(document.querySelector<HTMLButtonElement>('#invite-locale')!);
createIcons({ icons: { ArrowLeft, Ellipsis }, attrs: { 'aria-hidden': 'true' } });

function rich(node: Element, text: string, prose: boolean) {
  render(prose ? createElement(RichProse, { text }) : createElement(Rich, { text }), node);
}

function notifications(web?: WebSession, session?: ResearchSession, title?: string) {
  render(
    web && session && title
      ? createElement(ResearchRunNotifications, { key: webDraftOwner(web), context: { web, session }, title })
      : null,
    reminders,
  );
}

type InviteRuntime = {
  mount_research_invite(
    root: HTMLElement,
    english: boolean,
    transport: NativeTransport,
    renderRich: typeof rich,
    renderNotifications: typeof notifications,
  ): { free(): void };
};

try {
  const runtime = await loadLeanSource();
  if (!runtime) throw new Error('Browser module unavailable');
  setResearchTransportRuntime(runtime);
  const page = (runtime as typeof runtime & InviteRuntime).mount_research_invite(
    root,
    english,
    researchTransport(),
    rich,
    notifications,
  );
  const dispose = (event: PageTransitionEvent) => {
    if (event.persisted) return;
    removeEventListener('pagehide', dispose);
    page.free();
  };
  addEventListener('pagehide', dispose);
} catch {
  root.setAttribute('aria-busy', 'false');
  root.textContent = english ? 'Could not open the invitation.' : '暂时无法打开研究邀请。';
}
