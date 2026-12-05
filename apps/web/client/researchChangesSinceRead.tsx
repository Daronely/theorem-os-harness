import { useEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type ChangesPanel = { free(): void };
type Runtime = {
  ResearchChangesPanel: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    run: string,
    project?: string,
  ) => ChangesPanel;
};

export function ResearchChangesSinceRead({ runId, projectId }: { runId: string; projectId?: string }) {
  const host = useRef<HTMLElement>(null);
  useEffect(() => {
    const root = host.current;
    if (!root) return;
    let active = true;
    let view: ChangesPanel | undefined;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active) return;
      const { ResearchChangesPanel } = runtime as typeof runtime & Runtime;
      view = new ResearchChangesPanel(root, locale === 'en', researchTransport(), runId, projectId);
    });
    return () => {
      active = false;
      view?.free();
    };
  }, [runId, projectId]);
  return <section class="research-panel" id="research-changes" ref={host} />;
}
