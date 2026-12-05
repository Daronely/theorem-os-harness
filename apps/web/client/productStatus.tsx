import { useEffect, useRef } from 'preact/hooks';
import { locale } from '../i18nLocale';

type Panel = { free(): void };
type RustStatus = {
  default(): Promise<unknown>;
  mount_status(host: HTMLElement): Panel;
};
const modulePath = '/browser/workbench.js';
const tx = (zh: string, en: string) => (locale === 'en' ? en : zh);
let ready: Promise<RustStatus> | undefined;

function mountProductStatus(host: HTMLElement) {
  let disposed = false;
  let panel: Panel | undefined;
  const load = (ready ??= (import(modulePath) as Promise<RustStatus>).then(async module => {
    await module.default();
    return module;
  }));
  void load
    .then(module => {
      if (!disposed) panel = module.mount_status(host);
    })
    .catch(() => {
      if (ready === load) ready = undefined;
      if (disposed) return;
      const error = document.createElement('p');
      error.setAttribute('role', 'alert');
      error.textContent = tx('暂时无法读取服务状态，请重试。', 'Service status is unavailable. Try again.');
      host.replaceChildren(error);
    });
  return () => {
    disposed = true;
    panel?.free();
  };
}

export function ProductStatusPanel() {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => (host.current ? mountProductStatus(host.current) : undefined), []);
  return <div ref={host} />;
}
