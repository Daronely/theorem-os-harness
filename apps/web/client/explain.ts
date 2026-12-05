import { createIcons, ArrowLeft } from 'lucide';
import {
  defaultProofId,
  type WebEffort,
  type WebExplanation,
  type WebExplanationDocument,
  type WebExplanationLines,
  type WebExplanationOverview,
  type WebExplanationReport,
  type WebExplanationSpan,
} from '../shared';
import { locale, mountLocaleSwitch, t } from '../i18n';
import { renderContentsRail, renderExplain, type ExplainView } from './explainView';
import { embeddedExplanationLean, type ExplanationLean, type StepRef } from './explainLeanRuntime';
import { correspondenceSpans, fragmentLadder } from './correspondence';
import { buildLeanRows, reportData, reportLeanRows } from './leanPane';
import { loadLeanSource } from './sourceText';
import { setEvidenceRuntime } from './evidenceRuntime';

/**
 * The explanation page (explain.html?run=…&target=…): read the natural-language proof or compare it with the accepted
 * Lean. Choosing a step's lines opens the source; choosing a Lean line finds its step; the panes can scroll together.
 * An offline report (informalize --phase report) embeds one approved explanation and never calls the server.
 */
createIcons({ icons: { ArrowLeft }, attrs: { 'aria-hidden': 'true' } });
const $ = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
mountLocaleSwitch($<HTMLButtonElement>('#locale-switch'));
$('#explain-prose-heading').textContent = t('自然语言证明');
const report = reportData<WebExplanationReport>();
const hosts = {
  toolbar: $('#explain-toolbar'),
  head: $('#explain-prose-head'),
  prose: $('#explain-prose'),
  dialog: $('#explain-dialog'),
  legend: $('#explain-lean-legend'),
  chosen: $('#explain-chosen'),
};
const split = $('#explain-split');
const leanScroll = $('#explain-lean'),
  proseScroll = $('#explain-prose'),
  dialog = $<HTMLDialogElement>('#explain-dialog');
const contentsRail = $('#explain-contents-rail');
const state = {
  runId: '',
  target: '',
  language: locale,
  overview: undefined as WebExplanationOverview | undefined,
  explanation: undefined as WebExplanation | undefined,
  document: undefined as WebExplanationDocument | undefined,
  documentError: undefined as string | undefined,
  active: undefined as StepRef | undefined,
  gap: undefined as number | undefined,
  chosen: new Set<number>(),
  detail: 'steps' as 'outline' | 'steps',
  opened: new Set<number>(),
  node: undefined as string | undefined,
  routeOpen: false,
  compare: false,
  pane: 'prose' as 'lean' | 'prose',
  sync: true,
  dialog: undefined as ExplainView['dialog'],
  busy: false,
  error: undefined as string | undefined,
};
// Keep the incoming reading location until the explanation has loaded.
let linked = location.hash;
let toastTimer: ReturnType<typeof setTimeout> | undefined, reportLink: { href: string; filename: string } | undefined;

type MutationResult =
  | { operation: 'generate' | 'cancel' | 'delete'; notice: string; visible: boolean }
  | { error: string; visible: boolean };
type HostedSnapshot = {
  explanation?: WebExplanation;
  document?: WebExplanationDocument;
  documentError?: string;
  busy: boolean;
  result?: MutationResult;
};
type HostedExplanation = {
  start(): Promise<
    | {
        overview: WebExplanationOverview;
        runId: string;
        target: string;
        language: typeof locale;
        back: string;
      }
    | undefined
  >;
  select(target: string, language: typeof locale): void;
  generate(key: string): void;
  cancel(): void;
  remove(): void;
  free(): void;
};
type ExplanationRuntime = NonNullable<Awaited<ReturnType<typeof loadLeanSource>>> & {
  HostedExplanation: new (
    language: typeof locale,
    translate: typeof t,
    update: (snapshot: HostedSnapshot) => void,
  ) => HostedExplanation;
  ExplanationLean: NonNullable<ReturnType<typeof embeddedExplanationLean>>;
};
let hosted: HostedExplanation | undefined;

const message = (error: unknown) => (error instanceof Error ? error.message : t('请求失败，请稍后重试。'));
function toast(text: string) {
  const target = $('#explain-toast');
  target.textContent = text;
  target.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    target.hidden = true;
  }, 3000);
}
const currentDocument = () => state.document;
// The Lean pane is drawn once per proof and only its row classes change, so a long proof is never re-rendered.
let leanRows: HTMLElement[] = [],
  drawnProof: string | undefined;
let NativeLean: ReturnType<typeof embeddedExplanationLean> | undefined;
let nativeLean: ExplanationLean | undefined;
const refStart = (ref: StepRef) => nativeLean?.ref_start(ref.section, ref.step, ref.statement ?? false);
function drawLean(proof: string) {
  if (drawnProof === proof) return;
  drawnProof = proof;
  const fragment = document.createDocumentFragment();
  leanRows = report ? reportLeanRows(proof) : buildLeanRows(proof);
  fragment.append(...leanRows);
  const code = $('#explain-lean-code');
  code.replaceChildren(fragment);
  nativeLean?.free();
  nativeLean = NativeLean ? new NativeLean(code) : undefined;
  $('#explain-lean-count').textContent = t('{0} 行', leanRows.length);
  painted = undefined;
}
let painted: WebExplanationDocument | undefined;
function markLean(explained?: WebExplanationDocument) {
  if (nativeLean && painted !== explained) {
    nativeLean.set_document(explained ? JSON.stringify(explained) : '');
    painted = explained;
  }
  nativeLean?.select(state.active?.section, state.active?.step, state.active?.statement ?? false, state.gap);
  if (!explained) {
    pinned = [];
    markUse(undefined);
  }
}
// Where a cited name or a linked phrase's Lean is written: its row is marked, and the text itself where the browser can
// highlight text ranges.
let pinned: WebExplanationSpan[] = [];
// How far out the last clicks on one 原题 fragment have stepped.
const ladder = fragmentLadder();
/** Marks the spans being pointed at; with none, the spans last clicked. */
function markUse(spans: readonly WebExplanationSpan[] | undefined) {
  nativeLean?.highlight(JSON.stringify(spans ?? pinned));
}
const useSpans = (element: HTMLElement): WebExplanationSpan[] =>
  nativeLean ? JSON.parse(nativeLean.linked_spans(element, true)) : [];

/** Where a linked phrase's Lean is written, or the Lean statement fragments of an original-problem fragment's pairs. */
const linkSpans = (element: HTMLElement): WebExplanationSpan[] => {
  if (element.dataset.correspondence !== undefined)
    return correspondenceSpans(currentDocument()?.problem?.correspondences ?? [], ladder.shown(element));
  return nativeLean ? JSON.parse(nativeLean.linked_spans(element, false)) : [];
};
const pointed = (target: HTMLElement) => {
  const use = target.closest<HTMLElement>('.explain-use[data-use]');
  if (use) return useSpans(use);
  const link = target.closest<HTMLElement>('[data-action="link"], [data-action="correspondence"]');
  return link ? linkSpans(link) : undefined;
};

function draw() {
  const overview = state.overview;
  if (!overview) return;
  const explanation = state.explanation,
    explained = currentDocument(),
    step = ladder.step();
  if (explained && linked) {
    openLinked(explained);
    return;
  }
  const layout = state.compare || !explained ? 'compare' : 'read';
  const layoutChanged = split.dataset.layout !== layout && !narrow();
  const reading = layoutChanged ? readingPosition() : undefined;
  const readingSection = state.dialog === 'contents' ? sectionAtReadingPosition() : undefined;
  if (layoutChanged) driver = undefined;
  renderExplain(hosts, {
    overview,
    target: state.target,
    language: state.language,
    pane: state.pane,
    compare: state.compare,
    sync: state.sync,
    ...(reportLink ? { report: reportLink } : {}),
    ...(explanation ? { explanation } : {}),
    ...(explained ? { document: explained } : {}),
    ...(state.documentError ? { documentError: state.documentError } : {}),
    ...(state.active ? { active: state.active } : {}),
    ...(state.gap !== undefined ? { gap: state.gap } : {}),
    chosen: state.chosen,
    ...(step ? { step } : {}),
    detail: state.detail,
    opened: state.opened,
    ...(state.node ? { node: state.node } : {}),
    routeOpen: state.routeOpen,
    onRouteToggle: open => {
      state.routeOpen = open;
    },
    onRouteSelect: id => {
      if (id !== state.node) {
        state.node = id;
        writeLink();
      }
    },
    ...(state.dialog ? { dialog: state.dialog } : {}),
    ...(readingSection === undefined ? {} : { readingSection }),
    busy: state.busy,
    ...(state.error ? { error: state.error } : {}),
    canReturn: depth > 0 && explained !== undefined,
    now: Date.now(),
    onRouteOpen: target => {
      const match = /^(section|step):(\d+)(?::(\d+))?$/u.exec(target);
      if (!match || !explained) return;
      const section = Number(match[2]),
        step = match[3] === undefined ? undefined : Number(match[3]);
      if (!explained.sections[section] || (step !== undefined && !explained.sections[section]!.steps[step])) return;
      const ref = { section, ...(step === undefined ? {} : { step }) };
      state.opened.add(section);
      select(ref, 'prose');
      const line = refStart(ref);
      requestAnimationFrame(() => {
        document.getElementById(`explain-section-${section}`)?.focus({ preventScroll: true });
        if (line && !narrow()) revealLine(line);
      });
    },
  });
  split.dataset.pane = state.pane;
  split.dataset.layout = layout;
  if (contentsDocument !== explained) {
    contentsDocument = explained;
    currentContentsItem?.removeAttribute('aria-current');
    currentContentsItem = undefined;
    readingSections = proseScroll.querySelectorAll<HTMLElement>('[data-reading-section]');
    renderContentsRail(contentsRail, explained);
  }
  if (reading?.anchor.isConnected) restoreReadingAnchor(reading.anchor, reading.offset);
  queueContentsPosition();
  markLean(explained);
  // The heading exists only while a dialog is drawn, so the name points at it only then.
  if (state.dialog) dialog.setAttribute('aria-labelledby', 'explain-dialog-heading');
  else dialog.removeAttribute('aria-labelledby');
  dialog.classList.toggle('is-contents', state.dialog === 'contents');
  if (state.dialog && !dialog.open) {
    dialog.showModal();
    if (state.dialog === 'contents') {
      const list = dialog.querySelector<HTMLElement>('.explain-contents-list');
      const current = list?.querySelector<HTMLElement>('[aria-current="location"]');
      if (list && current) revealContentsItem(list, current);
    }
  }
  if (!state.dialog && dialog.open) dialog.close();
}
const narrow = () => matchMedia('(max-width: 900px)').matches;
const comparing = () => state.compare && !narrow();
const smooth = () =>
  matchMedia('(prefers-reduced-motion: no-preference)').matches ? ('smooth' as const) : ('auto' as const);
const offsetIn = (scroll: HTMLElement, element: HTMLElement) =>
  element.getBoundingClientRect().top - scroll.getBoundingClientRect().top + scroll.scrollTop;
const anchorOf = (ref: StepRef) =>
  proseScroll.querySelector<HTMLElement>(
    ref.step === undefined
      ? `[data-anchor="${ref.section}"]:not([data-step])`
      : `[data-anchor="${ref.section}"][data-step="${ref.step}"]`,
  );
/** A pixel scroll position would point to different text after the column reflows. Keep a visible block in place. */
function readingPosition() {
  if (!proseScroll.scrollTop) return;
  const view = proseScroll.getBoundingClientRect();
  for (const anchor of proseScroll.querySelectorAll<HTMLElement>(
    '.explain-document :is([data-anchor], h1, h2, p, summary, .formal-original)',
  )) {
    const box = anchor.getBoundingClientRect();
    if (box.height && box.bottom > view.top && box.top < view.bottom) return { anchor, offset: box.top - view.top };
  }
}
function restoreReadingAnchor(anchor: HTMLElement, offset: number) {
  // If a clipped paragraph becomes shorter, keep at least one line visible.
  const visibleOffset = Math.max(offset, Math.min(0, 24 - anchor.getBoundingClientRect().height));
  proseScroll.scrollTop = offsetIn(proseScroll, anchor) - visibleOffset;
}
let contentsDocument: WebExplanationDocument | undefined;
let readingSections: NodeListOf<HTMLElement> | undefined;
let currentContentsItem: HTMLElement | undefined,
  contentsFrame = 0;
const wideContents = matchMedia('screen and (min-width: 1160px)');
const contentsRailVisible = () => wideContents.matches && split.dataset.layout === 'read' && !contentsRail.hidden;
const contentsItem = (section: number) =>
  contentsRail.querySelector<HTMLElement>(`[data-target="${section}"]`) ?? undefined;

/** Find the chapter at the top, leaving space for the scroll margin of a jump. The overview has no chapter. */
function sectionAtReadingPosition() {
  if (!readingSections?.length || !proseScroll.clientHeight) return;
  const { clientHeight, scrollHeight, scrollTop } = proseScroll;
  // A short final chapter cannot always reach the top of the pane.
  if (scrollTop > 0 && scrollHeight - clientHeight - scrollTop <= 1) return readingSections.length - 1;
  const top = proseScroll.getBoundingClientRect().top;
  let low = 0,
    high = readingSections.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (readingSections[mid]!.getBoundingClientRect().top <= top + 32) low = mid + 1;
    else high = mid;
  }
  const section = readingSections[low - 1];
  if (section && section.getBoundingClientRect().bottom > top) return low - 1;
}

function revealContentsItem(list: HTMLElement, item: HTMLElement) {
  const row = item.getBoundingClientRect(),
    area = list.getBoundingClientRect();
  const start = row.top - area.top,
    end = row.bottom - area.bottom + 6;
  if (start < 0) list.scrollTop += start;
  else if (end > 0) list.scrollTop += Math.min(start, end);
}

/** Scrolling moves the reading marker independently of the selected Lean declaration and the URL. */
function queueContentsPosition() {
  if (contentsFrame || !contentsRailVisible()) return;
  contentsFrame = requestAnimationFrame(() => {
    contentsFrame = 0;
    if (!contentsRailVisible()) return;
    const section = sectionAtReadingPosition();
    const next = section === undefined ? undefined : contentsItem(section);
    if (currentContentsItem === next) return;
    currentContentsItem?.removeAttribute('aria-current');
    currentContentsItem = next;
    if (!next) return;
    next.setAttribute('aria-current', 'location');
    const list = contentsRail.querySelector<HTMLElement>('.explain-rail-list')!;
    if (!contentsRail.contains(document.activeElement)) revealContentsItem(list, next);
  });
}
wideContents.addEventListener('change', queueContentsPosition);

function showLean() {
  if (narrow()) state.pane = 'lean';
  else state.compare = true;
}
// A programmatic reveal scrolls both panes itself; scroll sync stays out of the way until it settles.
let holdUntil = 0;
/** Brings a line into view, and across to `span` on it when given (else to the start of the lines). */
function revealLine(line: number, span?: WebExplanationSpan) {
  if (narrow() ? state.pane !== 'lean' : !state.compare) return;
  const row = leanRows[line - 1];
  if (!row) return;
  holdUntil = performance.now() + 700;
  leanScroll.scrollTo({
    top: Math.max(0, offsetIn(leanScroll, row) - leanScroll.clientHeight / 3),
    left: span ? (nativeLean?.span_scroll_left(leanScroll, span.line, span.start, span.end) ?? 0) : 0,
    behavior: smooth(),
  });
}
function revealStep(ref: StepRef) {
  const anchor = anchorOf(ref);
  if (!anchor) return;
  holdUntil = performance.now() + 700;
  proseScroll.scrollTo({ top: Math.max(0, offsetIn(proseScroll, anchor) - 16), behavior: smooth() });
}
/**
 * Marks a step, statement or declaration and brings the other side into view; on phones it switches to that side.
 * `gap` is a proof line no step quotes, `spans` where a clicked name is written; either replaces the lines shown.
 */
function select(ref: StepRef, show: 'lean' | 'prose', options: { gap?: number; spans?: WebExplanationSpan[] } = {}) {
  if (!currentDocument()) return;
  const singlePane = narrow();
  const moveFocus =
    singlePane && state.pane !== show && (show === 'lean' ? proseScroll : leanScroll).contains(document.activeElement);
  state.active = ref;
  state.gap = options.gap;
  state.chosen = new Set();
  ladder.reset();
  if (ref.step !== undefined) state.opened.add(ref.section);
  writeLink();
  pinned = options.spans ?? [];
  markUse(undefined);
  if (show === 'lean') showLean();
  else if (singlePane) state.pane = 'prose';
  draw();
  if (ref.statement) {
    const statement = anchorOf(ref)?.querySelector<HTMLDetailsElement>('.explain-statement-details');
    if (statement) statement.open = true;
  }
  // The pane may have just become visible; positions are only meaningful after layout.
  const span = options.spans?.[0];
  const line = show === 'lean' ? (span?.line ?? options.gap ?? refStart(ref) ?? 1) : undefined;
  requestAnimationFrame(() => {
    if (line !== undefined) revealLine(line, span);
    else revealStep(ref);
    if (moveFocus) (show === 'lean' ? leanScroll : proseScroll).focus({ preventScroll: true });
  });
}

/** The address names the chosen declaration and step, so a copied link opens the same place. The entry's state is kept. */
function writeLink() {
  const ref = state.active,
    name = ref && currentDocument()?.sections[ref.section]?.name;
  const place = new URLSearchParams({
    ...(name ? { at: name, ...(ref.step === undefined ? {} : { step: String(ref.step + 1) }) } : {}),
    ...(state.detail === 'outline' ? { view: 'outline' } : {}),
    ...(state.node ? { node: state.node } : {}),
  });
  try {
    history.replaceState(history.state, '', `${location.pathname}${location.search}${place.size ? `#${place}` : ''}`);
  } catch {
    /* A copy opened without history keeps working. */
  }
}
/** Opens the place a link named, once its explanation is read; a name the proof no longer has is ignored. */
function openLinked(explained: WebExplanationDocument) {
  const fragment = linked.slice(1);
  linked = '';
  const place = new URLSearchParams(fragment);
  // Older links from the workbench named the declaration by its position.
  const previousAnchor = /^explain-section-(\d+)$/u.exec(fragment);
  if (place.get('view') === 'outline') state.detail = 'outline';
  if (place.has('node')) {
    state.node = place.get('node')!;
    state.routeOpen = true;
  }
  const section = previousAnchor
    ? Number(previousAnchor[1])
    : explained.sections.findIndex(item => item.name === place.get('at'));
  const declaration = explained.sections[section];
  if (!declaration) {
    if (previousAnchor || place.has('at') || place.has('node') || place.has('view')) writeLink();
    draw();
    return;
  }
  const step = Number(place.get('step')) - 1;
  const ref: StepRef = { section, ...(Number.isInteger(step) && declaration.steps[step] ? { step } : {}) };
  state.opened.add(section);
  select(ref, 'prose');
  const line = refStart(ref);
  requestAnimationFrame(() => {
    if (line && !narrow()) revealLine(line);
  });
}

// A link pasted into the open page moves to its place too. Going back or forward to a jump's entry is restored by popstate instead.
window.addEventListener('hashchange', () => {
  if (entryOf(history.state)) return;
  linked = location.hash;
  if (linked) draw();
});

/**
 * A jump between sections remembers where the reader was, and
 * the browser's Back (or the head's button) returns there. Entries keep the address, so an offline report keeps its file.
 */
type RailPlace = { target: number; reading?: { ref: StepRef; offset: number } };
type Place = {
  prose: number;
  lean: number;
  pane: 'lean' | 'prose';
  compare?: boolean;
  active?: StepRef;
  gap?: number;
  detail?: 'outline' | 'steps';
  contents?: boolean;
  rail?: RailPlace;
  opened?: number[];
  nextFrom?: number;
  mainline?: { stage: string; section: number };
  use?: { section: string; step: string; use: string };
};
type Entry = {
  explain: 'place' | 'jump';
  target: string;
  language: 'zh' | 'en';
  depth: number;
  place?: Place;
  section?: number;
  unfold?: boolean;
};
// How many jumps the current entry is from the reader's first; the head offers the way back while it is above zero.
let depth = 0,
  returning = false;
const entryOf = (value: unknown) => ((value as Partial<Entry> | null)?.explain ? (value as Entry) : undefined);
function jump(action: HTMLElement, keyboard: boolean) {
  const section = Number(action.dataset.target),
    { action: kind, section: from = '', step = '', use = '' } = action.dataset;
  const fromCitation = kind === 'use',
    fromContents = kind === 'contents-jump',
    fromRail = kind === 'contents-rail-jump';
  // Remember the visible text as well as its pixels for a return after the reader resizes the window.
  const rail: RailPlace | undefined = fromRail ? { target: section } : undefined;
  const railAnchor = rail && readingPosition()?.anchor.closest<HTMLElement>('[data-anchor]');
  if (rail && railAnchor)
    rail.reading = { ref: refOf(railAnchor), offset: offsetIn(proseScroll, railAnchor) - proseScroll.scrollTop };
  if (fromRail) state.pane = 'prose';
  const place: Place = {
    prose: proseScroll.scrollTop,
    lean: leanScroll.scrollTop,
    pane: state.pane,
    compare: state.compare,
    detail: state.detail,
    ...(state.active ? { active: state.active } : {}),
    ...(state.gap !== undefined ? { gap: state.gap } : {}),
    ...(state.detail === 'outline' ? { opened: [...state.opened] } : {}),
    ...(fromContents ? { contents: true } : {}),
    ...(rail ? { rail } : {}),
    ...(kind === 'mainline-jump' ? { mainline: { stage: action.dataset.stage!, section } } : {}),
    ...(kind === 'section-next' ? { nextFrom: Number(from) } : {}),
    ...(fromCitation ? { use: { section: from, step, use } } : {}),
  };
  const at = { target: state.target, language: state.language };
  try {
    history.replaceState({ explain: 'place', ...at, depth, place } satisfies Entry, '');
    history.pushState({ explain: 'jump', ...at, depth: depth + 1, section, unfold: !fromCitation } satisfies Entry, '');
    depth += 1;
  } catch {
    /* A copy opened without history still jumps; there is just no way back. */
  }
  if (fromContents) state.dialog = undefined;
  showDeclaration(section, !fromCitation);
  if (keyboard || fromContents || fromRail)
    requestAnimationFrame(() => document.getElementById(`explain-section-${section}`)?.focus({ preventScroll: true }));
}
function showDeclaration(section: number, unfold = false) {
  if (unfold) state.opened.add(section);
  select({ section }, 'prose');
  if (unfold && !narrow())
    requestAnimationFrame(() => {
      const line = currentDocument()?.sections[section]?.lines.start;
      if (line !== undefined) revealLine(line);
    });
}
/** Restore the same step, pane and scroll, and return focus to the jump control. */
function restore(place: Place) {
  state.active = place.active;
  state.gap = place.gap;
  state.chosen = new Set();
  pinned = [];
  ladder.reset();
  if (place.detail) state.detail = place.detail;
  state.opened = new Set(place.opened);
  if (narrow()) state.pane = place.pane;
  else if (place.compare !== undefined) state.compare = place.compare;
  draw();
  markUse(undefined);
  const refocus = returning;
  requestAnimationFrame(() => {
    holdUntil = performance.now() + 700;
    const fromContents = place.contents || place.rail;
    const railOrigin = place.rail && contentsRailVisible() ? contentsItem(place.rail.target) : undefined;
    const origin = fromContents
      ? '[data-action="contents"]'
      : place.use
        ? `[data-action="use"][data-section="${place.use.section}"][data-step="${place.use.step}"][data-use="${place.use.use}"]`
        : place.mainline
          ? `[data-action="mainline-jump"][data-stage="${place.mainline.stage}"][data-target="${place.mainline.section}"]`
          : place.nextFrom === undefined
            ? '[data-action="proof-jump"]'
            : `[data-action="section-next"][data-section="${place.nextFrom}"]`;
    const control = railOrigin ?? (fromContents ? hosts.head : proseScroll).querySelector<HTMLElement>(origin);
    const related = place.mainline ? control?.closest<HTMLDetailsElement>('details') : undefined;
    if (related) related.open = true;
    const reading = place.rail?.reading,
      anchor = reading && anchorOf(reading.ref);
    if (reading && anchor) restoreReadingAnchor(anchor, reading.offset);
    else proseScroll.scrollTop = place.prose;
    leanScroll.scrollTop = place.lean;
    const focused = document.activeElement;
    if (refocus || !focused || focused === document.body || proseScroll.contains(focused)) {
      if (railOrigin) revealContentsItem(contentsRail.querySelector<HTMLElement>('.explain-rail-list')!, railOrigin);
      control?.focus({ preventScroll: true });
    }
  });
}
addEventListener('popstate', event => {
  const entry = entryOf(event.state),
    address = new URLSearchParams(location.search);
  if (state.dialog === 'contents') state.dialog = undefined;
  // An entry of another target or language (the reader switched since) opens that explanation first.
  const target = entry?.target ?? (report ? state.target : (address.get('target') ?? state.target));
  const language = entry?.language ?? (report ? state.language : address.get('language') === 'en' ? 'en' : 'zh');
  if (state.overview && (target !== state.target || language !== state.language)) openExplanation(target, language);
  depth = entry?.depth ?? 0;
  if (entry?.place) restore(entry.place);
  else if (entry?.section !== undefined) showDeclaration(entry.section, entry.unfold);
  else draw();
  returning = false;
});

// Scroll sync: the pane the reader is moving leads, the other follows; a programmatic scroll never leads.
let driver: 'lean' | 'prose' | undefined,
  frame = 0;
for (const [pane, element] of [
  ['lean', leanScroll],
  ['prose', proseScroll],
] as const)
  for (const type of ['pointerdown', 'wheel', 'touchstart', 'keydown'])
    element.addEventListener(
      type,
      () => {
        driver = pane;
      },
      { passive: true },
    );
function follow(from: 'lean' | 'prose') {
  if (from !== driver || !state.sync || !comparing() || performance.now() < holdUntil || frame) return;
  frame = requestAnimationFrame(() => {
    frame = 0;
    // The reader may have switched layout or started a reveal after this sync frame was queued.
    if (from !== driver || !state.sync || !comparing() || performance.now() < holdUntil) return;
    if (!currentDocument() || !leanRows.length) return;
    if (from === 'prose') alignLean();
    else alignProse();
  });
}
leanScroll.addEventListener('scroll', () => follow('lean'), { passive: true });
proseScroll.addEventListener(
  'scroll',
  () => {
    follow('prose');
    queueContentsPosition();
  },
  { passive: true },
);
// Rows have one height, so a line's position is arithmetic; the margin keeps the followed line off the very top.
const rowHeight = () => leanRows[0]?.offsetHeight || 20,
  firstRow = () => (leanRows[0] ? offsetIn(leanScroll, leanRows[0]) : 0),
  margin = 24;
function alignLean() {
  if (proseScroll.scrollTop <= 0) {
    leanScroll.scrollTop = 0;
    return;
  }
  const top = proseScroll.getBoundingClientRect().top;
  const anchors = [...proseScroll.querySelectorAll<HTMLElement>('[data-anchor]')];
  // Anchors stack in reading order, so the first one still below the top is found by halving, also in a long proof.
  let low = 0,
    high = anchors.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (anchors[middle]!.getBoundingClientRect().bottom > top + 8) high = middle;
    else low = middle + 1;
  }
  const anchor = anchors[low] ?? anchors.at(-1);
  if (!anchor) return;
  const ref: StepRef = {
    section: Number(anchor.dataset.anchor),
    ...(anchor.dataset.step ? { step: Number(anchor.dataset.step) } : {}),
  };
  const raw = nativeLean?.anchor_span(ref.section, ref.step);
  if (!raw) return;
  const span = JSON.parse(raw) as WebExplanationLines,
    box = anchor.getBoundingClientRect();
  const fraction = Math.min(1, Math.max(0, (top - box.top) / Math.max(1, box.height)));
  const line = span.start + fraction * (span.end - span.start + 1);
  leanScroll.scrollTop = Math.max(0, firstRow() + (line - 1) * rowHeight() - margin);
}
function alignProse() {
  if (leanScroll.scrollTop <= 0) {
    proseScroll.scrollTop = 0;
    return;
  }
  const raw = nativeLean?.prose_at((leanScroll.scrollTop + margin - firstRow()) / rowHeight() + 1);
  if (!raw) return;
  const place = JSON.parse(raw) as { ref: StepRef; fraction: number };
  const anchor = anchorOf(place.ref) ?? anchorOf({ section: place.ref.section });
  if (!anchor) return;
  proseScroll.scrollTop = Math.max(0, offsetIn(proseScroll, anchor) + place.fraction * anchor.offsetHeight - 8);
}
const refOf = (element: HTMLElement): StepRef => ({
  section: Number(element.dataset.section ?? element.dataset.anchor),
  ...(element.dataset.step ? { step: Number(element.dataset.step) } : {}),
  ...(element.dataset.statement !== undefined ? { statement: true as const } : {}),
});
const selecting = () => !(getSelection()?.isCollapsed ?? true);
/**
 * Pairs chosen by an original-problem fragment or pair (another click on the same fragment, or the phone's button above
 * the Lean, steps out to a longer one): their Lean statement fragments are marked and shown, the chosen step kept.
 */
function point(chosen: readonly number[]) {
  const spans = correspondenceSpans(currentDocument()?.problem?.correspondences ?? [], chosen);
  pinned = spans;
  state.chosen = new Set(chosen);
  if (spans.length) showLean();
  draw();
  markUse(undefined);
  if (!spans.length) {
    toast(t('Lean 源码里没有原样写出这一段；审核模型可能引用了 Lean 展开后的类型'));
    return;
  }
  requestAnimationFrame(() => revealLine(spans[0]!.line, spans[0]));
}
document.addEventListener('click', event => {
  const target = event.target as HTMLElement;
  const row = target.closest<HTMLElement>('.lean-row');
  if (row && !selecting()) {
    const raw = nativeLean?.step_at_line(Number(row.dataset.line));
    if (raw) {
      const { gap, ...ref } = JSON.parse(raw) as StepRef & { gap?: number };
      select(ref, 'prose', gap === undefined ? {} : { gap });
    }
    return;
  }
  const action = target.closest<HTMLElement>('[data-action]');
  if (action?.dataset.action === 'correspondence') {
    if (!selecting()) point(ladder.climb(action));
    return;
  }
  if (action?.dataset.action === 'wider') {
    const next = ladder.next();
    if (next) point(next);
    return;
  }
  if (!action) {
    if (!narrow() && !state.compare) return;
    // Opening a disclosure does not choose Lean lines; its explicit links can still do so.
    if (target.closest('.explain-reviews') && !target.closest('.explain-statement')) return;
    // A click on a step's or statement's text marks its Lean lines, unless the reader is selecting text.
    const step = target.closest<HTMLElement>('.explain-steps > li[data-step]');
    const statement = !step && target.closest<HTMLElement>('.explain-statement-block');
    if (selecting()) return;
    if (step) select(refOf(step), 'lean');
    else if (statement) select({ section: Number(statement.dataset.anchor), statement: true }, 'lean');
    return;
  }
  const name = action.dataset.action;
  if (name === 'skip-proof' && state.overview) {
    event.preventDefault();
    (narrow() && state.pane === 'lean' ? leanScroll : proseScroll).focus({ preventScroll: true });
  } else if (name === 'lines') select(refOf(action), 'lean');
  // A linked phrase chooses its step or statement and marks where its Lean is written.
  else if (name === 'link') {
    if (!selecting()) select(refOf(action), 'lean', { spans: linkSpans(action) });
  } else if (
    name === 'use' ||
    name === 'proof-jump' ||
    name === 'contents-jump' ||
    name === 'contents-rail-jump' ||
    name === 'mainline-jump' ||
    name === 'section-next'
  )
    jump(action, event.detail === 0);
  else if (name === 'return') {
    returning = true;
    history.back();
  } else if (name === 'use-lean') select(refOf(action), 'lean', { spans: useSpans(action) });
  else if (name === 'generate' || name === 'cancel' || name === 'delete' || name === 'contents') {
    state.dialog = name;
    state.error = undefined;
    draw();
  } else if (name === 'close-dialog') {
    state.dialog = undefined;
    draw();
  } else if (name === 'confirm-cancel') hosted?.cancel();
  else if (name === 'confirm-delete') hosted?.remove();
  else if (name === 'detail') {
    state.detail = action.dataset.detail === 'outline' ? 'outline' : 'steps';
    state.opened = new Set(state.active?.step === undefined ? [] : [state.active.section]);
    writeLink();
    draw();
  } else if (name === 'unfold') {
    state.opened.add(Number(action.dataset.section));
    draw();
  } else if (name === 'layout') {
    const explained = currentDocument(),
      compare = action.dataset.layout === 'compare';
    if (!explained || compare === state.compare) return;
    state.compare = compare;
    draw();
    if (compare) alignLean();
  } else if (name === 'pane') {
    state.pane = action.dataset.pane === 'lean' ? 'lean' : 'prose';
    draw();
  } else if (name === 'language' && action.dataset.language !== state.language)
    choose(state.target, action.dataset.language === 'en' ? 'en' : 'zh');
});
document.addEventListener('change', event => {
  const target = event.target as HTMLElement;
  if (target instanceof HTMLSelectElement && target.id === 'explain-target-select')
    choose(target.value, state.language);
  if (target instanceof HTMLInputElement && target.id === 'explain-sync') {
    state.sync = target.checked;
    draw();
  }
});
// Pointing at a step or statement previews its Lean lines; at a cited name or a linked phrase, where its Lean is written.
proseScroll.addEventListener('mouseover', event => {
  const target = event.target as HTMLElement;
  const step = target.closest<HTMLElement>('.explain-steps > li[data-step]'),
    statement = !step && target.closest<HTMLElement>('.explain-statement-block');
  const ref = step
    ? refOf(step)
    : statement
      ? { section: Number(statement.dataset.anchor), statement: true as const }
      : undefined;
  nativeLean?.hover(ref?.section, ref?.step, ref?.statement ?? false);
  markUse(pointed(target));
});
proseScroll.addEventListener('mouseleave', () => {
  nativeLean?.hover(undefined, undefined, false);
  markUse(undefined);
});
proseScroll.addEventListener('focusin', event => {
  const spans = pointed(event.target as HTMLElement);
  if (spans) markUse(spans);
});
proseScroll.addEventListener('focusout', () => markUse(undefined));
// Linked phrases are focusable spans (a formula cannot sit in a button); Enter and Space choose them like a click.
proseScroll.addEventListener('keydown', event => {
  const target = event.target as HTMLElement;
  if ((event.key === 'Enter' || event.key === ' ') && target.matches('[role="button"][data-action]')) {
    event.preventDefault();
    target.click();
  }
});
dialog.addEventListener('submit', event => {
  event.preventDefault();
  const key = (event.target as HTMLFormElement).querySelector<HTMLInputElement>('[name="apiKey"]');
  hosted?.generate(key?.value.trim() ?? '');
});
// Escape is ignored while a request runs, so its answer is never lost behind a closed dialog.
dialog.addEventListener('cancel', event => {
  if (state.busy) event.preventDefault();
});
dialog.addEventListener('close', () => {
  if (state.dialog) {
    state.dialog = undefined;
    state.error = undefined;
    draw();
  }
});

function showHosted(snapshot: HostedSnapshot) {
  state.explanation = snapshot.explanation;
  state.document = snapshot.document;
  state.documentError = snapshot.documentError;
  state.busy = snapshot.busy;
  const result = snapshot.result;
  if (result && 'notice' in result) {
    state.dialog = undefined;
    state.error = undefined;
    if (result.operation === 'delete' && result.visible) {
      state.active = undefined;
      state.gap = undefined;
      state.compare = false;
      state.chosen = new Set();
      pinned = [];
      ladder.reset();
    }
    toast(result.notice);
  } else if (result && 'error' in result) {
    if (result.visible) state.error = result.error;
    else state.dialog = undefined;
  } else if (state.busy) state.error = undefined;
  draw();
}

/** Shows a target's explanation in a language from the top; `choose` also writes it into the address. */
function openExplanation(target: string, language: 'zh' | 'en') {
  state.target = target;
  state.language = language;
  state.active = undefined;
  state.gap = undefined;
  state.documentError = undefined;
  state.opened = new Set();
  state.node = undefined;
  state.routeOpen = false;
  state.compare = false;
  state.chosen = new Set();
  pinned = [];
  ladder.reset();
  proseScroll.scrollTop = 0;
  if (hosted) hosted.select(target, language);
  else draw();
}
function choose(target: string, language: 'zh' | 'en') {
  // The entry now holds the new explanation; jumps before it stay behind Back, with their own target and language.
  if (!report) history.replaceState(null, '', `?${new URLSearchParams({ run: state.runId, target, language })}`);
  depth = 0;
  openExplanation(target, language);
}
function missing(text: string) {
  $('#explain-page-heading').hidden = true;
  $('#explain-loading').hidden = true;
  $('#explain-missing-text').textContent = text;
  $('#explain-missing').hidden = false;
}
/** An offline report: the embedded explanation shown as an approved one, with nothing to fetch, generate or delete. */
function openReport(data: WebExplanationReport) {
  const { document: explained } = data,
    id = 'report';
  const explanation: WebExplanation = {
    id,
    runId: id,
    target: explained.target,
    language: explained.language,
    status: 'approved',
    createdAt: '',
    updatedAt: '',
    model: explained.model,
    effort: explained.effort as WebExplanation['effort'],
    maxRunSeconds: 0,
    maxTotalTokens: 0,
  };
  state.overview = {
    run: {
      id,
      title: data.title,
      environment: data.environment,
      providerId: '',
      model: explained.model,
      effort: explained.effort as WebEffort,
      proof: data.proof,
    },
    targets: [{ name: explained.target, declarations: explained.metrics.declarations }],
    explanations: [explanation],
    generation: { available: false, reason: 'runtime' },
  };
  state.explanation = explanation;
  state.document = explained;
  state.target = explained.target;
  state.language = explained.language;
  reportLink = {
    href: URL.createObjectURL(new Blob([data.markdown], { type: 'text/markdown;charset=utf-8' })),
    filename: data.filename,
  };
  $('#explain-back').hidden = true;
  $('.brand').removeAttribute('href');
  // A proof id derived from the target repeats the name the toolbar shows, so only a chosen one goes in the top bar.
  const named = data.title !== defaultProofId(explained.target);
  document.title = `${named ? data.title : explained.target} · ${t('证明讲解')} · TheoremOS`;
  $('#explain-run-title').textContent = named ? data.title : '';
  $('#explain-run-title').hidden = !named;
  drawLean(data.proof);
  $('#explain-loading').hidden = true;
  $('#explain-content').hidden = false;
  choose(state.target, state.language);
}
async function start() {
  if (report) {
    NativeLean = embeddedExplanationLean();
    openReport(report);
    return;
  }
  try {
    const runtime = (await loadLeanSource()) as ExplanationRuntime | undefined;
    if (!runtime) throw new Error(t('请求失败，请稍后重试。'));
    setEvidenceRuntime(runtime);
    const controller = new runtime.HostedExplanation(locale, t, showHosted);
    const saved = await controller.start();
    if (!saved) return;
    hosted = controller;
    const dispose = (event: PageTransitionEvent) => {
      if (event.persisted) return;
      window.removeEventListener('pagehide', dispose);
      hosted = undefined;
      controller.free();
    };
    window.addEventListener('pagehide', dispose);
    const { overview, runId, target, language, back } = saved;
    state.runId = runId;
    $<HTMLAnchorElement>('#explain-back').href = back;
    state.overview = overview;
    document.title = `${overview.run.title} · ${t('证明讲解')} · TheoremOS`;
    $('#explain-run-title').textContent = overview.run.title;
    NativeLean = runtime.ExplanationLean;
    drawLean(overview.run.proof);
    $('#explain-loading').hidden = true;
    $('#explain-content').hidden = false;
    choose(target, language);
  } catch (error) {
    missing(message(error));
  }
}
void start();
