import { expect, it } from 'vitest';
import { mathToolsUsageInstruction, type MathTools } from '../src/math/mathTools';
const worktree = "/proof/worker's directory";
const tools: MathTools = {
  root: '/tools',
  digest: 'tools-digest',
  tools: [
    { name: 'python-math', version: '1', purpose: 'Installed scientific Python.', commands: ['math-python'] },
    { name: 'references', version: '1', purpose: 'Reference lookup.', commands: ['reference-search'] },
  ],
};

it('offers stateful reference commands only when the frozen tool set includes reference-search', () => {
  const unavailable = { ...tools, tools: tools.tools.filter(tool => !tool.commands.includes('reference-search')) };
  const text = mathToolsUsageInstruction(unavailable, worktree);
  expect(text).toContain('Use math-python');
  expect(text).not.toContain('reference-search');
  expect(text).not.toContain('search-batch');
  expect(text).not.toContain('follow REF');
});
