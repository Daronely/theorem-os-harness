import { setEvidenceRuntime, type EvidenceRuntime } from './evidenceRuntime';

export type StepRef = { section: number; step?: number; statement?: true };

export type ExplanationLean = {
  free(): void;
  set_document(document: string): void;
  step_at_line(line: number): string | undefined;
  ref_start(section: number, step: number | undefined, statement: boolean): number | undefined;
  anchor_span(section: number, step: number | undefined): string | undefined;
  prose_at(exact: number): string | undefined;
  select(section: number | undefined, step: number | undefined, statement: boolean, gap: number | undefined): void;
  hover(section: number | undefined, step: number | undefined, statement: boolean): void;
  highlight(spans: string): void;
  linked_spans(element: Element, citation: boolean): string;
  span_scroll_left(scroll: HTMLElement, line: number, start: number, end: number): number;
};

export type ExplanationLeanConstructor = new (host: Element) => ExplanationLean;

export function embeddedExplanationLean() {
  const runtime = (
    globalThis as typeof globalThis & {
      theoremosExplanationRuntime?: EvidenceRuntime & { ExplanationLean: ExplanationLeanConstructor };
    }
  ).theoremosExplanationRuntime;
  if (runtime) setEvidenceRuntime(runtime);
  return runtime?.ExplanationLean;
}
