import { findSourceMatches, type SourceMatch } from './sourceSearch';
import { leanTokens, type SourceSelection } from './sourceText';
import { leanOutline, type LeanHeading, type LeanHeadingKind } from './leanOutline';
import { render } from 'preact';
import { Icon } from './ui/Icon';
import { t } from '../i18n';

type Surface = {
  id: string;
  code: HTMLElement;
  scroll: HTMLElement;
  toolbar: HTMLElement;
  scope?: string;
  edit?: { source: string; open: (position: SourceSelection) => void };
};
const tokenKinds = ['comment', 'keyword', 'tactic', 'placeholder', 'string', 'number'] as const;
const headingKinds: Record<LeanHeadingKind, string> = {
  theorem: t('定理'),
  definition: t('定义'),
  structure: t('结构'),
  instance: t('实例'),
  axiom: t('公理'),
};
const canHighlight = () => typeof CSS !== 'undefined' && Boolean(CSS.highlights) && typeof Highlight !== 'undefined';
/** Windows high contrast paints every highlight in the selection colours, so token colours would read as matches there. */
const forcedColors = () => typeof matchMedia === 'function' && matchMedia('(forced-colors: active)').matches;
function Toolbar() {
  const button = (id: string, label: string, title: string, icon: string) => (
    <button type="button" id={id} class="icon-button" aria-label={label} title={title}>
      <Icon name={icon} />
    </button>
  );
  return (
    <>
      <div class="source-reader-tools">
        <span id="source-find-location" class="mono" role="status" />
        <button
          type="button"
          id="open-source-outline"
          class="source-find-toggle source-outline-toggle"
          aria-expanded="false"
          aria-controls="source-outline"
          title={t('按声明浏览源码')}
          hidden
        >
          <Icon name="list-tree" />
          {t('目录')}
          <span class="field-count" />
        </button>
        <button
          type="button"
          id="open-source-line"
          class="icon-button source-line-toggle"
          aria-label={t('跳转行号')}
          aria-expanded="false"
          aria-controls="source-line-controls"
          title={t('跳转行号（Ctrl / ⌘ G）')}
        >
          <Icon name="list-ordered" />
        </button>
        <button
          type="button"
          id="open-source-find"
          class="source-find-toggle"
          aria-expanded="false"
          aria-controls="source-find-controls"
          title={t('在源码中查找（Ctrl / ⌘ F）')}
        >
          <Icon name="search" />
          {t('查找源码')}
        </button>
        <button type="button" id="edit-source-location" class="source-find-toggle" hidden>
          <Icon name="square-pen" />
          {t('编辑此处')}
        </button>
      </div>
      <div class="source-find" id="source-find-controls" hidden>
        <div class="source-find-entry">
          <label for="source-find-input" class="sr-only">
            {t('查找源码文本')}
          </label>
          <input
            type="search"
            id="source-find-input"
            placeholder={t('查找文本…')}
            maxLength={256}
            autoComplete="off"
            spellcheck={false}
            aria-describedby="source-find-position source-find-location source-find-scope"
          />
          <span id="source-find-position" class="mono" role="status" aria-atomic="true">
            0/0
          </span>
        </div>
        <div class="source-find-actions">
          <button
            type="button"
            id="source-find-case"
            class="icon-button source-find-case"
            aria-label={t('区分大小写')}
            title={t('区分大小写')}
            aria-pressed="false"
          >
            Aa
          </button>
          {button('source-find-prev', t('上一个匹配'), t('上一个匹配（Shift+Enter）'), 'chevron-up')}
          {button('source-find-next', t('下一个匹配'), t('下一个匹配（Enter）'), 'chevron-down')}
          {button('close-source-find', t('关闭源码查找'), t('关闭源码查找（Esc）'), 'x')}
        </div>
      </div>
      <div class="source-line" id="source-line-controls" hidden>
        <div class="source-line-entry">
          <label for="source-line-input">{t('行号')}</label>
          <input
            type="number"
            id="source-line-input"
            min="1"
            step="1"
            inputMode="numeric"
            autoComplete="off"
            aria-describedby="source-line-range source-line-error source-find-scope"
          />
          <span id="source-line-range" class="mono" />
        </div>
        <div class="source-find-actions">
          {button('source-line-go', t('跳转至行'), t('跳转至行（Enter）'), 'corner-down-left')}
          {button('close-source-line', t('关闭行号定位'), t('关闭行号定位（Esc）'), 'x')}
        </div>
      </div>
      <nav class="source-outline" id="source-outline" aria-label={t('源码目录')} hidden />
      <p id="source-line-error" class="source-line-error" role="status" hidden />
      <p id="source-find-scope" class="source-find-scope" hidden />
    </>
  );
}
/** The file's declarations in order; each jumps to its first line. A placeholder left in a body is marked. */
function Outline(props: { headings: readonly LeanHeading[]; current?: number }) {
  return (
    <ol class="source-outline-list">
      {props.headings.map(item => (
        <li key={`${item.line}:${item.name}`}>
          <button
            type="button"
            class="source-outline-item"
            data-outline-line={item.line}
            aria-current={item.line === props.current ? 'location' : undefined}
            title={item.qualifiedName}
          >
            <span class="source-outline-kind">{item.keyword === 'lemma' ? t('引理') : headingKinds[item.kind]}</span>
            <code translate={false}>{item.name}</code>
            {item.sorry && <span class="badge warning">sorry</span>}
            <span class="source-outline-line mono">{item.line}</span>
          </button>
        </li>
      ))}
    </ol>
  );
}

export class SourceReader {
  private surface?: Surface;
  private identity = '';
  private node?: Text;
  private text = '';
  private opened = false;
  private lineOpened = false;
  private outlineOpened = false;
  private headings: LeanHeading[] = [];
  private drawnOutline?: { host: HTMLElement; headings: LeanHeading[]; current?: number };
  private lineInput = '1';
  private lineError = '';
  private lineStarts = [0];
  private targetLine?: number;
  private query = '';
  private caseSensitive = false;
  private matches: SourceMatch[] = [];
  private truncated = false;
  private index = 0;
  private searchSignature = '';
  private editLocation?: SourceSelection;

  constructor(private readonly expandDraft: () => void) {
    if (typeof matchMedia === 'function')
      matchMedia('(forced-colors: active)').addEventListener('change', () => this.paintSyntax());
  }

  update(surface?: Surface) {
    if (!surface) {
      this.surface = undefined;
      this.node = undefined;
      this.clearHighlights();
      return;
    }
    if (this.surface?.edit?.source !== surface.edit?.source) this.editLocation = undefined;
    if (this.identity !== surface.id) {
      this.identity = surface.id;
      this.opened = false;
      this.query = '';
      this.caseSensitive = false;
      this.index = 0;
      this.outlineOpened = false;
      this.lineOpened = false;
      this.lineInput = '1';
      this.lineError = '';
      this.targetLine = undefined;
      this.searchSignature = '';
      this.editLocation = undefined;
    }
    this.surface = surface;
    if (!surface.toolbar.hasChildNodes()) this.mount(surface.toolbar);
    const node = surface.code.firstChild;
    const source = surface.code.textContent ?? '';
    if (node !== this.node || source !== this.text) {
      this.editLocation = undefined;
      this.node = node instanceof Text ? node : undefined;
      this.text = source;
      this.lineStarts = [0];
      for (const match of source.matchAll(/\n/g)) this.lineStarts.push(match.index + 1);
      this.headings = leanOutline(source);
      if (this.targetLine && this.targetLine > this.lineStarts.length) this.targetLine = undefined;
      this.searchSignature = '';
      this.paintSyntax();
      this.paintLine();
    }
    this.refresh();
  }

  editingPosition(identity: string, source: string): SourceSelection | undefined {
    const surface = this.surface,
      position = this.editLocation;
    if (
      !surface?.edit ||
      !position ||
      surface.id !== identity ||
      surface.edit.source !== source ||
      surface.code.textContent !== this.text
    )
      return undefined;
    // A clipped draft can hand off a position only inside its exact displayed prefix.
    if (source !== this.text && !(surface.scope && source.startsWith(`${this.text}\n`))) return undefined;
    return { ...position };
  }

  private mount(toolbar: HTMLElement) {
    // Rendered once into the empty host; the reader then updates these controls in place.
    render(<Toolbar />, toolbar);
    toolbar.addEventListener('input', event => {
      if ((event.target as HTMLElement).id === 'source-line-input') {
        this.lineInput = (event.target as HTMLInputElement).value;
        this.lineError = '';
        this.renderControls();
        return;
      }
      if ((event.target as HTMLElement).id !== 'source-find-input') return;
      this.editLocation = undefined;
      this.query = (event.target as HTMLInputElement).value;
      this.index = 0;
      this.refresh();
      this.reveal();
    });
    toolbar.addEventListener('click', event => {
      const id = (event.target as Element).closest('button')?.id;
      const line = (event.target as Element).closest<HTMLElement>('[data-outline-line]')?.dataset.outlineLine;
      if (line) {
        this.goToLine(Number(line));
        return;
      }
      if (id === 'open-source-outline') this.outlineOpened ? this.close() : this.openOutline();
      if (id === 'open-source-find') this.opened ? this.close() : this.open();
      if (id === 'close-source-find') this.close();
      if (id === 'open-source-line') this.lineOpened ? this.close() : this.openLine();
      if (id === 'close-source-line') this.close();
      if (id === 'source-line-go') this.jumpToLine();
      if (id === 'edit-source-location' && this.surface?.edit) {
        const position = this.editingPosition(this.surface.id, this.surface.edit.source);
        if (position) this.surface.edit.open(position);
      }
      if (id === 'source-find-next') this.navigate(1);
      if (id === 'source-find-prev') this.navigate(-1);
      if (id === 'source-find-case') {
        this.editLocation = undefined;
        this.caseSensitive = !this.caseSensitive;
        this.index = 0;
        this.refresh();
        this.reveal();
      }
    });
  }

  handleKeydown(event: KeyboardEvent): boolean {
    const surface = this.surface,
      target = event.target;
    if (
      !surface ||
      !(target instanceof Node) ||
      document.querySelector('dialog[open]') ||
      event.isComposing ||
      (!surface.scroll.contains(target) && !surface.toolbar.contains(target))
    )
      return false;
    if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === 'f') {
      event.preventDefault();
      this.open();
      return true;
    }
    if ((event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'g') {
      event.preventDefault();
      this.openLine();
      return true;
    }
    if (
      (this.opened || this.lineOpened || this.outlineOpened) &&
      surface.toolbar.contains(target) &&
      event.key === 'Escape'
    ) {
      event.preventDefault();
      this.close();
      return true;
    }
    if (this.opened && target === surface.toolbar.querySelector('#source-find-input') && event.key === 'Enter') {
      event.preventDefault();
      this.navigate(event.shiftKey ? -1 : 1);
      return true;
    }
    if (this.lineOpened && target === surface.toolbar.querySelector('#source-line-input') && event.key === 'Enter') {
      event.preventDefault();
      this.jumpToLine();
      return true;
    }
    return false;
  }

  private open() {
    this.opened = true;
    this.lineOpened = false;
    this.outlineOpened = false;
    this.targetLine = undefined;
    this.paintLine();
    this.expandDraft();
    this.refresh();
    if (this.matches.length) this.reveal();
    const input = this.surface?.toolbar.querySelector<HTMLInputElement>('#source-find-input');
    input?.focus({ preventScroll: true });
    input?.select();
  }

  private close() {
    this.opened = false;
    this.lineOpened = false;
    this.outlineOpened = false;
    this.refresh();
    this.surface?.scroll.focus({ preventScroll: true });
  }

  private openLine() {
    this.opened = false;
    this.outlineOpened = false;
    this.lineOpened = true;
    this.lineError = '';
    this.expandDraft();
    this.refresh();
    const input = this.surface?.toolbar.querySelector<HTMLInputElement>('#source-line-input');
    input?.focus({ preventScroll: true });
    input?.select();
  }

  private openOutline() {
    this.opened = false;
    this.lineOpened = false;
    this.outlineOpened = true;
    this.expandDraft();
    this.refresh();
    const items = this.surface?.toolbar.querySelectorAll<HTMLElement>('.source-outline-item');
    (items && ([...items].find(item => item.getAttribute('aria-current')) ?? items[0]))?.focus({ preventScroll: true });
  }

  /** Brings `line` of the shown source to the middle of the view and marks it, as 跳转行号 does. */
  goToLine(line: number) {
    this.lineInput = String(line);
    this.outlineOpened = false;
    this.jumpToLine();
  }

  private jumpToLine() {
    const line = Number(this.lineInput),
      surface = this.surface;
    if (!surface) return;
    if (!/^\d+$/.test(this.lineInput) || !Number.isSafeInteger(line) || line < 1 || line > this.lineStarts.length) {
      this.lineError = t('请输入 1 至 {0} 之间的整数行号', this.lineStarts.length);
      this.renderControls();
      surface.toolbar.querySelector<HTMLInputElement>('#source-line-input')?.focus({ preventScroll: true });
      return;
    }
    this.targetLine = line;
    this.lineOpened = false;
    this.lineError = '';
    this.editLocation = { start: this.lineStarts[line - 1]!, end: this.lineStarts[line - 1]! };
    this.refresh();
    this.paintLine();
    const pre = surface.code.closest('pre')!;
    const style = getComputedStyle(pre),
      lineHeight = parseFloat(style.lineHeight);
    surface.scroll.scrollTo({
      top:
        surface.scroll.scrollTop +
        pre.getBoundingClientRect().top +
        parseFloat(style.paddingTop) +
        (line - 1) * lineHeight -
        surface.scroll.getBoundingClientRect().top -
        surface.scroll.clientTop -
        Math.max(0, (surface.scroll.clientHeight - lineHeight) / 2),
      left: 0,
      behavior: 'instant',
    });
    surface.scroll.focus({ preventScroll: true });
  }

  private refresh() {
    const surface = this.surface;
    if (!surface) return;
    const signature = JSON.stringify([this.text, this.query, this.caseSensitive, this.opened]);
    if (signature !== this.searchSignature) {
      this.searchSignature = signature;
      const result = findSourceMatches(this.text, this.opened ? this.query : '', this.caseSensitive);
      this.matches = result.matches;
      this.truncated = result.truncated;
      this.index = Math.max(0, Math.min(this.index, this.matches.length - 1));
      this.paintMatches();
    }
    this.renderControls();
  }

  private renderControls() {
    const toolbar = this.surface!.toolbar;
    const text = (selector: string, value: string) => {
      const target = toolbar.querySelector(selector)!;
      if (target.textContent !== value) target.textContent = value;
    };
    const controls = toolbar.querySelector<HTMLElement>('.source-find')!;
    if (controls.hidden === this.opened) controls.hidden = !this.opened;
    const toggle = toolbar.querySelector('#open-source-find')!;
    if (toggle.getAttribute('aria-expanded') !== String(this.opened))
      toggle.setAttribute('aria-expanded', String(this.opened));
    const input = toolbar.querySelector<HTMLInputElement>('#source-find-input')!;
    if (input.value !== this.query) input.value = this.query;
    const caseButton = toolbar.querySelector('#source-find-case')!;
    if (caseButton.getAttribute('aria-pressed') !== String(this.caseSensitive))
      caseButton.setAttribute('aria-pressed', String(this.caseSensitive));
    for (const id of ['source-find-prev', 'source-find-next']) {
      const button = toolbar.querySelector<HTMLButtonElement>(`#${id}`)!;
      if (button.disabled !== !this.matches.length) button.disabled = !this.matches.length;
    }
    text(
      '#source-find-position',
      `${this.matches.length ? this.index + 1 : 0}/${this.matches.length}${this.truncated ? '+' : ''}`,
    );
    const match = this.matches[this.index];
    text(
      '#source-find-location',
      this.opened && match
        ? t('第 {0} 行 · 第 {1} 列', match.line, match.column)
        : this.targetLine
          ? t('第 {0} 行 · 共 {1} 行', this.targetLine, this.lineStarts.length)
          : '',
    );
    const outlineToggle = toolbar.querySelector<HTMLElement>('#open-source-outline')!,
      outline = toolbar.querySelector<HTMLElement>('#source-outline')!;
    // A table of contents is worth a button only with more than one entry.
    const outlined = this.headings.length > 1,
      showOutline = outlined && this.outlineOpened;
    if (outlineToggle.hidden === outlined) outlineToggle.hidden = !outlined;
    if (outlineToggle.getAttribute('aria-expanded') !== String(showOutline))
      outlineToggle.setAttribute('aria-expanded', String(showOutline));
    text('#open-source-outline>.field-count', String(this.headings.length));
    if (outline.hidden === showOutline) outline.hidden = !showOutline;
    const current =
      this.targetLine === undefined ? undefined : this.headings.findLast(item => item.line <= this.targetLine!)?.line;
    const drawn = this.drawnOutline;
    if (showOutline && (drawn?.host !== outline || drawn.headings !== this.headings || drawn.current !== current)) {
      this.drawnOutline = { host: outline, headings: this.headings, current };
      render(<Outline headings={this.headings} current={current} />, outline);
    }
    const lineControls = toolbar.querySelector<HTMLElement>('#source-line-controls')!;
    if (lineControls.hidden === this.lineOpened) lineControls.hidden = !this.lineOpened;
    const lineToggle = toolbar.querySelector('#open-source-line')!;
    if (lineToggle.getAttribute('aria-expanded') !== String(this.lineOpened))
      lineToggle.setAttribute('aria-expanded', String(this.lineOpened));
    const lineInput = toolbar.querySelector<HTMLInputElement>('#source-line-input')!;
    if (lineInput.value !== this.lineInput) lineInput.value = this.lineInput;
    if (lineInput.max !== String(this.lineStarts.length)) lineInput.max = String(this.lineStarts.length);
    if (lineInput.getAttribute('aria-invalid') !== String(Boolean(this.lineError)))
      lineInput.setAttribute('aria-invalid', String(Boolean(this.lineError)));
    text('#source-line-range', t('/ {0} 行', this.lineStarts.length));
    text('#source-line-error', this.lineError);
    const lineError = toolbar.querySelector<HTMLElement>('#source-line-error')!;
    const showLineError = this.lineOpened && Boolean(this.lineError);
    if (lineError.hidden === showLineError) lineError.hidden = !showLineError;
    const scope = toolbar.querySelector<HTMLElement>('#source-find-scope')!;
    text('#source-find-scope', this.surface!.scope ?? '');
    const showScope = (this.opened || this.lineOpened) && Boolean(this.surface!.scope);
    if (scope.hidden === showScope) scope.hidden = !showScope;
    const position = this.surface!.edit && this.editingPosition(this.surface!.id, this.surface!.edit.source);
    const edit = toolbar.querySelector<HTMLElement>('#edit-source-location')!;
    if (edit.hidden === Boolean(position)) edit.hidden = !position;
    if (position) {
      const line = this.text.slice(0, position.start).split('\n').length;
      const label = t('编辑此处（第 {0} 行）', line);
      if (edit.title !== label) {
        edit.title = label;
        edit.setAttribute('aria-label', label);
      }
    }
  }

  private range(start: number, end: number) {
    if (!this.node) return undefined;
    const range = document.createRange();
    range.setStart(this.node, start);
    range.setEnd(this.node, end);
    return range;
  }

  private clearHighlights() {
    if (!canHighlight()) return;
    for (const key of [...tokenKinds.map(kind => `lean-${kind}`), 'source-matches', 'source-current', 'source-line'])
      CSS.highlights.delete(key);
  }

  private paintSyntax() {
    if (!canHighlight()) return;
    const groups = new Map(tokenKinds.map(kind => [kind, new Highlight()]));
    if (this.node && !forcedColors())
      for (const token of leanTokens(this.text)) {
        const range = this.range(token.start, token.end);
        if (range) groups.get(token.kind)!.add(range);
      }
    for (const [kind, highlight] of groups) CSS.highlights.set(`lean-${kind}`, highlight);
  }

  private paintMatches() {
    if (!canHighlight()) return;
    const matches = new Highlight(),
      active = new Highlight();
    matches.priority = 1;
    active.priority = 2;
    for (const [index, match] of this.matches.entries()) {
      const range = this.range(match.start, match.end);
      if (range) {
        matches.add(range);
        if (index === this.index) active.add(range);
      }
    }
    CSS.highlights.set('source-matches', matches);
    CSS.highlights.set('source-current', active);
  }

  private paintLine() {
    if (!canHighlight()) return;
    const highlight = new Highlight();
    highlight.priority = 1;
    if (this.targetLine) {
      const start = this.lineStarts[this.targetLine - 1]!;
      const end =
        this.lineStarts[this.targetLine] === undefined ? this.text.length : this.lineStarts[this.targetLine]! - 1;
      const range = this.range(start, end);
      if (range) highlight.add(range);
    }
    CSS.highlights.set('source-line', highlight);
  }

  private navigate(direction: number) {
    if (!this.matches.length) return;
    this.index = (this.index + direction + this.matches.length) % this.matches.length;
    this.paintMatches();
    this.reveal();
  }

  private reveal() {
    const match = this.matches[this.index],
      surface = this.surface;
    if (!surface || !match) return;
    this.editLocation = { start: match.start, end: match.end };
    this.renderControls();
    const range = this.range(match.start, match.end);
    const rect = range?.getClientRects()[0];
    if (!rect) return;
    const bounds = surface.scroll.getBoundingClientRect();
    const gutter =
      surface.scroll.querySelector('.source-line-numbers,.preview-line-numbers')?.getBoundingClientRect().width ?? 0;
    const width = surface.scroll.clientWidth - gutter;
    surface.scroll.scrollTo({
      top:
        surface.scroll.scrollTop + rect.top - bounds.top - Math.max(0, (surface.scroll.clientHeight - rect.height) / 2),
      left: surface.scroll.scrollLeft + rect.left - bounds.left - gutter - Math.max(8, (width - rect.width) / 2),
      behavior: 'instant',
    });
  }
}
