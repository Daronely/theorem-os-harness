import { ArrowRight, ArrowUpRight, createIcons, Download, Play, RotateCcw, Send, ShieldCheck } from 'lucide';
import { locale } from '../i18nLocale';
import { loadMath, onMathReady, type MathRuntime } from './mathAssets';

function renderMath(root: HTMLElement) {
  for (const element of root.querySelectorAll<HTMLElement>('[data-practice-math]')) {
    const source = element.textContent ?? '';
    let stopWaiting: (() => void) | undefined;
    function render(math: MathRuntime) {
      stopWaiting?.();
      try {
        math.render(source, element, {
          throwOnError: true,
          trust: false,
          strict: 'ignore',
          maxSize: 20,
          maxExpand: 1000,
          output: 'htmlAndMathml',
        });
        element.classList.remove('math-source');
        element.dataset.mathState = 'ready';
      } catch {
        element.textContent = source;
        element.dataset.mathState = 'source';
      }
    }
    element.dataset.mathState = 'loading';
    void loadMath().then(render, () => {
      element.dataset.mathState = 'source';
      stopWaiting = onMathReady(render);
    });
  }
}

function renderIcons(root: HTMLElement) {
  createIcons({
    root,
    icons: { ArrowRight, ArrowUpRight, Download, Play, RotateCcw, Send, ShieldCheck },
    attrs: { 'aria-hidden': 'true' },
  });
}

const root = document.getElementById('practice-root');
if (root) {
  const modulePath = '/browser/workbench.js';
  try {
    const browser = (await import(modulePath)) as {
      default(): Promise<unknown>;
      mount_practice_page(english: boolean, math: typeof renderMath, icons: typeof renderIcons): { free(): void };
    };
    await browser.default();
    const page = browser.mount_practice_page(locale === 'en', renderMath, renderIcons);
    addEventListener('pagehide', event => {
      if (!event.persisted) page.free();
    });
  } catch {
    root.textContent = locale === 'en' ? 'Could not open the research exercise.' : '暂时无法打开研究演练。';
  }
}
