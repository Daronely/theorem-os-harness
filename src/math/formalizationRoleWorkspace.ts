import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { canonicalMathJson, mathDigest, readMathFile, readMathText, writeMathFrozen } from './mathRuntimeIo';
import { nativeProcess } from './nativeProcess';
import { assertMathCanonicalPath, isMathPathWithin } from './paths';

export type RoleContract = {
  schema: 'theorem-os.formalization-role-contract.v1';
  roleInstructionsSha256: string;
  outputSchemaSha256: string;
};
export interface FormalizationRoleWorkspace {
  contract(): RoleContract;
  prepare(round: string, name: string): string;
  check(workspace: string, repairing: boolean): void;
  restore(round: string, workspace: string, savedContract: unknown): string;
}

export function formalizationRoleWorkspace(
  input: string,
  instructions: string,
  schema: string,
): FormalizationRoleWorkspace {
  if (nativeProcess) return new nativeProcess.FormalizationRoleWorkspace(input, instructions, schema);
  return {
    contract: () => ({
      schema: 'theorem-os.formalization-role-contract.v1',
      roleInstructionsSha256: mathDigest(instructions),
      outputSchemaSha256: mathDigest(schema),
    }),
    prepare(round, name) {
      if (!name || name === '.' || name === '..' || path.basename(name) !== name) throw new Error('math_path_invalid');
      const base = path.join(round, name);
      const workspace = fs.existsSync(base) ? path.join(round, 'retry-' + crypto.randomUUID(), name) : base;
      assertMathCanonicalPath(workspace);
      fs.mkdirSync(workspace, { mode: 0o700, recursive: true });
      writeMathFrozen(path.join(workspace, 'INPUT.json'), input);
      writeMathFrozen(path.join(workspace, 'ROLE.md'), instructions);
      writeMathFrozen(path.join(workspace, 'OUTPUT.schema.json'), schema);
      return workspace;
    },
    check(workspace, repairing) {
      assertMathCanonicalPath(workspace);
      if (!readMathFile(path.join(workspace, 'INPUT.json'), 8_000_000).bytes.equals(Buffer.from(input)))
        throw new Error(repairing ? 'formalization_role_contract_changed' : 'formalization_role_input_changed');
      if (
        !readMathFile(path.join(workspace, 'ROLE.md'), 1_000_000).bytes.equals(Buffer.from(instructions)) ||
        !readMathFile(path.join(workspace, 'OUTPUT.schema.json'), 1_000_000).bytes.equals(Buffer.from(schema))
      )
        throw new Error('formalization_role_contract_changed');
    },
    restore(round, workspace, savedContract) {
      if (
        !isMathPathWithin(round, workspace) ||
        canonicalMathJson(savedContract) !== canonicalMathJson(this.contract())
      )
        throw new Error('formalization_role_contract_changed');
      this.check(workspace, false);
      return readMathText(path.join(workspace, 'OUTPUT.json'), 2_000_000);
    },
  };
}
