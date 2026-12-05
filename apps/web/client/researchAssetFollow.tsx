import { useEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchContext } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Follow = { free(): void };
type Runtime = {
  ResearchAssetFollow: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    asset: string,
    version: string,
  ) => Follow;
};

export function AssetFollowControl({
  context,
  assetId,
  version,
}: {
  context: ResearchContext;
  assetId: string;
  version: string;
}) {
  const host = useRef<HTMLDivElement>(null);
  const owner = context.session.researcherId;
  useEffect(() => {
    if (!owner || !host.current) return;
    const element = host.current;
    let active = true;
    let follow: Follow | undefined;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active) return;
      const { ResearchAssetFollow } = runtime as typeof runtime & Runtime;
      follow = new ResearchAssetFollow(element, locale === 'en', researchTransport(), assetId, version);
    });
    return () => {
      active = false;
      follow?.free();
      element.replaceChildren();
    };
  }, [owner, assetId, version]);
  return owner ? <div ref={host} class="research-asset-follow" /> : null;
}
