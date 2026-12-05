export type LeanSeverity = 'error' | 'warning' | 'info';
export type LeanMessage = {
  file: string;
  line: number;
  column: number;
  severity: LeanSeverity;
  text: string;
  /** Where the location stands in the output, in UTF-16 units. */
  start: number;
  end: number;
};
export type LeanMark = { severity: LeanSeverity; column: number; lines: string[]; more: number };
export type LeanMarks = { lines: Map<number, LeanMark[]>; elsewhere: number };

export type LeanMessagesRuntime = {
  workbench_lean_messages(output: string): string;
  workbench_lean_marks(outputs: readonly string[], file: string, lineCount: number, maximumLines: number): string;
  workbench_lean_same_file(named: string, file: string): boolean;
};

let runtime: LeanMessagesRuntime;
export function setLeanMessagesRuntime(module: LeanMessagesRuntime) {
  runtime = module;
}

export function leanMessages(output: string): LeanMessage[] {
  return JSON.parse(runtime.workbench_lean_messages(output));
}

export function sameLeanFile(named: string, file: string) {
  return runtime.workbench_lean_same_file(named, file);
}

export function decodeLeanMarks(data: string): LeanMarks {
  const { lines, elsewhere }: { lines: Record<string, LeanMark[]>; elsewhere: number } = JSON.parse(data);
  return { lines: new Map(Object.entries(lines).map(([line, marks]) => [Number(line), marks])), elsewhere };
}

export function leanMarks(outputs: readonly string[], file: string, lineCount: number, maximumLines = 8): LeanMarks {
  return decodeLeanMarks(runtime.workbench_lean_marks(outputs, file, lineCount, maximumLines));
}
