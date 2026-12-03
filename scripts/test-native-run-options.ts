// Compare the same solver-facing API across the source host and its pinned addon.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { buildSync } from 'esbuild';
import type * as RunOptions from '../src/solver/runOptions';
import type { SolverRunState } from '../src/solver/archive';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-run-options-'));
const require = createRequire(import.meta.url);
try {
  const addon = fs.readFileSync(
    process.env.THEOREMOS_TEST_PROCESS_ADDON || path.join(root, 'target/release/libtheoremos_process.so'),
  );
  fs.writeFileSync(path.join(directory, 'theoremos-process.node'), addon, { mode: 0o444 });
  const read = (native: boolean): typeof RunOptions => {
    const file = path.join(directory, native ? 'native.cjs' : 'source.cjs');
    buildSync({
      entryPoints: [path.join(root, 'src/solver/runOptions.ts')],
      bundle: true,
      platform: 'node',
      format: 'cjs',
      outfile: file,
      ...(native && {
        define: {
          __THEOREMOS_NATIVE_PROCESS_SHA256__: JSON.stringify(createHash('sha256').update(addon).digest('hex')),
        },
      }),
    });
    return require(file);
  };
  const legacy = read(false),
    native = read(true);
  const result = (f: () => unknown) => {
    try {
      const value = f();
      return { value: JSON.parse(JSON.stringify(value, (_, v) => (v === Infinity ? 'Infinity' : v))) };
    } catch (e) {
      return { error: (e as Error).message };
    }
  };
  let count = 0;
  const compare = (args: string[], entry = 'cli', saved?: SolverRunState, customModules = false) => {
    const evaluate = (m: typeof RunOptions) => {
      const options = m.parseRunOptions(args, entry);
      if (options.help) return options;
      const strategy = m.resolveRunStrategy(
        options,
        saved,
        args.some(a => a === '--model' || a.startsWith('--model=')),
        customModules,
      );
      return { options, strategy, limits: m.resolveRunLimits(options, strategy, Boolean(saved?.planApproval)) };
    };
    assert.deepEqual(
      result(() => evaluate(native)),
      result(() => evaluate(legacy)),
      args.join(' '),
    );
    count++;
  };
  const cases = [
    [],
    ['--workers', '1'],
    ['--agent-team', '8'],
    ['--agent-team', '9'],
    ['--agent-team', '1'],
    ['--skill-max-agents', '3'],
    ['--skill-preferred-profiles', 'D011'],
    ['--research-mode', 'legacy'],
    ['--research-mode', 'invalid'],
    ['--common-research-skill', 'native'],
    ['--research-mode', 'skill', '--agent-team', '3', '--skill-max-agents', '4'],
    ['--workers', '01'],
    ['--workers', '3'],
    ['--harness', 'cli'],
    ['--harness', 'cli', '--model', 'demo'],
    ['--harness', 'cli', '--model', 'demo', '--agent-team', '2'],
    ['--harness', 'claude-code', '--model', 'fixture', '--skill-loading', 'native'],
    ['--plan-approval'],
    ['--scheduler=critical-path'],
    ['--scheduler=invalid'],
    ['--method=unknown'],
    ['--module-plan', 'file', '--scheduler=continuation'],
    ['--explanation-language', 'de'],
    ['--continuation-source-run', 'file', '--workers', '1'],
    ['--continuation-source-run', 'f', '--continuation-manifest', 'm'],
    ['--coordination', 'cooperative'],
    ['--portfolio-seconds=0'],
    ['--help=true'],
    ['--help'],
    ['--bogus'],
    ['ignored'],
    ['--', 'positional'],
    ['--model', '--resume'],
    ['--model'],
    ['--model=A', '--model=B', '--workers', '1'],
    ['--codex', 'X', '--harness-executable', 'Y'],
  ];
  for (const args of cases) {
    compare(args);
    compare(args, 'internal');
  }
  compare(['--scheduler=critical-path'], 'internal', undefined, true);
  compare(['--module-plan', 'file'], 'internal', undefined, true);
  for (const key of [
    'max-run-seconds',
    'max-turns',
    'max-total-tokens',
    'evaluator-timeout-seconds',
    'max-turn-seconds',
    'prepare-timeout-seconds',
    'proof-timeout-seconds',
  ]) {
    for (const literal of ['0', '1', '0x10', '1e2', '2.5', '-1', '', '  ', '9007199254740991', '9007199254740992'])
      compare(['--' + key + '=' + literal]);
  }
  const saved = {
    model: 'old-model',
    coordination: 'independent',
    researchSkillWorkflow: 'full',
    researchMode: 'skill',
    researchSkill: { loading: 'native' },
    researchDelegation: { mode: 'team', maxAgents: 6 },
  } as SolverRunState;
  compare(['--resume'], 'cli', saved);
  compare(['--resume', '--model', 'another'], 'cli', saved);
  compare(['--resume', '--harness', 'cli'], 'cli', saved);
  const state = {
    schema: 'deepscientist.math.solver.v1',
    problem: { workspace: '/proof', receiptDigest: 'problem' },
    worktree: '/run/worktree',
    agentHarness: { id: 'codex', configurationDigest: 'config' },
    agentSessionPlan: { id: 'plan' },
    model: 'frozen',
    methodDigest: 'old-method',
    tokenBudget: { maxTotalTokens: 1024 },
  } as unknown as SolverRunState;
  const input = {
    workspace: '/proof',
    worktree: '/run/worktree',
    researchMode: 'legacy',
    agentHarness: { configurationDigest: 'config', id: 'codex' },
    receiptDigest: 'problem',
    plannedSession: { id: 'plan' },
    hostLibrary: false,
    legacyMethod: false,
    coordination: 'cooperative',
    planApproval: false,
    identity: { model: 'frozen', methodDigest: 'old-method', knowledgeDigest: undefined },
  };
  for (const [stateChanges, changed] of [
    [{}, {}],
    [{}, { agentHarness: { id: 'cli' } }],
    [{}, { researchMode: 'skill' }],
    [{}, { plannedSession: { id: 'other' } }],
    [{}, { coordination: 'independent' }],
    [{}, { planApproval: true }],
    [{}, { workspace: '/other' }],
    [{}, { identity: { ...input.identity, model: 'other' } }],
    [{ knowledgeDigest: 'pinned' }, {}],
    [{ methodDigest: undefined }, { legacyMethod: true }],
    [{ writerStopUnconfirmed: {} }, {}],
    [{ continuationDigest: 'historical' }, { hostLibrary: true }],
  ] as const) {
    const v = { ...state, ...stateChanges } as SolverRunState;
    assert.deepEqual(
      result(() => native.frozenRunConfiguration(v, { ...input, ...changed })),
      result(() => legacy.frozenRunConfiguration(v, { ...input, ...changed })),
    );
    count++;
  }
  console.log(`Native run configuration matched the source host in ${count} comparisons.`);
} finally {
  fs.rmSync(directory, { recursive: true, force: true });
}
