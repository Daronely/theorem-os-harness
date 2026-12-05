import { createElement, render } from 'preact';
import { locale } from '../i18n';
import type { WebSession } from '../shared';
import { LibraryPage } from './researchLibrary';
import { ProblemPage, setProblemNavigation } from './researchProblem';
import { setResearchProblemRoutes } from './researchProblemRoutes';
import { TheoremsPage } from './researchTheorems';
import { researchTransport, type NativeTransport, type ResearchSession } from './researchTransport';
import { loadTaskGraphLayout } from './taskGraphLayout';
import { loadWorkbenchDrafts } from './workbenchDraftRuntime';

const views = { library: LibraryPage, problem: ProblemPage, theorems: TheoremsPage };
type ResearchPage = keyof typeof views;
type Runtime = {
  mount_research_content(
    page: ResearchPage,
    transport: NativeTransport,
    renderView: (root: HTMLElement, web?: WebSession, session?: ResearchSession) => void,
  ): { free(): void };
};

const name = document.body.dataset.researchPage;
if (name === 'theorems' || name === 'problem' || name === 'library') void start(name);

async function start(name: ResearchPage) {
  try {
    const runtime = await loadWorkbenchDrafts();
    if (!runtime) throw new Error('Research runtime unavailable');
    setResearchProblemRoutes(runtime as typeof runtime & Parameters<typeof setResearchProblemRoutes>[0]);
    if (name === 'problem')
      setProblemNavigation(runtime as typeof runtime & Parameters<typeof setProblemNavigation>[0]);
    await loadTaskGraphLayout().catch(() => undefined);
    const View = views[name];
    const page = (runtime as typeof runtime & Runtime).mount_research_content(
      name,
      researchTransport(),
      (root, web, session) => render(web && session ? createElement(View, { context: { web, session } }) : null, root),
    );
    function dispose(event: PageTransitionEvent) {
      if (event.persisted) return;
      removeEventListener('pagehide', dispose);
      page.free();
    }
    addEventListener('pagehide', dispose);
  } catch {
    const root = document.getElementById('main');
    if (!root) return;
    root.setAttribute('aria-busy', 'false');
    const notice = document.createElement('p');
    notice.setAttribute('role', 'alert');
    notice.textContent =
      locale === 'en'
        ? 'Could not load the research space. Please reload and try again.'
        : '暂时无法打开研究空间，请刷新后重试。';
    root.replaceChildren(notice);
  }
}
