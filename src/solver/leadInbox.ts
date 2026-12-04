import type { DeliveryRecord } from './deliveries';
import type { TaskRecord } from './tasks';

export type IdlePeerEpisode = { since: number; at: number; count: number };
export type IdlePeerWake = {
  at: number;
  workerIds: string[];
  count?: number;
  episodes?: Record<string, IdlePeerEpisode>;
};

/** What the previous Lead turn saw when it started; a continuation reports changes since then. */
export type LeadInboxBasis = { at: number; planVersion?: string; statuses: Record<string, TaskRecord['status']> };
export type LeadInbox = {
  since: number;
  planChanged: boolean;
  deliveries: {
    id: string;
    kind: DeliveryRecord['kind'];
    status: DeliveryRecord['status'];
    producer: string;
    taskId?: string;
    summary: string;
    needsDecision?: true;
    lemmaRequests?: number;
  }[];
  omittedDeliveries: number;
  statusChanges: { taskId: string; from?: TaskRecord['status']; to?: TaskRecord['status'] }[];
  omittedStatusChanges: number;
  idleWorkers: {
    workerId: string;
    role: string;
    idleMs: number;
    stage?: string;
    candidateCount?: number;
    reasons?: Record<string, number>;
  }[];
  /** Peers stopped since the basis; their reservations no longer bind live peers in this process. */
  stoppedWorkers?: { workerId: string; role: string; error?: string; releasedTaskIds: string[] }[];
};
