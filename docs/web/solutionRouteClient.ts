import version from 'virtual:solution-route';
import { loadMath } from '../../apps/web/client/mathAssets';
import { rootOf, type Locale } from './site';
import type { ArchiveIndexRecord, ArchiveProcess } from './types';

export interface ArchiveSolutionRuntime {
  mount(
    root: HTMLElement,
    record: ArchiveIndexRecord,
    process: ArchiveProcess,
    runId: string,
    locale: Locale,
  ): { destroy(): void };
  typeset(root: HTMLElement): void;
}
declare global {
  interface Window {
    theoremosSolutionRoutes?: ArchiveSolutionRuntime;
  }
}
let request: Promise<ArchiveSolutionRuntime> | undefined;
let current: { root: HTMLElement; abort: AbortController; controller?: { destroy(): void } } | undefined;

function load(locale: Locale) {
  if (window.theoremosSolutionRoutes) return Promise.resolve(window.theoremosSolutionRoutes);
  if (!request)
    request = new Promise<ArchiveSolutionRuntime>((resolve, reject) => {
      const script = document.createElement('script');
      script.src = `${rootOf(locale)}data/solution-route.js?v=${version}`;
      script.onload = () => {
        script.remove();
        if (window.theoremosSolutionRoutes) resolve(window.theoremosSolutionRoutes);
        else {
          request = undefined;
          reject(new Error('Missing route controls'));
        }
      };
      script.onerror = () => {
        script.remove();
        request = undefined;
        reject(new Error('Route controls unavailable'));
      };
      document.head.append(script);
    });
  return request;
}

/**
 * Start the route controls and the math renderer together, before the prose that needs them exists. Typesetting runs
 * only after the route controls load, so requesting KaTeX at the same time keeps raw TeX from sitting on screen while
 * the two requests queue up behind each other.
 */
export function preloadArchiveReading(locale: Locale): void {
  void load(locale).catch(() => undefined);
  void loadMath().catch(() => undefined);
}

/**
 * Settle both lazy renderers before the reading panel is written. The panel is typeset right after it is inserted, so
 * waiting here is the difference between a first paint of finished mathematics and a flash of raw `$…$`.
 */
export function prepareArchiveReading(locale: Locale): Promise<void> {
  return Promise.all([load(locale), loadMath()]).then(
    () => undefined,
    () => undefined,
  );
}

/** Old prose and interactive routes share the same lazy math renderer. */
export async function typesetArchiveProse(root: HTMLElement, locale: Locale): Promise<void> {
  try {
    const runtime = await load(locale);
    if (root.isConnected) {
      runtime.typeset(root);
      if (window.theoremosMathLoading) await window.theoremosMathLoading.catch(() => undefined);
    }
  } catch {
    /* The original prose remains readable if the optional renderer cannot load. */
  }
}

/** A single lazy renderer serves any imported problem and any selected historical run. */
export async function mountArchiveSolutionRoutes(
  record: ArchiveIndexRecord,
  process: ArchiveProcess,
  locale: Locale,
): Promise<void> {
  const root = document.querySelector<HTMLElement>('[data-solution-route-record]');
  if (current?.root === root) return;
  current?.abort.abort();
  current?.controller?.destroy();
  current = undefined;
  if (!root || root.dataset.solutionRouteRecord !== record.id) return;
  const instance = { root, abort: new AbortController(), controller: undefined as { destroy(): void } | undefined };
  current = instance;
  const bind = async () => {
    root.dataset.solutionRouteState = 'loading';
    root.setAttribute('aria-busy', 'true');
    root.innerHTML = `<p class="solution-route-loading">${locale === 'en' ? 'Loading the solution route…' : '正在读取解题路线…'}</p>`;
    try {
      const runtime = await load(locale);
      if (instance.abort.signal.aborted || !root.isConnected) return;
      instance.controller = runtime.mount(root, record, process, root.dataset.solutionRouteRun ?? '', locale);
      root.dataset.solutionRouteState = 'ready';
      root.removeAttribute('aria-busy');
    } catch {
      if (instance.abort.signal.aborted) return;
      root.dataset.solutionRouteState = 'failed';
      root.removeAttribute('aria-busy');
      root.innerHTML = '';
      const retry = document.createElement('button');
      retry.type = 'button';
      retry.dataset.solutionRetry = '';
      retry.textContent = locale === 'en' ? 'Reload the solution route' : '重新加载解题路线';
      retry.addEventListener('click', () => void bind(), { signal: instance.abort.signal });
      root.append(retry);
    }
  };
  await bind();
}
