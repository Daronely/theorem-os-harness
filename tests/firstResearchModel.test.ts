import { describe, expect, it } from 'vitest';
import { webFormalizationDefaults } from '../apps/web/formalizationTypes';

describe('first research preparation', () => {
  it('starts every new workbench solve with no budget limit', () => {
    expect(webFormalizationDefaults).toEqual({
      maxRunSeconds: 0,
      maxTotalTokens: 0,
      research: { maxRunSeconds: 0, maxTotalTokens: 0, maxTurns: 0 },
    });
  });
});
