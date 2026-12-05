import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchProjectDetail, ResearchRunBinding } from '../researchProjectTypes';
import { ErrorBox, tx } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Sharing = { update(data: string): void; free(): void };
type Runtime = {
  ResearchRunSharing: new (
    root: HTMLElement,
    english: boolean,
    transport: NativeTransport,
    project: string,
    run: string,
    statement: string,
    data: string,
    refresh: () => void,
  ) => Sharing;
};

export function RunSharing({
  project,
  binding,
  refresh,
}: {
  project: ResearchProjectDetail;
  binding: ResearchRunBinding;
  refresh: () => void;
}) {
  const host = useRef<HTMLDetailsElement>(null);
  const mounted = useRef<Sharing>();
  const [failed, setFailed] = useState(false);
  const { runId, statementVersionId, exposure, grants } = binding;
  const { id, revision } = project;
  const data = JSON.stringify({ revision, exposure, grants });
  const latest = useRef({ data, refresh });
  latest.current = { data, refresh };

  useLayoutEffect(() => {
    const root = host.current;
    if (!root) return;
    let active = true;
    root.open = false;
    setFailed(false);
    void loadLeanSource()
      .then(runtime => {
        if (!active) return;
        if (!runtime) throw new Error('Research runtime unavailable');
        const { ResearchRunSharing } = runtime as typeof runtime & Runtime;
        mounted.current = new ResearchRunSharing(
          root,
          locale === 'en',
          researchTransport(),
          id,
          runId,
          statementVersionId,
          latest.current.data,
          () => latest.current.refresh(),
        );
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
      mounted.current?.free();
      mounted.current = undefined;
      root.replaceChildren();
    };
  }, [id, runId, statementVersionId]);
  useLayoutEffect(() => {
    mounted.current?.update(data);
  }, [data]);

  return (
    <>
      <details ref={host} />
      {failed && (
        <ErrorBox message={tx('无法加载运行授权。请刷新页面。', 'Could not load run permissions. Reload the page.')} />
      )}
    </>
  );
}
