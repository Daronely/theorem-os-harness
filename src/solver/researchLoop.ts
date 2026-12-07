type ResearchStep = 'poll' | 'approve' | 'recover' | 'admit' | 'dispatch' | 'settle' | 'verify' | 'done';
export type DispatchOutcome = 'stopped' | 'rebuild';
export type SettlementOutcome = 'planning' | 'unsupported' | 'rejected' | 'helpers' | 'draft';
type ResearchObservation =
  | { after: 'poll'; aborted: boolean; review: boolean }
  | { after: 'approve'; released: boolean }
  | { after: 'recover'; winner: boolean }
  | { after: 'admit'; tokens: boolean; turns: boolean; time: boolean }
  | { after: 'dispatch'; outcome: DispatchOutcome | 'candidate' }
  | { after: 'settle'; outcome: SettlementOutcome | 'proof' }
  | { after: 'verify' };

// An observation describes one completed effect; the host takes a fresh
// budget reading after recovery.
function nextResearchStep(event: ResearchObservation): ResearchStep {
  switch (event.after) {
    case 'poll':
      return event.aborted ? 'done' : event.review ? 'approve' : 'recover';
    case 'approve':
      return event.released ? 'recover' : 'done';
    case 'recover':
      return event.winner ? 'done' : 'admit';
    case 'admit':
      return event.tokens && event.turns && event.time ? 'dispatch' : 'done';
    case 'dispatch':
      return event.outcome === 'candidate' ? 'settle' : event.outcome === 'rebuild' ? 'poll' : 'done';
    case 'settle':
      return event.outcome === 'proof' ? 'verify' : event.outcome === 'unsupported' ? 'done' : 'poll';
    case 'verify':
      return 'poll';
  }
}

type ResearchEffect = (step: Exclude<ResearchStep, 'done'>) => Promise<ResearchObservation>;

export async function driveResearch(execute: ResearchEffect): Promise<void> {
  let step: ResearchStep = 'poll';
  while (step !== 'done') step = nextResearchStep(await execute(step));
}

type SettlementReport = { aborted: boolean; evaluation: string; limited: boolean };
type RunConclusion = {
  status: 'evaluated_passed' | 'evaluated_failed' | 'runtime_error' | 'limit_reached' | 'incomplete';
  code: number;
};
export function concludeRun(report: SettlementReport): RunConclusion {
  if (report.aborted) return { status: 'limit_reached', code: 4 };
  if (report.evaluation === 'passed') return { status: 'evaluated_passed', code: 0 };
  if (report.evaluation === 'failed') return { status: 'evaluated_failed', code: 2 };
  if (report.evaluation === 'error') return { status: 'runtime_error', code: 1 };
  return { status: report.limited ? 'limit_reached' : 'incomplete', code: 4 };
}
