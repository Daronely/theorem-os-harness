import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchReleaseRef } from '../researchAssetTypes';
import type { WebEnvironment } from '../shared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Selection = { update_group(values: Release[]): void; free(): void };
type Runtime = {
  ResearchLibrarySelection: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    action: (action: string, value?: unknown) => void,
  ) => Selection;
};

type Release = { assetId: string; version: string; name: string; href: string };
type Props = {
  selection: ResearchReleaseRef[];
  releases: Release[];
  remove: (release: ResearchReleaseRef) => void;
  clear: () => void;
  open: (environment: WebEnvironment) => void;
};

export function LibrarySelection(props: Props) {
  const host = useRef<HTMLElement>(null);
  const mounted = useRef<Selection>();
  const latest = useRef(props);
  latest.current = props;
  useLayoutEffect(() => {
    const element = host.current;
    if (!element) return;
    let active = true;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active) return;
      const { ResearchLibrarySelection } = runtime as typeof runtime & Runtime;
      const panel = new ResearchLibrarySelection(element, locale === 'en', researchTransport(), (action, value) => {
        const current = latest.current;
        if (action === 'remove') {
          const release = current.selection[Number(value)];
          if (release) current.remove(release);
        } else if (action === 'clear') {
          current.clear();
        } else if (action === 'open' && (value === 'standard' || value === 'mathlib')) {
          current.open(value);
        }
      });
      mounted.current = panel;
      panel.update_group(latest.current.releases);
    });
    return () => {
      active = false;
      mounted.current?.free();
      mounted.current = undefined;
      element.replaceChildren();
    };
  }, []);
  useLayoutEffect(() => {
    mounted.current?.update_group(props.releases);
  }, [props.releases]);
  return <section ref={host} id="research-library-selection" class="research-panel research-selection-panel" />;
}
