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
