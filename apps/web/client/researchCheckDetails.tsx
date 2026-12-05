import { useEffect, useRef, useState } from 'preact/hooks';
import { locale, t } from '../i18n';
import type { ResearchObservationRef } from '../researchJourneyTypes';
import { ErrorBox, tx } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Runtime = {
  ResearchCheckReader: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    run: string,
    project: string | undefined,
    check: string,
    observation: ResearchObservationRef | undefined,
    translate: typeof t,
    close: (() => void) | undefined,
  ) => { free(): void };
};

export function ResearchCheckDetails({
  runId,
  projectId,
  checkId,
  observation,
  close,
}: {
  runId: string;
  projectId?: string;
  checkId: string;
  observation?: ResearchObservationRef;
  close?(): void;
}) {
  const host = useRef<HTMLElement>(null);
  const closeRef = useRef(close);
  closeRef.current = close;
  const hasClose = Boolean(close);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    const root = host.current;
    if (!root) return;
    setFailed(false);
    let live = true;
    let reader: { free(): void } | undefined;
    void loadLeanSource()
      .then(runtime => {
        if (!live) return;
        if (!runtime) throw new Error('Research runtime unavailable');
        const { ResearchCheckReader } = runtime as typeof runtime & Runtime;
        reader = new ResearchCheckReader(
          root,
          locale === 'en',
          researchTransport(),
          runId,
          projectId,
          checkId,
          observation,
          t,
          hasClose ? () => closeRef.current?.() : undefined,
        );
      })
      .catch(() => {
        if (live) setFailed(true);
      });
    return () => {
      live = false;
      reader?.free();
      root.replaceChildren();
    };
  }, [runId, projectId, checkId, observation?.sequence, observation?.stateDigest, hasClose]);
  return (
    <>
      <section ref={host} class="research-check-reader" data-research-check={checkId} />
      {failed && (
        <ErrorBox message={tx('无法加载检查详情。请刷新页面。', 'Could not load check details. Reload the page.')} />
      )}
    </>
  );
}
