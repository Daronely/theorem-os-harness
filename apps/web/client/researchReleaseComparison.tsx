import { useEffect, useRef } from 'preact/hooks';
import type { ResearchAsset } from '../researchAssetTypes';
import { locale } from '../i18n';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type ComparisonPanel = {
  update_versions(releases: string): void;
  free(): void;
};
type Runtime = {
  ResearchReleaseComparison: new (
    host: Element,
    english: boolean,
    transport: NativeTransport,
    assetId: string,
    mathematics: boolean,
    selected: string,
    releases: string,
    useVersion: (version: string) => void,
  ) => ComparisonPanel;
};

export function ReleaseComparison({
  asset,
  selectedVersion,
  useVersion,
}: {
  asset: ResearchAsset;
  selectedVersion: string;
  useVersion(version: string): void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const panel = useRef<ComparisonPanel>();
  const releases = JSON.stringify(asset.releases);
  const current = useRef({ releases, useVersion });
  current.current = { releases, useVersion };
  const mathematics = asset.type === 'mathematics';
  const assetId = asset.id;
  useEffect(() => {
    let active = true;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active || !host.current) return;
      const { ResearchReleaseComparison } = runtime as typeof runtime & Runtime;
      panel.current = new ResearchReleaseComparison(
        host.current,
        locale === 'en',
        researchTransport(),
        assetId,
        mathematics,
        selectedVersion,
        current.current.releases,
        version => current.current.useVersion(version),
      );
    });
    return () => {
      active = false;
      panel.current?.free();
      panel.current = undefined;
    };
  }, [assetId, mathematics, selectedVersion]);
  useEffect(() => panel.current?.update_versions(current.current.releases), [releases]);
  return <div ref={host} />;
}
