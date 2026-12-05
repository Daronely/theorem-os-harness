import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchObservationRef } from '../researchJourneyTypes';
import type { ResearchBriefTask } from '../researchWorkspaceTypes';
import { ErrorBox, tx } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Runtime = {
  ResearchJourneySourceReader: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    selection: string,
    close: () => void,
  ) => { free(): void };
};

function FrozenSource({ selection, close }: { selection: string; close(): void }) {
  const host = useRef<HTMLElement>(null);
  const onClose = useRef(close);
  onClose.current = close;
  const [failed, setFailed] = useState(false);
  useLayoutEffect(() => {
    const root = host.current;
    if (!root) return;
    let live = true;
    let reader: { free(): void } | undefined;
    setFailed(false);
    void loadLeanSource()
      .then(runtime => {
        if (!live) return;
        if (!runtime) throw new Error('Research runtime unavailable');
        const { ResearchJourneySourceReader } = runtime as typeof runtime & Runtime;
        reader = new ResearchJourneySourceReader(root, locale === 'en', researchTransport(), selection, () =>
          onClose.current(),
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
  }, [selection]);
  return (
    <>
      <section ref={host} />
      {failed && (
        <>
          <ErrorBox
            message={tx('无法加载固定源码。请刷新页面。', 'Could not load the frozen source. Reload the page.')}
          />
          <button class="button" type="button" onClick={close}>
            {tx('关闭源码', 'Close source')}
          </button>
        </>
      )}
    </>
  );
}

export function ResearchJourneyTaskSource({
  runId,
  projectId,
  task,
  close,
  observation,
}: {
  runId: string;
  projectId?: string;
  task: ResearchBriefTask;
  close(): void;
  observation?: ResearchObservationRef;
}) {
  const { id, version, commit } = task;
  return (
    <FrozenSource
      selection={JSON.stringify({ runId, projectId, task: { id, version, commit }, observation })}
      close={close}
    />
  );
}
