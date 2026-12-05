import type { Locale } from './site';
import type { ProofWalkthroughStep } from './proofWalkthroughTypes';
import figureMarkup from './proof-figure-markup.json';

export function renderProofFigure(figure: ProofWalkthroughStep['figure'], locale: Locale): string {
  return figure ? figureMarkup[figure][locale] : '';
}
