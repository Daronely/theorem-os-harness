import { locale, localizeMessage } from '../i18n';

const english = locale === 'en';
const root = document.getElementById('community-root');
if (root) {
  const modulePath = '/browser/workbench.js';
  try {
    const browser = (await import(modulePath)) as {
      default(): Promise<unknown>;
      mount_community(root: HTMLElement, english: boolean, localize: typeof localizeMessage): { free(): void };
    };
    await browser.default();
    const page = browser.mount_community(root, english, localizeMessage);
    window.addEventListener('pagehide', event => {
      if (!event.persisted) page.free();
    });
  } catch {
    root.textContent = english ? 'Could not connect. Please try again.' : '暂时无法连接服务，请稍后重试。';
  }
}
