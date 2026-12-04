import path from 'node:path';
import { mathematicsRuntimeInstruction } from '../math/mathRuntimeEnvironment';
import { mathToolsInstruction } from '../math/mathTools';
import type { ContextAccess } from './modules/context';
import type { SolverProblem } from './problem';
import { materializeResearchToolHelp } from './researchToolHelp';
import { buildResearchToolGuide } from './researchToolGuide';

export function buildWorkflowResearchGuide(
  problem: SolverProblem,
  access: Pick<
    ContextAccess,
    | 'root'
    | 'tools'
    | 'worktree'
    | 'environment'
    | 'mathTools'
    | 'corpusFile'
    | 'retrievalRoot'
    | 'knowledgeFile'
    | 'knowledgeDigest'
    | 'libraryCatalog'
    | 'assignment'
  >,
  environmentDigest: string,
) {
  const { command, help, longCommandSummary } = buildResearchToolGuide(problem, access, environmentDigest);
  materializeResearchToolHelp({ toolHelp: help.build() }, access.worktree);
  const editable = problem.ownedFiles.filter(file => !Object.hasOwn(problem.frozenFiles ?? {}, file));
  const instructions =
    'Research the frozen original mathematics problem with the pinned theoremos-research skill. ' +
    'Choose mathematical methods using the pinned skill; the host retains the current workflow and delivery contracts. ' +
    `Lean project: ${path.join(access.worktree, problem.projectRelative)}. Owned Lean paths: ${JSON.stringify(editable)}. ` +
    `Save public research notes at ${path.join(access.worktree, 'RESEARCH.md')}; scratch experiments belong under .scratch/tmp. ` +
    'For original declarations, keep kinds, names, types, hypotheses, options and scopes fixed. Edit only permitted proof or definition bodies. ' +
    'Keep all existing imports. When the assignment permits source edits in a Mathlib project, you may add import Mathlib or any pinned Mathlib.* import in owned files without creating import cycles. ' +
    'Independent helper declarations may be added inside editable owned Lean files when the current assignment permits source edits; any narrower assignment restrictions still apply. ' +
    'Preserve trusted and frozen source. Accepted proofs cannot use sorry, admit, native_decide, unsafe or new axioms. ' +
    'Do not read external candidate solutions or alter host skill, help, configuration, receipts or run state. ' +
    'A model message, local diagnostic or historical receipt is never acceptance. The host confirms writer shutdown, freezes actual sources and independently checks the required declarations and all original targets. ' +
    'Use the existing tools within their actual permissions. The host launches isolated worker sessions; do not spawn additional agents inside this session.\n' +
    longCommandSummary +
    help.instruction(access.worktree) +
    mathematicsRuntimeInstruction(access.environment.DEEPSCIENTIST_MATH_ENV_FILE) +
    (access.mathTools ? '\n' + mathToolsInstruction(access.mathTools, access.worktree) : '');
  return { instructions, command };
}
