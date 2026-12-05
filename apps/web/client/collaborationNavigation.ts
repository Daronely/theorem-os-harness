import type { WebObservation } from '../collaboration';
import { localeTag, t } from '../i18n';

export type CollaborationSection =
  'overview' | 'tasks' | 'reviews' | 'changes' | 'agents' | 'deliveries' | 'guidance' | 'records' | 'knowledge';

type Navigation = {
  readonly element: HTMLElement;
  connect(viewport: HTMLElement): void;
  disconnect(): void;
  update(observation: WebObservation | undefined, connected: boolean, archives: number): void;
  go(section: CollaborationSection): void;
  reveal(target: HTMLElement): void;
  remember(): boolean;
  back(): void;
  free(): void;
};

export type CollaborationNavigationRuntime = {
  WorkbenchCollaborationNavigation: new (
    surface: HTMLElement,
    runId: string,
    guide: () => void,
    expand: (target: HTMLElement) => void,
    translate: typeof t,
    locale: string,
  ) => Navigation;
};

let runtime: CollaborationNavigationRuntime;

export function setCollaborationNavigationRuntime(module: CollaborationNavigationRuntime) {
  runtime = module;
}

export function createCollaborationNavigation(
  surface: HTMLElement,
  runId: string,
  guide: () => void,
  expand: (target: HTMLElement) => void,
): Navigation {
  return new runtime.WorkbenchCollaborationNavigation(surface, runId, guide, expand, t, localeTag);
}
