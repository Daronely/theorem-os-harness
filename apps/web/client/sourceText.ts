import { setSourceSearchRuntime, type SourceSearchRuntime } from './sourceSearch';
import { setSourceDiffRuntime, type SourceDiffRuntime } from './sourceDiff';
import type { EvidenceRuntime } from './evidenceRuntime';
import { setRichProseRuntime } from './explainText';
import { setTrajectoryRuntime, type TrajectoryRuntime } from './trajectory';
import { setTaskEvidenceRuntime, type TaskEvidenceRuntime } from './taskEvidence';
import { setTaskBrowserRuntime, type TaskBrowserRuntime } from './taskBrowser';
import { setTaskSourceRuntime, type TaskSourceRuntime } from './taskSourceComparison';
import { setTaskInspectorRuntime, type TaskInspectorRuntime } from './ui/TaskInspector';
import { setTaskBoardRuntime, type TaskBoardRuntime } from './ui/TaskBoard';
import { setAgentPanelsRuntime, type AgentPanelsRuntime } from './agentPanels';
import { setCollaborationNavigationRuntime, type CollaborationNavigationRuntime } from './collaborationNavigation';
import { setCollaborationProgressRuntime, type CollaborationProgressRuntime } from './collaborationProgress';
import { setReviewViewRuntime, type ReviewViewRuntime } from './reviewView';
import { setMathematicalChangesRuntime, type MathematicalChangesRuntime } from './mathematicalChangesView';
import type { DraftRuntime } from './workbenchDraftRuntime';

export type SourceSelection = { start: number; end: number };
type DiagnosticLocation = Pick<import('../shared').WebPrecheckDiagnostic, 'line' | 'column' | 'endLine' | 'endColumn'>;
export type LeanToken = {
  start: number;
  end: number;
  kind: 'comment' | 'keyword' | 'tactic' | 'placeholder' | 'string' | 'number';
};

const keywords = new Set(
  (
    'import namespace end section variable variables theorem lemma def abbrev opaque axiom constant example ' +
    'instance class structure inductive deriving where extends open export scoped attribute set_option universe universes ' +
    'noncomputable private protected mutual partial unsafe termination_by decreasing_by macro syntax elab ' +
    'by fun forall exists let in if then else match with do return have show from suffices ' +
    'Prop Type Sort true false'
  ).split(' '),
);
const tactics = new Set(
  (
    'intro intros exact apply refine constructor cases rcases obtain induction ' +
    'simp simp_all simpa simp? dsimp rfl rw rwa ring ring_nf linarith nlinarith norm_num omega aesop ' +
    'tauto trivial decide native_decide assumption contradiction ext congr convert change calc ' +
    'unfold specialize subst use left right repeat first all_goals any_goals try done'
  ).split(' '),
);

const tokenKinds = ['comment', 'keyword', 'tactic', 'placeholder', 'string', 'number'] as const;
type RustTokens = (source: string) => Uint32Array;
type RustDiagnostic = (
  editor: HTMLTextAreaElement,
  line: number,
  column: number,
  endLine: number | undefined,
  endColumn: number | undefined,
) => void;
export type WorkbenchEditor = {
  open(environment: string, start?: number, end?: number): void;
};
type WorkbenchEditorConstructor = new (
  dialog: HTMLDialogElement,
  translate: typeof import('../i18n').t,
  locale: string,
  revision: () => number,
  sourceLimit: () => number,
  applySource: (source: string) => void,
  showDialog: (dialog: HTMLDialogElement) => void,
) => WorkbenchEditor;
export let NativeWorkbenchEditor: WorkbenchEditorConstructor | undefined;
export type WorkbenchSideViewer = {
  update(focusKey: string, modes: string): void;
  opening_animation(): Animation;
  free(): void;
};
type WorkbenchSideViewerConstructor = new (
  dialog: HTMLDialogElement,
  close: HTMLButtonElement,
  modes: HTMLElement,
  translate: typeof import('../i18n').t,
  action: (mode?: string) => void,
) => WorkbenchSideViewer;
export let NativeWorkbenchSideViewer: WorkbenchSideViewerConstructor | undefined;
export type RunUpdates = {
  readonly connected: boolean;
  start(): void;
  stop(): void;
};
let nativeTokens: RustTokens | undefined;
let nativeDiagnostic: RustDiagnostic | undefined;
type WorkbenchBrowser = SourceDiffRuntime &
  SourceSearchRuntime &
  EvidenceRuntime &
  TrajectoryRuntime &
  TaskBrowserRuntime &
  TaskBoardRuntime &
  TaskEvidenceRuntime &
  TaskSourceRuntime &
  TaskInspectorRuntime &
  AgentPanelsRuntime &
  CollaborationNavigationRuntime &
  CollaborationProgressRuntime &
  ReviewViewRuntime &
  MathematicalChangesRuntime &
  DraftRuntime & {
    default(): Promise<unknown>;
    lean_token_offsets: RustTokens;
    select_source_diagnostic: RustDiagnostic;
    WorkbenchEditor: WorkbenchEditorConstructor;
    WorkbenchSideViewer: WorkbenchSideViewerConstructor;
    RunUpdates: new (changed: (version: string) => void, connectionChanged: () => void) => RunUpdates;
  };
let sourceModule: Promise<WorkbenchBrowser | undefined> | undefined;

/** Hosted pages share the workbench module. The offline report uses the bundled reader below. */
export function loadLeanSource(): Promise<WorkbenchBrowser | undefined> {
  const path = '/browser/workbench.js';
  return (sourceModule ??= import(path)
    .then(async (module: WorkbenchBrowser) => {
      await module.default();
      nativeTokens = module.lean_token_offsets;
      nativeDiagnostic = module.select_source_diagnostic;
      NativeWorkbenchEditor = module.WorkbenchEditor;
      NativeWorkbenchSideViewer = module.WorkbenchSideViewer;
      setSourceDiffRuntime(module);
      setSourceSearchRuntime(module);
      setRichProseRuntime(module);
      setTrajectoryRuntime(module);
      setTaskBrowserRuntime(module);
      setTaskBoardRuntime(module);
      setTaskEvidenceRuntime(module);
      setTaskSourceRuntime(module);
      setTaskInspectorRuntime(module);
      setAgentPanelsRuntime(module);
      setCollaborationNavigationRuntime(module);
      setCollaborationProgressRuntime(module);
      setReviewViewRuntime(module);
      setMathematicalChangesRuntime(module);
      return module;
    })
    .catch(() => {
      sourceModule = undefined;
      return undefined;
    }));
}

export function selectSourceDiagnostic(
  editor: HTMLTextAreaElement,
  { line, column, endLine, endColumn }: DiagnosticLocation,
) {
  nativeDiagnostic?.(editor, line, column, endLine, endColumn);
}

// A bounded lexical pass for reading, without interpreting Lean or its proof status.
export function leanTokens(source: string): LeanToken[] {
  if (!nativeTokens) return bundledLeanTokens(source);
  const ranges = nativeTokens(source);
  const tokens: LeanToken[] = [];
  for (let index = 0; index < ranges.length; index += 3) {
    tokens.push({ start: ranges[index]!, end: ranges[index + 1]!, kind: tokenKinds[ranges[index + 2]!]! });
  }
  return tokens;
}

function bundledLeanTokens(source: string): LeanToken[] {
  const tokens: LeanToken[] = [];
  const identifier = /[\p{L}_][\p{L}\p{M}\p{N}_'.!?]*/uy;
  const number = /(?:0[xX][0-9a-fA-F]+|\d+(?:\.\d+)?)/y;
  let offset = 0;
  while (offset < source.length && tokens.length < 8000) {
    const start = offset;
    if (source.startsWith('--', offset)) {
      const end = source.indexOf('\n', offset);
      offset = end < 0 ? source.length : end;
      tokens.push({ start, end: offset, kind: 'comment' });
    } else if (source.startsWith('/-', offset)) {
      let depth = 1;
      offset += 2;
      while (offset < source.length && depth) {
        if (source.startsWith('/-', offset)) {
          depth++;
          offset += 2;
        } else if (source.startsWith('-/', offset)) {
          depth--;
          offset += 2;
        } else offset++;
      }
      tokens.push({ start, end: offset, kind: 'comment' });
    } else if (source[offset] === '"') {
      offset++;
      while (offset < source.length) {
        if (source[offset] === '\\') offset = Math.min(source.length, offset + 2);
        else if (source[offset++] === '"') break;
      }
      tokens.push({ start, end: offset, kind: 'string' });
    } else if (source[offset] === '«') {
      const end = source.indexOf('»', offset + 1);
      offset = end < 0 ? source.length : end + 1;
    } else if (
      source[offset] === "'" &&
      /^'(?:\\(?:u\{[\da-fA-F]+\}|x[\da-fA-F]{2}|.)|[^'\\\r\n])'/u.test(source.slice(offset, offset + 16))
    ) {
      const character = /^'(?:\\(?:u\{[\da-fA-F]+\}|x[\da-fA-F]{2}|.)|[^'\\\r\n])'/u.exec(
        source.slice(offset, offset + 16),
      )![0];
      offset += character.length;
      tokens.push({ start, end: offset, kind: 'string' });
    } else {
      identifier.lastIndex = number.lastIndex = offset;
      const name = identifier.exec(source)?.[0];
      const numeric = name ? undefined : number.exec(source)?.[0];
      if (name) {
        offset += name.length;
        const kind =
          name === 'sorry' || name === 'admit'
            ? 'placeholder'
            : keywords.has(name)
              ? 'keyword'
              : tactics.has(name)
                ? 'tactic'
                : undefined;
        if (kind) tokens.push({ start, end: offset, kind });
      } else if (numeric) {
        offset += numeric.length;
        tokens.push({ start, end: offset, kind: 'number' });
      } else offset++;
    }
  }
  return tokens;
}

export type LeanLine = { start: number; end: number; tokens: LeanToken[] };
/**
 * The lines of `source` with the tokens on each, a token across lines (a block comment) cut at the line breaks. The
 * file's final line break ends its last line, so nothing after it counts as a line.
 */
export function leanLineTokens(source: string): LeanLine[] {
  const tokens = leanTokens(source),
    lines: LeanLine[] = [];
  let start = 0,
    next = 0;
  for (;;) {
    const lineBreak = source.indexOf('\n', start),
      end = lineBreak < 0 ? source.length : lineBreak,
      own: LeanToken[] = [];
    while (next < tokens.length && tokens[next]!.start < end) {
      const token = tokens[next]!,
        from = Math.max(token.start, start),
        to = Math.min(token.end, end);
      if (to > from) own.push({ start: from, end: to, kind: token.kind });
      if (token.end > end) break;
      next++;
    }
    lines.push({ start, end, tokens: own });
    if (lineBreak < 0 || lineBreak === source.length - 1) return lines;
    start = lineBreak + 1;
  }
}
