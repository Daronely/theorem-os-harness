import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { webFormalizationRelationRank, type WebExplanationSpan, type WebFormalizationCorrespondence } from '../shared';
import { t } from '../i18n';
import { quotePieces, quoteRange, wholeQuotes, type QuotePiece } from './explainText';
import { Rich, type RichLink } from './richText';
import { Icon } from './ui/Icon';

/**
 * How the original problem and a Lean statement correspond, as the formalization reviewers recorded it; shared by the
 * explanation page's 「原题」 card and the formalization comparison page. Every mark and item carries
 * data-action="correspondence" and data-correspondence, indices into the list separated by spaces (a pair carries its
 * own), which the page handles through fragmentLadder.
 */
export const aspectLabels: Record<WebFormalizationCorrespondence['aspect'], string> = {
  domains: t('对象与取值范围'),
  assumptions: t('假设'),
  conclusions: t('结论'),
  definitions: t('用到的定义'),
  quantifierScope: t('量词范围'),
  instanceCoherence: t('类型类实例'),
};
export const relationLabels: Record<WebFormalizationCorrespondence['relation'], string> = {
  direct: t('直接对应'),
  equivalent: t('等价改写'),
  mismatch: t('不一致'),
  unresolved: t('未能判定'),
};
/**
 * Where the original is underlined, one run per piece: the correspondences found in it, less any quoting the whole
 * problem when a finer fragment is found, since a mark over everything would cover the others; those still count as
 * around every piece. Each word goes to the shortest fragment around it whose Lean is found (see quotePieces).
 */
export function originalPieces(
  original: string,
  correspondences: readonly WebFormalizationCorrespondence[],
): QuotePiece[] {
  const whole = wholeQuotes(
    original,
    correspondences.map(item => (item.originalStart === null ? null : item.original)),
  );
  return quotePieces(
    original,
    correspondences.map((item, index) =>
      item.originalStart === null || item.originalEnd === null
        ? null
        : { start: item.originalStart, end: item.originalEnd, placed: item.lean.length > 0, hidden: whole.has(index) },
    ),
  );
}

/**
 * The original problem with the fragments the reviewers matched marked; pointing at one marks its Lean, and pointing
 * again steps out to the longer fragments around it (data-wider, one list of pairs per step, separated by `;`). The text
 * the pairs in `active` quote is tinted.
 */
type OriginalProps = {
  original: string;
  correspondences: readonly WebFormalizationCorrespondence[];
  active?: ReadonlySet<number>;
};

export function OriginalText(props: OriginalProps) {
  return (
    <p class="explain-rich formal-original">
      <OriginalProse {...props} />
    </p>
  );
}

function OriginalProse(props: OriginalProps & { pieces?: readonly QuotePiece[] }) {
  const links: RichLink[] = (props.pieces ?? originalPieces(props.original, props.correspondences)).map(piece => {
    const items = piece.quotes.map(index => props.correspondences[index]!);
    const weakest = items.reduce((a, b) =>
      webFormalizationRelationRank[b.relation] > webFormalizationRelationRank[a.relation] ? b : a,
    );
    const titles = [...new Set(items.map(item => `${aspectLabels[item.aspect]} · ${relationLabels[item.relation]}`))];
    if (piece.wider.length) titles.push(t('再点一次，选中包含它的更长片段'));
    return {
      start: piece.start,
      end: piece.end,
      attributes: {
        'data-action': 'correspondence',
        'data-correspondence': piece.quotes.join(' '),
        ...(piece.wider.length ? { 'data-wider': piece.wider.map(level => level.join(' ')).join(';') } : {}),
      },
      className: `is-${weakest.relation}${piece.quotes.some(index => props.active?.has(index)) ? ' is-active' : ''}`,
      title: titles.join('\n'),
    };
  });
  const marks = [...(props.active ?? [])].flatMap(index => {
    const item = props.correspondences[index],
      range =
        item && item.originalStart !== null && item.originalEnd !== null
          ? quoteRange(props.original, item.originalStart, item.originalEnd)
          : undefined;
    return range ? [range] : [];
  });
  return <Rich text={props.original} links={links} marks={marks} />;
}
/** The correspondences a mark or pair stands for: a mark carries every pair quoting its text. */
const correspondenceIndices = (element: HTMLElement) =>
  (element.dataset.correspondence ?? '').split(' ').filter(Boolean).map(Number);
/** What successive clicks on a mark or pair choose: its own pairs, then those of each longer fragment around it. */
const fragmentLevels = (element: HTMLElement): number[][] => [
  correspondenceIndices(element),
  ...(element.dataset.wider ?? '')
    .split(';')
    .filter(Boolean)
    .map(level => level.split(' ').map(Number)),
];
const levelKey = (element: HTMLElement) => `${element.dataset.correspondence ?? ''}|${element.dataset.wider ?? ''}`;
/**
 * The steps a page has taken out from one fragment: a click on a fragment of the same text as the last click takes the
 * next longer fragment (wrapping round to its own pairs), any other click starts again.
 */
export function fragmentLadder() {
  let last: { key: string; level: number; levels: number[][] } | undefined;
  return {
    /** The pairs a click on `element` chooses. */
    climb(element: HTMLElement): number[] {
      const levels = fragmentLevels(element),
        key = levelKey(element);
      const level = last?.key === key ? (last.level + 1) % levels.length : 0;
      last = { key, level, levels };
      return levels[level]!;
    },
    /** The next step out from the fragment last clicked, as another click on it would take. */
    next(): number[] | undefined {
      if (!last) return undefined;
      last = { ...last, level: (last.level + 1) % last.levels.length };
      return last.levels[last.level]!;
    },
    /** The pairs `element` stands for now: the step last chosen from it, or its own pairs. */
    shown(element: HTMLElement): number[] {
      const levels = fragmentLevels(element);
      return levels[last?.key === levelKey(element) ? last.level : 0] ?? levels[0]!;
    },
    /** Where the last click on a fragment or pair stands, until another kind of choice. */
    step(): FragmentStep | undefined {
      return last && { indices: last.levels[last.level]!, level: last.level, levels: last.levels.length };
    },
    reset() {
      last = undefined;
    },
  };
}
/** The pairs a fragment click has reached, and how far out among the fragments around it. */
export type FragmentStep = { indices: readonly number[]; level: number; levels: number };
/** Where their Lean is written, each place once, in file order. */
export function correspondenceSpans(
  correspondences: readonly WebFormalizationCorrespondence[],
  indices: readonly number[],
): WebExplanationSpan[] {
  const spans = new Map<string, WebExplanationSpan>();
  for (const index of indices)
    for (const span of correspondences[index]?.lean ?? []) spans.set(`${span.line}:${span.start}:${span.end}`, span);
  return [...spans.values()].sort((a, b) => a.line - b.line || a.start - b.start);
}

type CorrespondenceMode = 'chosen' | 'pairs' | 'problem';
type NativeCorrespondenceView = {
  original_host(): HTMLElement | undefined;
  set_active(indices: Uint32Array): void;
  show_chosen(indices: Uint32Array, level: number, levels: number): void;
  free(): void;
};
export type CorrespondenceViewRuntime = {
  CorrespondenceView: new (
    host: HTMLElement,
    mode: CorrespondenceMode,
    data: string,
    translate: typeof t,
    rich: (host: HTMLElement, text?: string) => void,
    icon: (host: HTMLElement) => void,
  ) => NativeCorrespondenceView;
};

let runtime: CorrespondenceViewRuntime | undefined;
export function setCorrespondenceViewRuntime(module: CorrespondenceViewRuntime) {
  runtime = module;
}

function useCorrespondenceView<T extends HTMLElement>(mode: CorrespondenceMode, content: string) {
  const host = useRef<T>(null);
  const view = useRef<NativeCorrespondenceView>();
  useLayoutEffect(() => {
    const root = host.current!;
    if (!runtime) throw new Error('Missing Rust correspondence renderer');
    const slots = new Set<HTMLElement>();
    const native = new runtime.CorrespondenceView(
      root,
      mode,
      content,
      t,
      (node, text) => {
        slots.add(node);
        render(text === undefined ? null : <Rich text={text} />, node);
      },
      node => {
        slots.add(node);
        render(<Icon name="shield-check" />, node);
      },
    );
    view.current = native;
    const original = native.original_host();
    if (original) slots.add(original);
    return () => {
      for (const slot of slots) render(null, slot);
      native.free();
      root.replaceChildren();
      view.current = undefined;
    };
  }, [mode, content]);
  return { host, view };
}

/** The selected source fragment and its next step, shown above the Lean pane on phones. */
export function ChosenBar(props: {
  original: string;
  correspondences: readonly WebFormalizationCorrespondence[];
  step: FragmentStep;
}) {
  if (!props.step.indices.some(index => props.correspondences[index])) return null;
  return <ChosenFragment {...props} />;
}

function ChosenFragment({ original, correspondences, step }: Parameters<typeof ChosenBar>[0]) {
  const { host, view } = useCorrespondenceView<HTMLDivElement>('chosen', JSON.stringify({ original, correspondences }));
  useLayoutEffect(() => {
    view.current?.show_chosen(Uint32Array.from(step.indices), step.level, step.levels);
  });
  return <div ref={host} style={{ display: 'contents' }} />;
}

export function Correspondences({
  original,
  statement,
  correspondences,
  active,
}: OriginalProps & { statement?: string }) {
  const { host, view } = useCorrespondenceView<HTMLOListElement>(
    'pairs',
    JSON.stringify({ original, statement, correspondences }),
  );
  useLayoutEffect(() => {
    view.current?.set_active(Uint32Array.from(active ?? []));
  });
  return <ol ref={host} />;
}

export function ProblemCard({ problemId, ...props }: OriginalProps & { problemId: string }) {
  const pieces = originalPieces(props.original, props.correspondences);
  const { host, view } = useCorrespondenceView<HTMLElement>(
    'problem',
    JSON.stringify({
      original: props.original,
      correspondences: props.correspondences,
      problem: {
        id: problemId,
        hasPieces: pieces.length > 0,
        hasWider: pieces.some(piece => piece.wider.length),
      },
    }),
  );
  useLayoutEffect(() => {
    const native = view.current;
    if (!native) return;
    native.set_active(Uint32Array.from(props.active ?? []));
    const node = native.original_host();
    if (node) render(<OriginalProse {...props} pieces={pieces} />, node);
  });
  return <section ref={host} />;
}
