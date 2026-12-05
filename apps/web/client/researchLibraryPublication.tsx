import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchAsset, ResearchPublication } from '../researchAssetTypes';
import { ErrorBox, tx } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type View = { free(): void };
type PublishView = View & { update(revision: number): void };
type WithdrawView = View & { update(revision: number, withdrawn: boolean): void };
type Runtime = {
  ResearchLibraryPublish: new (
    root: HTMLElement,
    english: boolean,
    transport: NativeTransport,
    id: string,
    revision: number,
    nextVersion: string,
    complete: (publication: ResearchPublication) => void,
  ) => PublishView;
  ResearchLibraryWithdraw: new (
    root: HTMLElement,
    english: boolean,
    transport: NativeTransport,
    id: string,
    version: string,
    revision: number,
    withdrawn: boolean,
    refresh: () => void,
  ) => WithdrawView;
};

export function Publish({
  asset,
  onPublication,
}: {
  asset: ResearchAsset;
  onPublication: (publication: ResearchPublication) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<PublishView>();
  const [failed, setFailed] = useState(false);
  const latest = useRef({ asset, onPublication });
  latest.current = { asset, onPublication };
  useLayoutEffect(() => {
    const root = host.current!;
    let active = true;
    setFailed(false);
    void loadLeanSource()
      .then(runtime => {
        if (!active) return;
        if (!runtime) throw new Error('Research runtime unavailable');
        const { ResearchLibraryPublish } = runtime as typeof runtime & Runtime;
        const { id, revision, releases } = latest.current.asset;
        view.current = new ResearchLibraryPublish(
          root,
          locale === 'en',
          researchTransport(),
          id,
          revision,
          'v' + (releases.length + 1),
          publication => latest.current.onPublication(publication),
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
  }, [asset.id]);
  useLayoutEffect(() => view.current?.update(asset.revision), [asset.revision]);
  return (
    <>
      <div ref={host} style={{ display: 'contents' }} />
      {failed && (
        <ErrorBox
          message={tx('无法加载发布表单。请刷新页面。', 'Could not load the publishing form. Reload the page.')}
        />
      )}
    </>
  );
}

export function Withdraw({ asset, version, refresh }: { asset: ResearchAsset; version: string; refresh: () => void }) {
  const host = useRef<HTMLDetailsElement>(null);
  const view = useRef<WithdrawView>();
  const [failed, setFailed] = useState(false);
  const withdrawn = Boolean(asset.releases.find(item => item.version === version)?.withdrawn);
  const latest = useRef({ revision: asset.revision, withdrawn, refresh });
  latest.current = { revision: asset.revision, withdrawn, refresh };
  useLayoutEffect(() => {
    const root = host.current!;
    let active = true;
    root.open = false;
    setFailed(false);
    void loadLeanSource()
      .then(runtime => {
        if (!active) return;
        if (!runtime) throw new Error('Research runtime unavailable');
        const { ResearchLibraryWithdraw } = runtime as typeof runtime & Runtime;
        const { revision, withdrawn } = latest.current;
        view.current = new ResearchLibraryWithdraw(
          root,
          locale === 'en',
          researchTransport(),
          asset.id,
          version,
          revision,
          withdrawn,
          () => latest.current.refresh(),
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
  }, [asset.id, version]);
  useLayoutEffect(() => view.current?.update(asset.revision, withdrawn), [asset.revision, withdrawn]);
  return (
    <>
      <details ref={host} hidden={failed} />
      {failed && (
        <ErrorBox
          message={tx('无法加载撤回操作。请刷新页面。', 'Could not load the withdrawal action. Reload the page.')}
        />
      )}
    </>
  );
}
