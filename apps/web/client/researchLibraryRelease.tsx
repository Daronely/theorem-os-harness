import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchAssetRelease } from '../researchAssetTypes';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type ReleaseReader = { free(): void };
type Runtime = {
  ResearchLibraryRelease: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    release: ResearchAssetRelease,
  ) => ReleaseReader;
};

export function ReleaseContent({ release }: { release: ResearchAssetRelease }) {
  const host = useRef<HTMLDivElement>(null);
  const search = location.search;
  useLayoutEffect(() => {
    const root = host.current;
    if (!root) return;
    let active = true;
    let reader: ReleaseReader | undefined;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active) return;
      const { ResearchLibraryRelease } = runtime as typeof runtime & Runtime;
      reader = new ResearchLibraryRelease(root, locale === 'en', researchTransport(), release);
    });
    return () => {
      active = false;
      reader?.free();
    };
  }, [release.assetId, release.version, release.digest, search]);
  return <div ref={host} style={{ display: 'contents' }} />;
}
