import { createIcons, Copy, Download, ShieldCheck } from 'lucide';
import { h, render } from 'preact';
import { locale, localizeMessage, localizeText, mountLocaleSwitch, t, translator } from '../i18n';
import { localizeSiteLinks } from './feedback';
import { Rich, RichProse } from './richText';
import { setRichProseRuntime, type RichProseRuntime } from './explainText';
import './shareContinuation.css';

createIcons({ icons: { Copy, Download, ShieldCheck }, attrs: { 'aria-hidden': 'true' } });
const $ = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
mountLocaleSwitch($<HTMLButtonElement>('#locale-switch'));
localizeSiteLinks();
function prose(target: HTMLElement, text: string, block = false) {
  target.replaceChildren();
  render(h(block ? RichProse : Rich, { text }), target);
}

type Adapters = {
  translate: typeof t;
  localizeError: typeof localizeMessage;
  localizeText: typeof localizeText;
  renderRich: typeof prose;
  labelsZh: typeof t;
  labelsEn: typeof t;
};
const modulePath = '/browser/workbench.js';
type RustBrowser = RichProseRuntime & {
  default(): Promise<unknown>;
  mount_share(english: boolean, callbacks: Adapters): { free(): void };
};
try {
  const browser = (await import(modulePath)) as RustBrowser;
  await browser.default();
  setRichProseRuntime(browser);
  const page = browser.mount_share(locale === 'en', {
    translate: t,
    localizeError: localizeMessage,
    localizeText,
    renderRich: prose,
    labelsZh: translator('zh'),
    labelsEn: translator('en'),
  });
  addEventListener('pagehide', event => {
    if (!event.persisted) page.free();
  });
} catch {
  $('#share-loading').hidden = true;
  $('#share-missing-text').textContent = t('暂时无法连接服务，请稍后重试。');
  $('#share-missing').hidden = false;
}
