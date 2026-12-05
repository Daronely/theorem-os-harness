import type { WebExplanationDocument } from '../../apps/web/shared';
import type { StepRef } from '../../apps/web/client/explainLeanRuntime';

// Independent expectations for the gutter and scroll coupling in the browser fixture.
export function stepAtLine(document: WebExplanationDocument, line: number): StepRef | undefined {
  const section = document.sections.findIndex(item => item.lines.start <= line && line <= item.lines.end);
  if (section < 0) return;
  const item = document.sections[section]!;
  let best = Infinity;
  let step: number | undefined;
  item.steps.forEach((candidate, index) => {
    if (!candidate.lines.some(range => range.start <= line && line <= range.end)) return;
    const size = candidate.lines.reduce((total, range) => total + range.end - range.start + 1, 0);
    if (size < best) {
      best = size;
      step = index;
    }
  });
  if (step !== undefined) return { section, step };
  if (!item.unexplained.includes(line) && item.signature.start <= line && line <= item.signature.end)
    return { section, statement: true };
  return { section };
}

export function refLines(document: WebExplanationDocument, ref: StepRef) {
  const section = document.sections[ref.section];
  if (!section) return [];
  if (ref.statement) return [section.signature];
  const lines = ref.step === undefined ? undefined : section.steps[ref.step]?.lines;
  return lines?.length ? lines : [section.lines];
}

/** A Lean line's margin mark: its step (numbered on the first line of a run), the statement, or a proof line no step quotes. */
export type GutterMark =
  { kind: 'step'; step: number; first: boolean } | { kind: 'statement' | 'unexplained'; first: boolean };
export function leanGutter(document: WebExplanationDocument): Map<number, GutterMark> {
  const marks = new Map<number, GutterMark>();
  for (const section of document.sections) {
    const unexplained = new Set(section.unexplained);
    let previous = '';
    for (let line = section.lines.start; line <= section.lines.end; line++) {
      const step = stepAtLine({ ...document, sections: [section] }, line)?.step;
      const kind =
        step !== undefined
          ? 'step'
          : unexplained.has(line)
            ? 'unexplained'
            : line >= section.signature.start && line <= section.signature.end
              ? 'statement'
              : undefined;
      const key = kind === 'step' ? `step ${step}` : (kind ?? '');
      if (kind === 'step') marks.set(line, { kind, step: step!, first: key !== previous });
      else if (kind) marks.set(line, { kind, first: key !== previous });
      previous = key;
    }
  }
  return marks;
}
