import { useEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchProblem, ResearchStageReference } from '../researchProblemTypes';
import { webDraftOwner } from './ownedDrafts';
import type { ResearchContext } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Notes = { update(problem: string): void; free(): void };
type Runtime = {
  ResearchStageNotesPanel: new (
    root: Element,
    english: boolean,
    transport: NativeTransport,
    refresh: () => void,
    owner: string | undefined,
    problem: string,
  ) => Notes;
  ResearchSharedStage: new (root: Element, english: boolean, reference: string) => { free(): void };
};

function stagePayload(problem: ResearchProblem) {
  return JSON.stringify({
    key: problem.key,
    evidenceDigest: problem.evidenceDigest,
    brief: { selectedRunId: problem.brief.selectedRunId },
    project: problem.project && { id: problem.project.id, permissions: { edit: problem.project.permissions.edit } },
    collaboration: {
      issues: problem.collaboration?.issues
        .filter(issue => issue.stageReference)
        .map(issue => ({ id: issue.id, stageReference: { stageId: issue.stageReference!.stageId } })),
    },
    stages: problem.stages,
  });
}

export function ProblemStages({
  problem,
  context,
  refresh,
  latestOnly = false,
}: {
  problem: ResearchProblem;
  context: ResearchContext;
  refresh(): void;
  latestOnly?: boolean;
}) {
  const host = useRef<HTMLDivElement>(null);
  const notes = useRef<Notes>();
  const current = useRef({ problem, refresh });
  current.current = { problem, refresh };
  const owner = webDraftOwner(context.web);
  useEffect(() => {
    const root = host.current;
    if (!root) return;
    let active = true;
    void loadLeanSource().then(runtime => {
      if (!active || !runtime) return;
      const { ResearchStageNotesPanel } = runtime as typeof runtime & Runtime;
      notes.current = new ResearchStageNotesPanel(
        root,
        locale === 'en',
        researchTransport(),
        () => current.current.refresh(),
        latestOnly ? undefined : owner,
        stagePayload(current.current.problem),
      );
    });
    return () => {
      active = false;
      notes.current?.free();
      notes.current = undefined;
      root.replaceChildren();
    };
  }, [owner, problem.key, problem.brief.selectedRunId, latestOnly]);
  useEffect(() => notes.current?.update(stagePayload(problem)), [problem]);
  return <div ref={host} />;
}

export function SharedStageReference({ reference }: { reference: ResearchStageReference }) {
  const host = useRef<HTMLElement>(null);
  useEffect(() => {
    const root = host.current;
    if (!root) return;
    let active = true;
    let view: { free(): void } | undefined;
    void loadLeanSource().then(runtime => {
      if (!active || !runtime) return;
      const { ResearchSharedStage } = runtime as typeof runtime & Runtime;
      view = new ResearchSharedStage(root, locale === 'en', JSON.stringify(reference));
    });
    return () => {
      active = false;
      view?.free();
      root.replaceChildren();
    };
  }, [reference.stageId, reference.evidenceDigest]);
  return <section ref={host} />;
}
