import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchAsset } from '../researchAssetTypes';
import { ErrorBox, tx } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type DraftView = {
  update(revision: number | undefined, disabled: boolean): void;
  free(): void;
};

type Runtime = {
  ResearchLibraryDraft: new (
    root: HTMLElement,
    english: boolean,
    transport: NativeTransport,
    asset: ResearchAsset | undefined,
    prefillQuery: string | undefined,
    disabled: boolean,
    save: (asset: ResearchAsset, newerInput: boolean) => void,
    busy: (value: boolean) => void,
  ) => DraftView;
};

export function MathDraft({
  asset,
  prefillQuery,
  disabled = false,
  onSaved,
  onBusy,
}: {
  asset?: ResearchAsset;
  prefillQuery?: string;
  disabled?: boolean;
  onSaved: (asset: ResearchAsset, newerInput: boolean) => void;
  onBusy?: (busy: boolean) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<DraftView>();
  const [failed, setFailed] = useState(false);
  const latest = useRef({ asset, disabled, onSaved, onBusy });
  latest.current = { asset, disabled, onSaved, onBusy };
  useLayoutEffect(() => {
    const root = host.current!;
    let active = true;
    setFailed(false);
    void loadLeanSource()
      .then(runtime => {
        if (!active) return;
        if (!runtime) throw new Error('Research runtime unavailable');
        const { ResearchLibraryDraft } = runtime as typeof runtime & Runtime;
        view.current = new ResearchLibraryDraft(
          root,
          locale === 'en',
          researchTransport(),
          latest.current.asset,
          prefillQuery,
          latest.current.disabled,
          (saved, newer) => latest.current.onSaved(saved, newer),
          busy => latest.current.onBusy?.(busy),
        );
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
      view.current?.free();
      view.current = undefined;
      root.replaceChildren();
    };
  }, [asset?.id, prefillQuery]);
  useLayoutEffect(() => view.current?.update(asset?.revision, disabled), [asset?.revision, disabled]);
  return (
    <>
      <div ref={host} data-library-run-creator={prefillQuery === undefined ? undefined : ''} />
      {failed && <ErrorBox message={tx('无法加载草稿表单。请刷新页面。', 'Could not load the draft form. Reload the page.')} />}
    </>
  );
}
