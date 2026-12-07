import fs from 'node:fs';
import path from 'node:path';
import { writeMathTextDurable } from '../math/mathRuntimeIo';
import { PANTOGRAPH_MANIFEST_ENV } from '../math/pantographSession';
import { assertMathCanonicalPath } from '../math/paths';
import { DECLARATION_INDEX_FILE } from './declarationIndex';
import type { ContextAccess } from './modules/context';
import type { SolverProblem } from './problem';
import { ResearchToolHelpBuilder } from './researchToolHelp';

const quote = (value: string) => "'" + value.replaceAll("'", "'\\''") + "'";

export const isNativeToolBundle = (tools: string) => tools.endsWith('.native');

export const researchToolCommand = (root: string, tools?: string) =>
  tools && isNativeToolBundle(tools) ? quote(tools) : `bun ${quote(tools ?? path.join(root, 'bin/math.ts'))}`;
/** What an isolated shell must read to run {@link researchToolCommand}. */
export const researchToolRoots = (root: string, tools?: string) => [
  root,
  ...(tools ? [path.dirname(path.resolve(root, tools))] : []),
];

export function materializeWorkerToolShims(
  worktree: string,
  toolCommand: string,
  { searchLean, tacticProbe }: { searchLean: boolean; tacticProbe: boolean },
): void {
  if (process.platform === 'win32') return;
  const directory = path.join(worktree, '.scratch', 'bin');
  assertMathCanonicalPath(directory);
  fs.mkdirSync(directory, { recursive: true });
  assertMathCanonicalPath(directory);
  for (const [name, enabled] of Object.entries({
    'check-lean': true,
    'search-lean': searchLean,
    'tactic-probe': tacticProbe,
  })) {
    const file = path.join(directory, name);
    assertMathCanonicalPath(file);
    if (enabled) writeMathTextDurable(file, `#!/bin/sh\nexec ${toolCommand} ${name} "$@"\n`, 0o755);
    else fs.rmSync(file, { force: true });
  }
}

export function researchLeanHealthCheck(root: string, project: string, tools?: string) {
  const arguments_ = ['--workspace', project, '--health', '--timeout-seconds', '0'];
  if (tools && isNativeToolBundle(tools)) return { executable: tools, arguments: ['check-lean', ...arguments_] };

  const packaged = path.join(root, 'out/main/agent-tools');
  const legacy = path.join(root, 'out/main/check-lean.js');
  const command =
    tools !== undefined || fs.existsSync(packaged)
      ? [tools ?? path.join(packaged, 'math.mjs'), 'check-lean']
      : fs.existsSync(legacy)
        ? [legacy]
        : [path.join(root, 'bin/math.ts'), 'check-lean'];
  return { executable: process.execPath, arguments: [...command, ...arguments_] };
}

export const longCommandGuidance =
  'For a long calculation, record the inputs, print progress and save completed batches in .scratch/tmp. Use unbuffered output for Python (python3 -u). ' +
  'With native exec_command, keep the session ID returned after a short yield_time_ms. Poll with write_stdin and empty chars. ' +
  'Send Ctrl-C (U+0003) to that session before abandoning or replacing the calculation, then check that it has exited. ' +
  'Keep progress on disk and note how to resume in RESEARCH.md when needed. If the shell cannot poll, run one resumable batch at a time.';

/** Optional tool reference. Callers retain their mandatory workflow contracts. */
export function buildResearchToolGuide(
  problem: Pick<SolverProblem, 'receiptDigest' | 'projectRelative' | 'targets' | 'ownedFiles' | 'frozenFiles'>,
  access: Pick<
    ContextAccess,
    | 'root'
    | 'tools'
    | 'worktree'
    | 'environment'
    | 'retrievalRoot'
    | 'corpusFile'
    | 'knowledgeFile'
    | 'knowledgeDigest'
    | 'libraryCatalog'
    | 'assignment'
  >,
  environmentDigest: string,
  workspaceMode: 'solo' | 'shared-team' | 'other' = 'other',
) {
  const command = researchToolCommand(access.root, access.tools);
  const help = new ResearchToolHelpBuilder();
  if (workspaceMode !== 'shared-team' && access.assignment?.kind === 'lead')
    help.section(
      'Lead plan submission',
      `Save one plan or revision in .scratch/plan.json. Omit progressReview on the initial plan.\n` +
        `Publish for immediate host intake: ${command} plan-apply --publish --file .scratch/plan.json\n` +
        `To save the plan in RESEARCH.md for intake on return: ${command} plan-apply --file .scratch/plan.json\n` +
        'Both validate the draft. Live publication binds the current dispatch automatically.',
      '',
    );
  const editable = new Set(
    problem.ownedFiles.filter(file => file.endsWith('.lean') && !Object.hasOwn(problem.frozenFiles ?? {}, file)),
  );
  const file =
    problem.targets.find(target => editable.has(target.proofPath))?.proofPath ?? editable.values().next().value;
  const targetFiles = [...new Set(problem.targets.map(target => target.proofPath))];
  const shortCommand = (example: string) =>
    process.platform === 'win32' ? '' : `Short PATH command from worktree root: ${example}\n`;
  const leanCheckCommand =
    file &&
    (workspaceMode === 'solo'
      ? `${command} check-lean --worktree . ${(targetFiles.length ? targetFiles : [file]).map(name => '--file ' + quote(name)).join(' ')} --timeout-seconds 0 --brief`
      : `${command} check-lean --worktree ${quote(access.worktree)} --file ${quote(file)} --timeout-seconds 0`);
  const longCommandSummary = help.section(
    'long-commands',
    longCommandGuidance,
    'Use a pollable session and saved progress for a long calculation.',
  );
  help.section(
    'lean',
    (file && leanCheckCommand
      ? shortCommand(`check-lean --file ${quote(file)} --brief`) +
        `${leanCheckCommand}\n` +
        (workspaceMode === 'shared-team'
          ? `This example checks ${quote(path.join(problem.projectRelative, file))}. Select your assigned files for local checks. `
          : `Edit ${quote(path.join(problem.projectRelative, file))} from the worktree root; pass ${quote(file)} to --file. `)
      : '') +
      'Pass project-relative paths. Repeat --file to check multiple sources. Preserve the Lean exit status. ' +
      'Use --brief for positions and goals, or the default JSON output for firstBlocking and diagnosticArtifacts. ' +
      `On an infrastructure error, save your work and run ${command} check-lean --worktree ${quote(access.worktree)} --health.\n` +
      `Look up local declarations with grep -F -- 'NAME' ${quote(path.join(access.worktree, DECLARATION_INDEX_FILE))}. Read the declaration in its source before using it.\n` +
      'Save useful probe results and exact diagnostics with source references in RESEARCH.md for continuation.',
    '',
  );
  if (access.environment[PANTOGRAPH_MANIFEST_ENV]) {
    const probeArgs =
      `--file ${quote(file ?? 'OWNED_FILE.lean')} ` +
      "--declaration 'NAME' --tactic 'rfl' --tactic 'simp' --suggest --brief";
    help.section(
      'tactic-probe',
      shortCommand(`tactic-probe ${probeArgs}`) +
        `${command} tactic-probe --worktree ${quote(access.worktree)} ${probeArgs}\n` +
        'Try independent tactic branches from one warm Lean goal. Use --help for multi-step branches and explicit goal types. ' +
        'Probe results are advisory. Save the tactics you want to use in an editable Lean file and verify the saved proof with check-lean.',
      '',
    );
  }
  if (access.corpusFile) {
    const searchArgs = "--query 'THEOREM_NAME_OR_DESCRIPTION' --goal 'EXACT_LEAN_GOAL_AND_CONTEXT'";
    const workspace = `--workspace ${quote(access.retrievalRoot)}`;
    const shortWorkspace =
      path.join(access.worktree, problem.projectRelative) === access.retrievalRoot ? '' : workspace + ' ';
    help.section(
      'lean-search',
      shortCommand(`search-lean ${shortWorkspace}${searchArgs}`) +
        `${command} search-lean ${workspace} --corpus ${quote(access.corpusFile)} ${searchArgs}\n` +
        'Up to eight --query arguments share one scan. Try the Lean identifier, a common theorem name, or words from its statement. ' +
        'A result with application "symm" suggests applying .symm after supplying the theorem arguments. ' +
        'Inspect each promising candidate and test it against the current Lean goal.',
      '',
    );
  }
  if (access.knowledgeFile) {
    const catalog = `--catalog ${quote(access.knowledgeFile)} --sha256 ${quote(access.knowledgeDigest!)}`;
    help.section(
      'knowledge',
      `${command} knowledge search ${catalog} --environment ${quote(environmentDigest)} ` +
        `--problem-receipt ${quote(problem.receiptDigest)} --query 'KEYWORDS' --goal 'EXACT_LEAN_CONTEXT'\n` +
        `${command} knowledge get ${catalog} --id 'THEOREM_ID' --metadata --max-bytes 16000\n` +
        'Follow field read handles and nextOffset until complete. Read complete types, premises and dependencies before reuse. ' +
        'Historical evidence requires a fresh current check. Installed-frozen declarations are imported by name, never copied or redeclared. ' +
        'Adapt only allowed archived declarations and their required dependencies into owned files. A search miss does not show a theorem is absent.',
      '',
    );
  }
  if (access.libraryCatalog)
    help.section(
      'library',
      `${command} library search --worktree ${quote(access.worktree)} --query 'NAME_OR_DESCRIPTION' --goal 'EXACT_LEAN_CONTEXT'\n` +
        `${command} library get --worktree ${quote(access.worktree)} --name 'QUALIFIED_NAME' --max-bytes 16000\n` +
        'Follow nextOffset until the source is complete. Import installed-frozen names; do not copy library sources. ' +
        `${command} library request --worktree ${quote(access.worktree)} --name 'QUALIFIED_NAME' --reason 'EXACT_USE_AND_PREMISES'\n` +
        'A request saves the current run for host-controlled continuation; it does not mutate frozen dependencies or accept a proof.',
      '',
    );
  help.section(
    'huggingmath',
    `${command} hub --help\n` +
      'Optional transfer of completed frozen results uses hub export, then an operator session profile with preview/apply/record. ' +
      'Keep the profile and import journal outside this research worktree. No upload is part of normal research; ' +
      'historical evidence cannot grant Hub verification, canonical status or publication.',
    '',
  );
  help.section(
    'other-tools',
    `${command} --help lists available commands. Read COMMAND --help before using an unfamiliar interface. ` +
      'Use native web search when actually exposed. Finite checks and kernel-certificate do not call a model or accept the original problem. ' +
      'Their exact input formats are available from their existing --help commands.',
    '',
  );
  return { command, help, leanCheckCommand, longCommandSummary };
}
