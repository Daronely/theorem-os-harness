import { describe, expect, it } from 'vitest';
import { workbenchRuntime } from './helpers/workbenchDraftRuntime';

const { estimate_research_amounts: estimate, parse_research_rate: parseRate } = workbenchRuntime;

describe('upfront research cost planning', () => {
  it('keeps an unknown rate distinct from an explicitly free rate', () => {
    for (const input of ['', ' ', '-1', 'Infinity', 'not a rate', '1000001']) expect(parseRate(input)).toBeUndefined();
    expect(parseRate('0')).toBe(0);
    expect(parseRate('0.25')).toBe(0.25);
  });
  it('estimates the statement and proof limits separately', () => {
    expect(estimate(new Float64Array([60_000, 200_000]), 10)).toEqual(new Float64Array([0.6, 2]));
    expect(estimate(new Float64Array([500_000]), 0)).toEqual(new Float64Array([0]));
  });
  it('does not display an amount for missing or invalid execution limits', () => {
    for (const tokens of [0, -1, 1.5, NaN, Infinity])
      expect(estimate(new Float64Array([60_000, tokens]), 10)).toBeUndefined();
  });
});
