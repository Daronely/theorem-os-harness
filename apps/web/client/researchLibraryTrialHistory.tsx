import { useEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import { stamp, type ResearchContext } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Runtime = {
  LibraryTrialHistoryPanel: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    run: string | undefined,
    asset: string | undefined,
    date: typeof stamp,
  ) => { free(): void };
};

export function LibraryTrialHistory({
  context,
  runId,
  assetId,
}: {
  context: ResearchContext;
  runId?: string;
  assetId?: string;
}) {
  const host = useRef<HTMLDivElement>(null);
  const owner = context.session.researcherId;
  useEffect(() => {
    if (!owner || !host.current) return;
    const element = host.current;
    let active = true;
    let panel: { free(): void } | undefined;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active) return;
      const { LibraryTrialHistoryPanel } = runtime as typeof runtime & Runtime;
      panel = new LibraryTrialHistoryPanel(element, locale === 'en', researchTransport(), runId, assetId, stamp);
    });
    return () => {
      active = false;
      panel?.free();
      element.replaceChildren();
    };
  }, [owner, runId, assetId]);
  return owner ? <div ref={host} /> : null;
}
