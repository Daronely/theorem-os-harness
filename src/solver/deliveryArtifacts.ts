export type DeliveryArtifact = Readonly<{
  id: string;
  kind: 'owned-source' | 'notes-lean';
  file: string;
  proofPath?: string;
  fileSha256: string;
  sha256: string;
  bytes: number;
  /** Offsets address UTF-16 text in the committed UTF-8 file; hashes address exact UTF-8 bytes. */
  startOffset?: number;
  endOffset?: number;
  declarations: readonly { name: string; header: string; sha256: string; draft: boolean }[];
}>;

export type ReportedLeanCheck = Readonly<{
  status: 'passed' | 'failed' | 'inconclusive';
  path?: string;
  declarations?: readonly string[];
  artifactIds?: readonly string[];
}>;

/** Recoverable candidates and worker claims are never independent Lean evidence. */
export type DeliveryArtifactManifest = Readonly<{
  schema: 'theorem-os.delivery-artifacts.v1';
  scope: 'advisory-unverified';
  problemReceiptDigest: string;
  taskId: string;
  taskDigest: string;
  seedCommit: string;
  commit: string;
  artifacts: readonly DeliveryArtifact[];
  reportedChecks?: readonly ReportedLeanCheck[];
}>;
