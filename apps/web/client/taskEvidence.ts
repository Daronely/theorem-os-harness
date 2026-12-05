import type { WebCheckReceipt, WebDelivery, WebObservation } from '../collaboration';
import { t } from '../i18n';

type DeliveryLinks = {
  markup: string;
  hasSources: boolean;
  hasChecks: boolean;
  environment: string | null;
};

export type TaskEvidenceRuntime = {
  workbench_task_check_key(
    id: string,
    taskId: string,
    taskVersion: string,
    commit: string,
    sourceDigest: string,
    environmentDigest: string,
  ): string;
  workbench_delivery_links(delivery: string, observation: string, translate: typeof t): string;
  workbench_task_check_markup(receipt: string, id: string, identity: string, translate: typeof t): string | undefined;
};

let runtime: TaskEvidenceRuntime;

export function setTaskEvidenceRuntime(module: TaskEvidenceRuntime) {
  runtime = module;
}

export function taskCheckKey(check: WebCheckReceipt) {
  return runtime.workbench_task_check_key(
    check.id,
    check.taskId,
    check.taskVersion,
    check.commit,
    check.sourceDigest,
    check.environmentDigest,
  );
}

export function deliveryEvidenceScope(observation: WebObservation) {
  return JSON.stringify({
    environment: observation.inspection.configuration.environmentDigest,
    tasks: [...observation.inspection.tasks, ...(observation.history ?? [])].map(({ id, version }) => ({
      id,
      version,
    })),
    sources: observation.sources.map(({ source, dependencySources, ...identity }) => identity),
    checks: observation.checks.map(({ record, ...identity }) => identity),
  });
}

export function deliveryLinks(delivery: WebDelivery, observation: string): DeliveryLinks {
  const { kind, taskId, taskDigest, commit, sourceDigest, evidence } = delivery;
  return JSON.parse(
    runtime.workbench_delivery_links(
      JSON.stringify({ kind, taskId, taskDigest, commit, sourceDigest, evidence }),
      observation,
      t,
    ),
  );
}

export function taskCheckMarkup(receipt: WebCheckReceipt, id: string, identity = '') {
  return runtime.workbench_task_check_markup(JSON.stringify(receipt), id, identity, t);
}
