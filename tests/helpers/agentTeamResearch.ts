import fs from 'node:fs';
import path from 'node:path';
import { canonicalMathJson, mathDigest } from '../../src/math/mathRuntimeIo';
import type {
  AgentTeamResearchArtifactReference,
  AgentTeamResearchArtifactStatus,
  AgentTeamResearchState,
} from '../../src/solver/agentTeamResearch';

export function writeArchivedAgentTeamResearch(input: {
  directory: string;
  state: AgentTeamResearchState;
  agentId: string;
  taskId: string;
  commit: string;
  summary: string;
  status: AgentTeamResearchArtifactStatus;
  text?: string;
}): AgentTeamResearchArtifactReference {
  const { directory, state, agentId, taskId, commit, summary, status, text } = input;
  const artifact = {
    schema: 'theorem-os.agent-team-research-artifact.v1',
    runId: state.runId,
    environmentDigest: state.environmentDigest,
    problemReceiptDigest: state.problem.receiptDigest,
    agentId,
    taskId,
    commit,
    summary,
    status,
    advisory: true,
    originalProblemAcceptance: 'not-assessed',
    notes:
      text === undefined
        ? null
        : { file: 'RESEARCH.md', sha256: mathDigest(text), bytes: Buffer.byteLength(text), text },
  };
  const id = mathDigest(canonicalMathJson(artifact));
  const file = path.join(directory, id + '.json');
  fs.mkdirSync(directory, { recursive: true });
  fs.writeFileSync(file, canonicalMathJson({ ...artifact, id }), { mode: 0o400 });
  return { id, agentId, taskId, commit, path: file };
}
