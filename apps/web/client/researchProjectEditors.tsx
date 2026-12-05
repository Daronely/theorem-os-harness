import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchProjectDetail, ResearchStatementVersion } from '../researchProjectTypes';
import { ErrorBox, nameOf, tx } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Editor<T> = { update(value: T): void; free(): void };
type Runtime = {
  ResearchProjectEditor: new (
    root: HTMLFormElement,
    english: boolean,
    transport: NativeTransport,
    project: string,
    data: string,
    refresh: () => void,
  ) => Editor<string>;
  ResearchStatementEditor: new (
    root: HTMLFormElement,
    english: boolean,
    transport: NativeTransport,
    project: string,
    owner: string,
    revision: number,
    onSaved: (item: ResearchStatementVersion) => void,
    statusLabel: typeof nameOf,
  ) => Editor<number>;
};

function useEditor<T>(identity: string, data: T, mount: (runtime: Runtime, form: HTMLFormElement) => Editor<T>) {
  const form = useRef<HTMLFormElement>(null);
  const instance = useRef<Editor<T>>();
  const latest = useRef(mount);
  const [failed, setFailed] = useState(false);
  latest.current = mount;
  useLayoutEffect(() => {
    const element = form.current;
    if (!element) return;
    let active = true;
    setFailed(false);
    void loadLeanSource()
      .then(runtime => {
        if (!active) return;
        if (!runtime) throw new Error('Research runtime unavailable');
        instance.current = latest.current(runtime as typeof runtime & Runtime, element);
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
      instance.current?.free();
      instance.current = undefined;
      element.replaceChildren();
    };
  }, [identity]);
  useLayoutEffect(() => instance.current?.update(data), [identity, data]);
  return { form, failed };
}

export function ProjectEditor({ project, refresh }: { project: ResearchProjectDetail; refresh: () => void }) {
  const { id, title, description, fields, visibility, candidateDeliveryPolicy, revision } = project;
  const data = JSON.stringify({ title, description, fields, visibility, candidateDeliveryPolicy, revision });
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;
  const { form, failed } = useEditor(id, data, (runtime, root) => {
    return new runtime.ResearchProjectEditor(root, locale === 'en', researchTransport(), id, data, () =>
      refreshRef.current(),
    );
  });

  return (
    <>
      <form class="research-form" ref={form} />
      {failed && (
        <ErrorBox message={tx('无法加载题目编辑。请刷新页面。', 'Could not load project editing. Reload the page.')} />
      )}
    </>
  );
}

export function StatementEditor({
  project,
  onSaved,
  draftOwner,
}: {
  project: ResearchProjectDetail;
  onSaved: (item: ResearchStatementVersion) => void;
  draftOwner: string;
}) {
  const { id, revision } = project;
  const savedRef = useRef(onSaved);
  savedRef.current = onSaved;
  const { form, failed } = useEditor(JSON.stringify([id, draftOwner]), revision, (runtime, root) => {
    return new runtime.ResearchStatementEditor(
      root,
      locale === 'en',
      researchTransport(),
      id,
      draftOwner,
      revision,
      item => savedRef.current(item),
      nameOf,
    );
  });

  return (
    <>
      <form class="research-form" data-project-statement-draft ref={form} />
      {failed && (
        <ErrorBox
          message={tx('无法加载陈述编辑。请刷新页面。', 'Could not load statement editing. Reload the page.')}
        />
      )}
    </>
  );
}
