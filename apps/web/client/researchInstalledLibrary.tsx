import { useEffect, useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

export function InstalledLibraryDirectory({
  query,
  area,
  environment,
  offset,
  onOffset,
  onArea,
  onReset,
  onQuery,
  filters,
}: {
  query: string;
  area: string;
  environment: string;
  offset: number;
  onOffset: (value: number) => void;
  onArea: (value: string) => void;
  onReset: () => void;
  onQuery: (value: string) => void;
  filters: URLSearchParams;
}) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<DirectoryView>();
  const current = useRef({ onOffset, onArea, onReset, onQuery });
  current.current = { onOffset, onArea, onReset, onQuery };
  const serialized = JSON.stringify({ query, area, environment, offset, links: filters.toString() });
  const latest = useRef(serialized);
  latest.current = serialized;
  useLayoutEffect(() => {
    const root = host.current;
    if (!root) return;
    let active = true;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active) return;
      const { InstalledLibraryDirectoryPanel } = runtime as typeof runtime & DirectoryRuntime;
      view.current = new InstalledLibraryDirectoryPanel(root, locale === 'en', researchTransport(), (action, value) => {
        const callbacks = current.current;
        if (action === 'area' && typeof value === 'string') callbacks.onArea(value);
        else if (action === 'query' && typeof value === 'string') callbacks.onQuery(value);
        else if (action === 'offset' && typeof value === 'number') callbacks.onOffset(value);
        else if (action === 'reset') callbacks.onReset();
      });
      view.current.update(latest.current);
    });
    return () => {
      active = false;
      view.current?.free();
      view.current = undefined;
    };
  }, []);
  useLayoutEffect(() => view.current?.update(serialized), [serialized]);
  return <div ref={host} />;
}

type DirectoryView = { update(filters: string): void; free(): void };
type DirectoryRuntime = {
  InstalledLibraryDirectoryPanel: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    action: (name: string, value: string | number) => void,
  ) => DirectoryView;
};

type LibraryModuleRuntime = {
  InstalledLibraryModulePanel: new (
    host: Element,
    english: boolean,
    transport: NativeTransport,
    file: string,
    catalogDigest: string,
    filters: string,
  ) => { free(): void };
};

export function InstalledLibraryModule({
  file,
  catalogDigest,
  filters,
}: {
  file: string;
  catalogDigest: string;
  filters: URLSearchParams;
}) {
  const root = useRef<HTMLDivElement>(null);
  const savedFilters = filters.toString();
  useEffect(() => {
    const host = root.current;
    if (!host) return;
    let active = true;
    let panel: { free(): void } | undefined;
    void loadLeanSource().then(runtime => {
      if (!active || !runtime) return;
      const { InstalledLibraryModulePanel } = runtime as typeof runtime & LibraryModuleRuntime;
      panel = new InstalledLibraryModulePanel(
        host,
        locale === 'en',
        researchTransport(),
        file,
        catalogDigest,
        savedFilters,
      );
    });
    return () => {
      active = false;
      panel?.free();
      host.replaceChildren();
    };
  }, [file, catalogDigest, savedFilters]);
  return <div ref={root} />;
}
