import type { ExplanationChromeRuntime } from './explainView';
import { setEvidenceRuntime, type EvidenceRuntime } from './evidenceRuntime';

export type StepRef = { section: number; step?: number; statement?: true };

export type ExplanationLean = {
  free(): void;
  row_count(): number;
  select_fragment(element: Element): Uint32Array;
  wider_fragment(): Uint32Array | undefined;
  fragment_step(): string | undefined;
  reset_fragment(): void;
  original_spans(indices: Uint32Array): string;
  fragment_spans(element: Element): string;
  refresh_contents(): void;
  section_at_reading_position(): number | undefined;
  contents_visible(): boolean;
  queue_contents_position(): void;
  reveal_contents_item(list: Element, item: Element): void;
  set_scroll_sync(enabled: boolean): void;
  reset_scroll_driver(): void;
  hold_scroll_sync(): void;
  align_lean(): void;
  reveal_line(line: number, start: number | undefined, end: number | undefined): void;
  set_document(document: string): void;
  step_at_line(line: number): string | undefined;
  ref_start(section: number, step: number | undefined, statement: boolean): number | undefined;
  anchor_span(section: number, step: number | undefined): string | undefined;
  prose_at(exact: number): string | undefined;
  select(section: number | undefined, step: number | undefined, statement: boolean, gap: number | undefined): void;
  hover(section: number | undefined, step: number | undefined, statement: boolean): void;
  highlight(spans: string): void;
  linked_spans(element: Element, citation: boolean): string;
};

export type ExplanationLeanConstructor = {
  new (host: Element): ExplanationLean;
  mount(host: Element, source: string, offline: boolean): ExplanationLean;
};

export function embeddedExplanationRuntime() {
  const runtime = (
    globalThis as typeof globalThis & {
      theoremosExplanationRuntime?: EvidenceRuntime &
        ExplanationChromeRuntime & { ExplanationLean: ExplanationLeanConstructor };
    }
  ).theoremosExplanationRuntime;
  if (runtime) setEvidenceRuntime(runtime);
  return runtime;
}
