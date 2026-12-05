import { localeTag, t } from '../i18n';
import type { FirstResearchBudget } from './firstResearchModel';

export type FirstResearchBudgetField =
  'formalize-minutes' | 'formalize-tokens' | 'research-minutes' | 'research-tokens' | 'research-turns';
export type FirstResearchBudgetIssue = {
  field: FirstResearchBudgetField;
  kind: 'minutes' | 'tokens' | 'turns';
  maximum: number;
};

type FirstResearchBudgetRuntime = {
  first_research_budget_issues(value: FirstResearchBudget, limits: FirstResearchBudget): FirstResearchBudgetIssue[];
  first_research_budget_label(field: FirstResearchBudgetField, translate: typeof t): string;
  first_research_budget_message(
    kind: FirstResearchBudgetIssue['kind'],
    maximum: number,
    locale: string,
    translate: typeof t,
  ): string;
};

let runtime: FirstResearchBudgetRuntime | undefined;

export function setFirstResearchBudgetRuntime(module: FirstResearchBudgetRuntime) {
  runtime = module;
}

export function firstResearchBudgetIssues(
  value: FirstResearchBudget,
  limits: FirstResearchBudget,
): FirstResearchBudgetIssue[] | undefined {
  return runtime?.first_research_budget_issues(value, limits);
}

export function firstResearchBudgetLabel(field: FirstResearchBudgetField): string {
  return runtime?.first_research_budget_label(field, t) ?? '';
}

export function firstResearchBudgetMessage({ kind, maximum }: FirstResearchBudgetIssue): string {
  return runtime?.first_research_budget_message(kind, maximum, localeTag, t) ?? '';
}
