export type CapacityExplorationFocus = 'construction' | 'interface' | 'decomposition' | 'boundary';

/** Capacity exploration records from the retired host scheduler. */
export type CapacityExploration = Readonly<{
  schema: 'theorem-os.capacity-exploration.v1';
  targetTaskId: string;
  targetTaskDigest: string;
  inputDigest: string;
  focus: CapacityExplorationFocus;
  workerId: string;
  taskDigest: string;
  environmentDigest: string;
  problemReceiptDigest: string;
}>;
