// Freeze the existing public tutorial and direct solver's compatibility data for native startup.
// Ordinary prepared problems derive their own identity from their seed commit.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { bootstrapLocalExample, LOCAL_EXAMPLE_FAILED_PROOF, LOCAL_EXAMPLE_PROOF } from '../src/math/localExample';
import { replayModules } from './mathematics/runExample';
import { mathDigest, canonicalMathJson } from '../src/math/mathRuntimeIo';
import { readSolverProblem } from '../src/solver/problem';
import { directSolverModules, solverMethodDigest, solverModuleConfiguration } from '../src/solver/modules';

const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-tutorial-contract-'));
try {
  const workspace = path.join(directory, 'workspace');
  const { workspaceRoot, projectRoot, activeProblemPath, ...receipt } = bootstrapLocalExample(workspace);
  const {
    workspace: _w,
    activeProblemPath: _p,
    receiptDigest: _r,
    baseCommit: _c,
    ...problem
  } = readSolverProblem(workspaceRoot, activeProblemPath);
  const reference = {
    receipt,
    problem,
    sources: Object.fromEntries(
      [...receipt.trustedFiles, ...receipt.solverOwnedFiles].map(file => [
        file,
        fs.readFileSync(path.join(projectRoot, file), 'utf8'),
      ]),
    ),
    replay: {
      candidates: [LOCAL_EXAMPLE_FAILED_PROOF, LOCAL_EXAMPLE_PROOF],
      configuration: solverModuleConfiguration(replayModules()),
      digest: solverMethodDigest(replayModules(), 'independent'),
    },
    seed: Object.fromEntries(
      [...receipt.trustedFiles, ...receipt.solverOwnedFiles].map(file => [
        file,
        mathDigest(fs.readFileSync(path.join(projectRoot, file))),
      ]),
    ),
  };
  const method = {
    configuration: solverModuleConfiguration(directSolverModules),
    digest: solverMethodDigest(directSolverModules, 'independent'),
  };
  const output = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../rust/cli/src/startup');
  for (const [name, data] of [
    ['tutorial.json', reference],
    ['method.json', method],
  ] as const) {
    const file = path.join(output, name);
    const encoded = JSON.stringify(JSON.parse(canonicalMathJson(data)), null, 2) + '\n';
    if (process.argv.includes('--check')) {
      if (fs.readFileSync(file, 'utf8') !== encoded) throw new Error(`Native ${name} differs from the current solver`);
    } else fs.writeFileSync(file, encoded);
  }
} finally {
  fs.rmSync(directory, { recursive: true, force: true });
}
