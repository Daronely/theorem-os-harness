import { leanLines } from './explainText';

/**
 * The Lean pane for the explanation page: one row per line (number, margin mark, highlighted
 * text), built once; pages change only row classes and text-range highlights. Each row carries its indentation (at most
 * 8 spaces) as `--indent`, so a line wrapped on a phone hangs under its own text.
 */
export function buildLeanRows(source: string): HTMLElement[] {
  return leanLines(source).map((segments, index) => {
    const row = document.createElement('div'),
      number = document.createElement('span'),
      gutter = document.createElement('span'),
      text = document.createElement('span'),
      line = segments.map(segment => segment.text).join('');
    row.className = 'lean-row';
    row.dataset.line = String(index + 1);
    row.style.setProperty('--indent', String(Math.min(8, line.length - line.trimStart().length)));
    number.className = 'lean-line-number';
    number.textContent = String(index + 1);
    number.setAttribute('aria-hidden', 'true');
    gutter.className = 'lean-mark';
    gutter.setAttribute('aria-hidden', 'true');
    text.className = 'lean-text';
    for (const segment of segments) {
      if (!segment.kind) {
        text.append(segment.text);
        continue;
      }
      const token = document.createElement('span');
      token.className = `lean-tok-${segment.kind}`;
      token.textContent = segment.text;
      text.append(token);
    }
    row.append(number, gutter, text);
    return row;
  });
}

/** The embedded payload of an offline report page, or undefined on the served page. */
export function reportData<T>(): T | undefined {
  const element = document.getElementById('report-data');
  return element?.textContent ? (JSON.parse(element.textContent) as T) : undefined;
}

/** Native offline exports include highlighted rows in the HTML. Older reports can still render their source. */
export function reportLeanRows(source: string): HTMLElement[] {
  const template = document.querySelector<HTMLTemplateElement>('template#report-lean-rows');
  return template ? (Array.from(template.content.children) as HTMLElement[]) : buildLeanRows(source);
}
