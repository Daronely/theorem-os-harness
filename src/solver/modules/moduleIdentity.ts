import { canonicalMathJson, mathDigest } from '../../math/mathRuntimeIo';
import {
  researchModulePlanSchema,
  type ResearchModulePlan,
  type CustomResearchModule,
  type ResearchModuleSlot,
} from './policy';

export const MAX_RESEARCH_WORKERS = 8;
export type SolverModuleIdentity = { id: string; versions: Record<string, string> };
/** The runtime and optional web registry share these exact frozen component identities. */
export const directSolverModuleIdentity: SolverModuleIdentity = {
  id: 'direct-v1',
  versions: {
    M1: 'bounded-codex-turn-v15/distinct-recovery-delivery-v1/provider-diagnostics-v1/saved-plan-recovery-v1/closed-writer-ownership-v1/advisory-draft-recovery-v1/session-admission-v1/closed-statement-ownership-v1/feasibility-session-v1/observed-turn-ledger-v1/session-scoped-usage-v1/persistent-provider-cooldown-v1/context-overflow-recovery-v1/initial-planning-budget-v1/trusted-local-stop-v1/initial-plan-publication-v1/observed-knowledge-use-v1/diagnostic-log-ownership-v1/turn-ledger-removed-v1/advisory-scratch-ownership-v1/durable-reasoning-checkpoint-v1/lead-thread-continuation-v1/bounded-coordination-checkpoints-v1/live-saved-context-yield-v1/published-context-checkpoint-v1/compaction-aware-checkpoints-v1/cooperative-stray-quarantine-v1/bounded-proof-search-v1/installed-library-before-model-v1/installed-library-reference-observation-v1/agent-library-request-v1/context-proof-ready-handoff-v1/scoped-research-save-notice-v1/early-initial-plan-notice-v1/scoped-advisory-backoff-v1/conditional-connection-checkpoints-v1/sent-responsibility-context-v1/checkpoint-research-handoff-v1/durable-research-handoff-wait-v1/retained-notes-attribution-v1/feasibility-notice-only-handoff-v1/host-library-before-research-v1/final-review-checkpoint-v1',
    M2: 'lean-kernel-v14/declaration-prefix-projection-v1/task-root-references-v1/conditional-child-changes-v1/scoped-conditional-projection-v1/exact-input-failure-reuse-v1/conditional-projection-identity-v1/attributed-batch-evidence-v1/fixed-candidate-references-v1/exact-projection-cache-v1/shared-source-index-v1/host-consumer-connection-v1/content-projection-reuse-v1/ready-integration-batches-v1/coded-lean-diagnostics-v1/live-exact-projection-recheck-v1/lean-diagnostic-word-classification-v1/advisory-scratch-checkout-v1/host-tactic-battery-v1/definition-tasks-v1/battery-vacuity-probe-v1/untouched-seed-request-failure-v1/isolated-module-builds-v1/frozen-library-modules-v1/host-family-assembly-v1/projection-dependency-diagnostics-v1/installed-library-application-v1/installed-library-candidate-pool-v1/installed-library-iff-application-v1/installed-library-equality-application-v1/installed-library-named-requests-v1/installed-library-rewrite-v1/installed-library-lemma-pool-v1/installed-library-premise-application-v1/installed-library-premise-retrieval-v1/installed-library-fair-premise-pool-v1/installed-library-composed-applications-v1/import-closure-diagnostics-cache-v1/proof-import-before-theorem-v1/typed-helper-command-rejection-v1/installed-library-conclusion-relevance-v1/notation-source-inputs-v1/implicit-instance-cleanup-v1/persistent-tactic-failure-reuse-v1/notation-quotation-context-v1/static-notation-analysis-v1/conditional-source-context-v1/universe-polymorphic-conditional-projection-v1/original-definition-kind-canonical-check-v1/conditional-lemma-macro-normalization-v1/submitted-helper-tactic-battery-v1/battery-grind-v1',
    M3: 'route-budget-v12/blocker-or-routes-v1/structured-provider-failure-v1/assignable-work-v1/advisory-settlement-v3/goal-scoped-advancement-v1/early-route-checks-v1/ready-consumers-v1/evidence-ranked-routes-v2/capacity-free-ranking-v1/active-or-frontier-v1/context-overflow-recovery-v1/pending-validation-v1/trusted-local-stop-v1/host-consumer-connection-v1/definition-task-readiness-v1/scoped-next-checks-v1/yielded-advisory-proof-frontier-v1/consumer-goal-attribution-v1/fixed-review-requests-v1',
    M4: 'task-interface-context-v31/original-goal-frontier-v3/finished-objective-refs-v1/work-contract-v2/research-handoff-batches-v3/resume-drafts-v1/assignment-knowledge-hints-v1/deferred-handoff-inputs-v1/mathematical-route-planning-v1/complete-research-findings-v1/consumer-interfaces-v1/current-feedback-v1/complete-checkpoints-v1/early-feasibility-v1/parallel-questions-v2/local-attempt-feedback-v1/compact-handoff-sources-v1/exact-interface-diversity-v1/bounded-route-focus-v1/compact-inline-manifest-v1/adopted-research-use-v1/bounded-knowledge-metadata-v1/interface-idf-v1/overflow-optional-budget-v1/initial-planning-budget-v1/required-research-challenges-v1/initial-plan-publication-v1/scoped-route-findings-v1/observed-knowledge-use-v1/lean-json-diagnostics-v1/host-consumer-connection-v1/finite-boolean-evidence-v1/live-research-publication-v1/current-residual-goal-v1/continuation-attachments-v1/accepted-consumer-knowledge-v1/single-delivery-protocol-v1/route-focused-knowledge-v1/independent-goal-knowledge-batch-v1/route-finding-batch-v1/primary-led-removed-v1/assigned-proof-only-diagnostics-v1/lean-prover-v1/host-capacity-exploration-v1/explicit-handoff-publication-v1/advisory-scratch-roots-v1/exact-gap-checkpoint-context-v1/lead-continuation-context-v1/shared-new-helper-ownership-v1/compact-proof-role-context-v1/precise-gap-correction-context-v1/full-plan-adoption-context-v1/coordination-first-context-v1/explicit-research-source-context-v1/short-challenge-assessments-v1/live-plan-rejection-feedback-v1/request-scoped-checkpoint-feedback-v1/worker-checkpoint-feedback-v1/lead-planning-inputs-v1/plan-revision-context-v1/lead-inbox-context-v1/definition-task-context-v1/reference-search-context-v1/definition-knowledge-context-v1/math-tools-context-v1/kernel-certificates-v1/goal-path-review-v1/blueprint-fields-v1/theory-modules-v1/definition-sanity-lemmas-v1/goal-path-decisions-context-v1/owned-declaration-index-v1/library-packs-v1/task-families-v1/team-progress-review-context-v1/source-dependency-review-context-v1/atomic-observations-and-application-hints-v1/scoped-relation-pool-v1/executable-next-check-v1/proof-search-context-v1/installed-library-retrieval-v1/installed-library-application-context-v1/reusable-knowledge-index-v1/installed-library-named-requests-v1/conclusion-focused-knowledge-v1/agent-full-library-context-v1/critical-premise-context-v1/executable-initial-plan-context-v1/bounded-owned-declaration-lookup-v1/continuation-query-batches-v1/critical-inference-guidance-v1/plan-connection-guidance-v1/warm-lead-plan-rejection-v1/host-library-context-revalidation-v1/knowledge-candidate-refill-v1/mathematical-knowledge-ranking-v1/scoped-finding-relevance-v1/decorated-quantifier-fallback-v1/bounded-mathematical-reference-recall-v1/review-independence-context-v1/optional-final-review-context-v1/fixed-review-questions-v1',
    M5: 'route-cooperation-v33/persistent-failed-input-v1/continuous-frontier-input-v1/research-handoff-batches-v3/assignable-work-v1/resumable-lead-drafts-v1/assignment-deliveries-v1/scoped-research-drafts-v1/review-dispatches-v1/recoverable-delivery-cursors-v1/recoverable-human-edits-v1/recoverable-proof-integration-v1/deferred-handoff-reactivation-v1/concurrent-frontier-recovery-v1/complete-research-findings-v1/consumer-interface-projection-v1/independent-feasibility-v1/ranked-assignment-v1/local-checkpoint-evidence-v1/stable-handoff-inputs-v1/local-attempt-identity-v1/exact-inflight-questions-v1/description-source-recheck-v1/conditional-restore-v1/live-capacity-exploration-v1/snapshot-statement-review-reuse-v1/concurrent-merged-check-v1/adopted-research-use-v1/fixed-candidate-statement-scope-v1/semantic-dependency-review-v1/nonblocking-plan-validation-v1/exact-projection-cache-v1/required-research-challenges-v1/initial-plan-publication-v1/observed-knowledge-use-v1/host-consumer-connection-v1/live-research-publication-v1/typed-helper-preflight-v1/stale-preflight-cancellation-v1/type-projection-preflight-reuse-v1/stale-plan-recheck-stop-v1/shared-statement-preparation-v1/scoped-statement-types-v1/empty-route-list-v1/route-evidence-obligations-v1/primary-led-removed-v1/source-contract-local-repair-v1/unlimited-dispatch-recovery-v1/assignment-condition-snapshot-v1/conditional-dependency-order-v1/original-goal-capacity-coverage-v1/assigned-source-diagnostic-preflight-v1/current-batch-projection-v1/stalled-plan-continuous-recovery-v1/actual-dependency-invalidation-v1/lean-prover-v1/host-capacity-exploration-v1/explicit-handoff-publication-v1/semantic-lead-checkpoints-v1/continuation-handoff-provenance-v1/advisory-stagnation-recovery-v1/explicit-mathematical-gap-recovery-v1/shared-responsibility-assessment-v1/recorded-dispatch-waits-v1/full-plan-explicit-adoption-v1/scoped-delivery-correction-chain-v1/legacy-research-without-finding-v1/research-source-snapshots-v1/source-bound-mathematical-gap-v1/large-delivery-lines-v1/executable-work-assessment-v1/lead-planning-only-v1/plan-revision-patches-v1/lead-inbox-v1/stopped-worker-release-v1/definition-task-dependencies-v1/goal-path-stall-wake-v1/goal-path-answer-coverage-v1/substantive-goal-path-decisions-v1/source-dependency-connect-v1/active-goal-progress-review-v1/executable-goal-review-v1/host-search-checkpoint-v1/executable-next-check-v1/installed-library-dispatch-v1/ascii-forall-statement-shapes-v1/missing-declaration-environment-stability-v1/fresh-goal-progress-v1/missing-research-delivery-recovery-v1/superseded-reservation-release-v1/reseeded-connection-permission-v1/question-bound-advisory-blockers-v1/plan-helper-type-contract-v1/library-probe-advisory-feedback-v1/conditional-research-screening-v1/typed-connection-draft-resume-v1/task-draft-continuation-v1/checkpoint-research-handoff-v1/canonical-dependency-snapshots-v1/verified-canonical-publication-v1/saved-research-transfer-v1/retained-notes-attribution-v1/host-definition-contract-checks-v1/negative-outcome-decisions-v1/definite-type-parser-errors-v1/retained-source-input-discovery-isolation-v1/source-bound-feasibility-drafts-v1/lead-plan-rejection-inbox-v1/checkpointed-connection-prerequisite-yield-v1/fresh-conditional-continuation-reuse-v1/frozen-import-preflight-v1/successor-checked-proof-handoff-v1/final-review-priority-v1/optional-final-review-v1/consumer-finding-notice-v1/fixed-review-requests-v1',
  },
};

export function configuredSolverModuleIdentity(method: string, scheduler: string): SolverModuleIdentity {
  if (method !== 'direct') throw new Error('invalid --method');
  if (!['plan', 'critical-path', 'continuation'].includes(scheduler)) throw new Error('invalid --scheduler');
  const base = directSolverModuleIdentity;
  return scheduler === 'plan'
    ? base
    : {
        id: base.id,
        versions: {
          ...base.versions,
          M3:
            scheduler === 'critical-path'
              ? `${base.versions.M3}/critical-path-v1`
              : `${base.versions.M3}/continuation-v5/original-goal-frontier-v3/ready-consumers-v1`,
          M5: `${base.versions.M5}/shared-work-v1`,
        },
      };
}

/** Compute the same version identity used to construct executable modules, without loading agent sessions. */
export function configuredResearchModuleIdentity(
  plan?: ResearchModulePlan,
  coordination: 'cooperative' | 'independent' = 'cooperative',
  workers = 4,
): {
  identity: SolverModuleIdentity;
  plan: ResearchModulePlan | null;
  rules: CustomResearchModule[];
  customized: boolean;
} {
  if (plan === undefined) return { identity: directSolverModuleIdentity, plan: null, rules: [], customized: false };
  if (!['cooperative', 'independent'].includes(coordination)) throw new Error('math_module_invalid_coordination');
  if (!Number.isSafeInteger(workers) || workers < 1 || workers > MAX_RESEARCH_WORKERS)
    throw new Error('math_module_invalid_workers');
  const configuration = researchModulePlanSchema.parse(plan) as ResearchModulePlan;
  const base = configuredSolverModuleIdentity('direct', configuration.scheduler);
  const rules = configuration.custom.filter(
    module => module.enabled && (module.slot !== 'M5' || (coordination === 'cooperative' && workers > 1)),
  );
  if (!rules.length && configuration.context === 'full')
    return { identity: base, plan: configuration, rules, customized: false };
  const digest = mathDigest(
    canonicalMathJson({
      schema: 'theorem-os.research-module-plan.v1',
      scheduler: configuration.scheduler,
      context: configuration.context,
      custom: rules,
    }),
  );
  const version = (slot: Exclude<ResearchModuleSlot, 'M4'>) => {
    const selected = rules.filter(module => module.slot === slot);
    return selected.length
      ? `${base.versions[slot]}/custom-rules-v1:${mathDigest(canonicalMathJson(selected))}`
      : base.versions[slot]!;
  };
  return {
    identity: {
      id: `${base.id}/custom-plan-v1:${digest}`,
      versions: {
        ...base.versions,
        M1: version('M1'),
        M3: version('M3'),
        M5: version('M5'),
        M4: `${base.versions.M4}/custom-context-v1:${digest}`,
      },
    },
    plan: configuration,
    rules,
    customized: true,
  };
}

export function solverModuleConfiguration(modules: { id: string }): SolverModuleIdentity {
  return {
    id: modules.id,
    versions: Object.fromEntries(
      Object.entries(modules)
        .filter(([key]) => key !== 'id')
        .map(([key, module]) => [key, (module as unknown as { version: string }).version]),
    ),
  };
}

/** Preserve the default historical identity while binding independent runs to their mode. */
export function solverIdentityMethodDigest(
  identity: SolverModuleIdentity,
  coordination: 'cooperative' | 'independent',
) {
  return mathDigest(
    canonicalMathJson({
      id: identity.id,
      versions: Object.entries(identity.versions),
      ...(coordination === 'independent' ? { coordination } : {}),
    }),
  );
}

export function solverMethodDigest(modules: { id: string }, coordination: 'cooperative' | 'independent') {
  return solverIdentityMethodDigest(solverModuleConfiguration(modules), coordination);
}
