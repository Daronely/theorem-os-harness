#!/usr/bin/env node
// Smoke-check the offline example replay (`theorem-os example replay --dir DIR`):
// verify that the run directory contains summary.json and result.json with the
// expected offline shape, without needing Mathlib or a model API key.
//
// Usage:
//   scripts/smoke-example-replay.mjs <run-directory>
//   scripts/smoke-example-replay.mjs --expect-runtime-error <run-directory>
//
// The second form is for hosts without the pinned Lean toolchain: the replay
// then finishes with status "runtime_error" and reason
// "math_lean_toolchain_unavailable", which is still a complete offline run
// (no provider call). Both files and the offline markers are asserted either
// way; only the terminal status differs.
//
// Exit status is 0 when every assertion passes, 1 otherwise, so CI can use it
// directly. See docs/rust-migration.md (#109).

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';

const args = process.argv.slice(2);
let expectRuntimeError = false;
if (args[0] === '--expect-runtime-error') {
  expectRuntimeError = true;
  args.shift();
}
const directory = args[0];

if (!directory) {
  console.error('usage: smoke-example-replay.mjs [--expect-runtime-error] <run-directory>');
  process.exit(2);
}

const summaryPath = path.join(directory, 'summary.json');
const resultPath = path.join(directory, 'result.json');

const failures = [];
const check = (description, fn) => {
  try {
    fn();
    console.log(`ok   ${description}`);
  } catch (error) {
    failures.push(description);
    console.error(`FAIL ${description}: ${error.message}`);
  }
};

check('summary.json exists after the replay', () => {
  assert.ok(fs.existsSync(summaryPath), `missing ${summaryPath}`);
});
check('result.json exists after the replay', () => {
  assert.ok(fs.existsSync(resultPath), `missing ${resultPath}`);
});

let summary;
let result;
check('summary.json parses as JSON', () => {
  summary = JSON.parse(fs.readFileSync(summaryPath, 'utf8'));
});
check('result.json parses as JSON', () => {
  result = JSON.parse(fs.readFileSync(resultPath, 'utf8'));
});

if (summary && result) {
  // The offline markers hold in both the green and the toolchain-missing case.
  check('summary.modelInvoked is false (no provider call)', () => {
    assert.equal(summary.modelInvoked, false);
  });
  check('summary.official is false (preset replay, not an official run)', () => {
    assert.equal(summary.official, false);
  });
  check('summary.source is "preset-replay"', () => {
    assert.equal(summary.source, 'preset-replay');
  });
  check('result.example.modelInvoked is false (no provider call)', () => {
    assert.equal(result.example?.modelInvoked, false);
  });
  check('result.example.source is "preset-replay"', () => {
    assert.equal(result.example?.source, 'preset-replay');
  });
  check('summary.resultFile points at result.json', () => {
    assert.equal(path.resolve(summary.resultFile), path.resolve(resultPath));
  });

  const expectedStatus = expectRuntimeError ? 'runtime_error' : 'evaluated_passed';
  check(`summary.status is "${expectedStatus}"`, () => {
    assert.equal(summary.status, expectedStatus);
  });
  check(`result.run_outcome is "${expectedStatus}"`, () => {
    assert.equal(result.run_outcome, expectedStatus);
  });
  if (expectRuntimeError) {
    check('result.reason names the missing Lean toolchain', () => {
      assert.equal(result.reason, 'math_lean_toolchain_unavailable');
    });
  } else {
    check('evaluator was not skipped (the Lean kernel ran)', () => {
      assert.notEqual(result.evaluator?.status, 'skipped');
    });
  }
}

if (failures.length > 0) {
  console.error(`\n${failures.length} smoke check(s) failed.`);
  process.exit(1);
}
console.log('\nAll replay smoke checks passed.');
