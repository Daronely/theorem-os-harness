import fs from 'node:fs';
import path from 'node:path';
import { bindLeanPackages } from '../math/leanDiagnostics';
import { inspectLeanDeclarationRegions, inspectScopedLeanDeclarations } from '../math/leanSource';
import {
  isSimpleLeanName,
  leanTopLevelTokenIndexes,
  maskLeanComments,
  maskLeanCommentsAndStrings,
} from '../math/leanSyntax';
import { assertMathCanonicalPath } from '../math/paths';
import { checkSolverProof, type ProofCheck } from './modules/evidence';
import { git, withSolverWorktree, type SolverProblem } from './problem';
import { importsMathlib, projectTacticSupport, tacticBatteryProof } from './tacticBattery';
import { withoutVerificationCheckpoints } from './verificationCheckpoint';

// Quoted names stay whole so their contents cannot be mistaken for an ordinary constant.
const tokens = (source: string): string[] =>
  source.match(/«[^»]*»|[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*|[^\s]/gu) ?? [];

function functionInductionTarget(
  target: ReturnType<typeof inspectScopedLeanDeclarations>[number],
  definitions: readonly { namespace: string; name: string; qualifiedName: string; startOffset: number }[],
) {
  const header = tokens(maskLeanCommentsAndStrings(target.declarationType));
  const colon = leanTopLevelTokenIndexes(header).find(index => header[index] === ':');
  if (colon === undefined) return;
  const binders = new Set(header.slice(0, colon));
  const goal = new Set(header.slice(colon + 1));
  const simpleScope = !['fun', 'λ', '∀', '∃', 'let', 'match', 'by', '↦'].some(token => goal.has(token));
  const candidates = definitions.filter(
    def =>
      def.startOffset < target.startOffset &&
      (goal.has('_root_.' + def.qualifiedName) ||
        (def.qualifiedName.includes('.') && goal.has(def.qualifiedName)) ||
        (simpleScope && def.namespace === target.namespace && goal.has(def.name) && !binders.has(def.name))),
  );
  // Lean's fun_induction then checks that this constant has a unique eligible application in the elaborated goal.
  if (candidates.length === 1) return '_root_.' + candidates[0].qualifiedName;
}

/** Fill only a bare placeholder in a named original theorem. Preserve trivia and every other declaration. */
export function originalTacticSource(
  source: string,
  names: readonly string[],
  proof: string,
  functionInduction = false,
): string | undefined {
  const declarations = inspectScopedLeanDeclarations(source);
  const regions = inspectLeanDeclarationRegions(source);
  const byStart = new Map(regions.map(region => [region.startOffset, region]));
  const definitions = functionInduction
    ? declarations.filter(def => {
        if (def.kind !== 'definition' || !isSimpleLeanName(def.qualifiedName)) return false;
        const region = byStart.get(def.startOffset)!;
        const body = tokens(maskLeanCommentsAndStrings(source.slice(region.bodyOffset, region.endOffset)));
        return (
          body.includes(def.name) || body.includes(def.qualifiedName) || body.includes('_root_.' + def.qualifiedName)
        );
      })
    : [];
  const edits: { start: number; text: string }[] = [];
  for (const name of new Set(names)) {
    const matches = declarations.filter(item => item.qualifiedName === name.replace(/^_root_\./u, ''));
    if (matches.length !== 1 || matches[0].kind !== 'theorem') continue;
    const region = byStart.get(matches[0].startOffset);
    if (!region || source.slice(region.bodyOffset - 2, region.bodyOffset) !== ':=') continue;
    const body = source.slice(region.bodyOffset, region.endOffset);
    const placeholder = /^(\s*)(by\s+)?sorry\s*$/u.exec(maskLeanComments(body));
    if (!placeholder) continue;
    const start = region.bodyOffset + placeholder[1].length + (placeholder[2]?.length ?? 0);
    const fn = definitions.length ? functionInductionTarget(matches[0], definitions) : undefined;
    const candidate = fn ? `${proof} | (fun_induction ${fn} <;> grind +locals)` : proof;
    edits.push({ start, text: placeholder[2] ? candidate.slice('by '.length) : candidate });
  }
  if (!edits.length) return;
  for (const { start, text } of edits.sort((a, b) => b.start - a.start))
    source = source.slice(0, start) + text + source.slice(start + 'sorry'.length);
  return source;
}

export async function tryOriginalProofByTactics(input: {
  problem: SolverProblem;
  worktree: string;
  env: NodeJS.ProcessEnv;
  signal?: AbortSignal;
  timeoutMs: number;
}): Promise<ProofCheck | undefined> {
  const { problem, worktree, signal, timeoutMs } = input;
  signal?.throwIfAborted();
  if (!(timeoutMs > 0) || !problem.targets.length) return;
  const deadline = Date.now() + timeoutMs;
  const seed = git(worktree, ['rev-parse', 'HEAD']);
  const files = problem.ownedFiles.map(file => path.join(problem.projectRelative, file));
  if (
    git(worktree, ['merge-base', problem.baseCommit, seed]) !== problem.baseCommit ||
    git(worktree, ['diff', '--name-only', problem.baseCommit, seed, '--', ...files])
  )
    return;
  const timer = AbortSignal.timeout(Math.max(1, Math.min(Math.floor(timeoutMs), 2_147_483_647)));
  const checking = signal ? AbortSignal.any([signal, timer]) : timer;
  const check = await withSolverWorktree(worktree, seed, async checkout => {
    const project = path.join(checkout, problem.projectRelative);
    const packages = path.join(worktree, problem.projectRelative, '.lake', 'packages');
    if (fs.existsSync(packages)) bindLeanPackages(project, packages);
    const tactics = projectTacticSupport(project);
    let edited = false;
    for (const file of new Set(problem.targets.map(item => item.proofPath))) {
      if (!problem.ownedFiles.includes(file) || problem.frozenFiles?.[file]) continue;
      const target = path.join(project, file);
      assertMathCanonicalPath(target);
      const names = problem.targets.filter(item => item.proofPath === file).map(item => item.theoremName);
      const proof = tacticBatteryProof(importsMathlib(project, file), tactics.grind);
      const candidate = originalTacticSource(
        fs.readFileSync(target, 'utf8'),
        names,
        tactics.inductionWithLocals
          ? `${proof} | (induction ‹_› <;> grind +locals) | ((first | clear ‹_› | revert ‹_›); induction ‹_› <;> grind +locals)`
          : proof,
        tactics.inductionWithLocals,
      );
      if (candidate === undefined) continue;
      fs.writeFileSync(target, candidate);
      edited = true;
    }
    const remaining = deadline - Date.now();
    if (!edited || remaining <= 0) return;
    try {
      const receipt = await withoutVerificationCheckpoints(() =>
        checkSolverProof(problem, checkout, input.env, checking, undefined, remaining),
      );
      const cleanupError = receipt.verification.results.find(result => result.cleanupError)?.cleanupError;
      if (cleanupError) throw new Error(cleanupError);
      if (receipt.passed && !checking.aborted && Date.now() < deadline) return receipt;
    } catch (error) {
      signal?.throwIfAborted();
      if (!timer.aborted || error !== checking.reason) throw error;
    }
  });
  signal?.throwIfAborted();
  return check;
}
