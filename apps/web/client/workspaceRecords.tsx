import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchBrief, ResearchBriefTask } from '../researchWorkspaceTypes';
import { BriefPreview } from './researchBriefPreview';
import { ProblemTaskEvidence } from './researchProblemEvidenceView';
import { stamp, type ResearchContext } from './researchShared';
import { evidenceStatus } from './researchWorkspace';
import { Rich, RichProse } from './richText';
import { requestWorkspaceRead } from './workspaceRead';

type Runtime = {
  WorkspaceRecords: new (
    root: Element,
    english: boolean,
    historyId: string,
    helpers: {
      request: typeof requestWorkspaceRead;
      format: (kind: 'date' | 'status', value: string) => string;
      mount: (node: Element, kind: string, value?: string | ResearchBriefTask | ResearchBrief) => void;
    },
  ) => { free(): void };
};
let runtime: Runtime | undefined;

export function setWorkspaceRecordsRuntime(value: Runtime) {
  runtime = value;
}

export function WorkspaceRecordsView({ context, historyId }: { context: ResearchContext; historyId?: string }) {
  const host = useRef<HTMLDivElement>(null);
  const current = useRef(context);
  current.current = context;
  useLayoutEffect(() => {
    if (!runtime || !host.current) return;
    const view = new runtime.WorkspaceRecords(host.current, locale === 'en', historyId ?? '', {
      request: requestWorkspaceRead,
      format: (kind, value) => (kind === 'date' ? stamp(value) : evidenceStatus(value)),
      mount: (node, kind, value) => {
        if (kind === 'brief' && value && typeof value === 'object' && 'selectedRunId' in value) {
          render(<BriefPreview brief={value} context={current.current} />, node);
        } else if (kind === 'task' && value && typeof value === 'object' && 'proofStatus' in value) {
          render(<ProblemTaskEvidence task={value} tasks={[value]} />, node);
        } else if (kind === 'inline' && typeof value === 'string') {
          render(<Rich text={value} />, node);
        } else if (kind === 'prose' && typeof value === 'string') {
          render(<RichProse text={value} />, node);
        } else {
          render(null, node);
        }
      },
    });
    return () => view.free();
  }, [context.session.researcherId, historyId]);
  return <div ref={host} style={{ display: 'contents' }} />;
}
