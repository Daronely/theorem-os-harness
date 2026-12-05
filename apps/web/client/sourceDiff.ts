export type SourceDiffRow =
  | {
      kind: 'context' | 'added' | 'removed';
      text: string;
      oldLine?: number;
      newLine?: number;
      noNewline: boolean;
      changeId?: number;
    }
  | { kind: 'gap'; count: number };

export type SourceComparison = {
  status: 'ready' | 'identical' | 'unavailable';
  added: number;
  removed: number;
  rows: SourceDiffRow[];
  changeCount: number;
  omittedLines: number;
  lineEndingsChanged: boolean;
};

export type SourceChangeLocation = { line: number; offset: number };

export type SourceDiffRuntime = {
  compare_source_files(before: string, after: string, changesOnly: boolean, finalNewline: boolean): string;
  source_change_locations(source: string, rows: string): string;
};

let workbench: SourceDiffRuntime | undefined;

export function setSourceDiffRuntime(runtime: SourceDiffRuntime) {
  workbench = runtime;
}

function runtime(): SourceDiffRuntime | undefined {
  return workbench ?? (globalThis as typeof globalThis & { theoremosPage?: SourceDiffRuntime }).theoremosPage;
}

/** Set finalNewline to false to ignore a missing terminal newline in trimmed submissions. */
export function compareSources(
  before: string,
  after: string,
  changesOnly = true,
  finalNewline = true,
): SourceComparison {
  const wasm = runtime();
  if (!wasm)
    return {
      status: 'unavailable',
      added: 0,
      removed: 0,
      rows: [],
      changeCount: 0,
      omittedLines: 0,
      lineEndingsChanged: false,
    };
  return JSON.parse(wasm.compare_source_files(before, after, changesOnly, finalNewline));
}

export function sourceChangeLocations(
  source: string,
  rows: readonly SourceDiffRow[],
): Map<number, SourceChangeLocation> {
  const wasm = runtime();
  return wasm && rows.length
    ? new Map(JSON.parse(wasm.source_change_locations(source, JSON.stringify(rows))))
    : new Map();
}
