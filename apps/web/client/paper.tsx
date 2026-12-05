import { locale, localizeMessage } from '../i18n';

async function mount() {
  const root = document.getElementById('paper');
  if (!root) return;
  const modulePath = '/browser/workbench.js';
  try {
    const browser = (await import(modulePath)) as {
      default(): Promise<unknown>;
      mount_paper(root: HTMLElement, english: boolean, localize: typeof localizeMessage): { free(): void };
    };
    await browser.default();
    const paper = browser.mount_paper(root, locale === 'en', localizeMessage);
    addEventListener('pagehide', event => {
      if (!event.persisted) paper.free();
    });
  } catch {
    root.setAttribute('role', 'alert');
    root.textContent = locale === 'en' ? 'Could not load the paper draft.' : '无法读取论文初稿。';
  }
}
void mount();
