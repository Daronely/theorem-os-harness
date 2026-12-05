import type { WebFormalization } from '../formalizationTypes';
import { locale, t } from '../i18n';

export type BackgroundReviewState = NonNullable<WebFormalization['backgroundReview']>;

export type BackgroundReviewRuntime = {
  background_review_pending(review?: BackgroundReviewState): boolean;
  render_background_review(
    review: BackgroundReviewState,
    compact: boolean,
    english: boolean,
    translate: typeof t,
  ): string;
};
let runtime: BackgroundReviewRuntime | undefined;

export function setBackgroundReviewRuntime(module: BackgroundReviewRuntime) {
  runtime = module;
}

/** Background work keeps polling alive without making generation or proof actions busy. */
export const backgroundReviewPending = (review?: BackgroundReviewState): boolean =>
  runtime?.background_review_pending(review) ?? false;

/** One independent review of the frozen statement. */
export function BackgroundReview({ review, compact = false }: { review?: BackgroundReviewState; compact?: boolean }) {
  if (!review || !runtime) return null;
  const props = {
    'data-background-review': review.status,
    dangerouslySetInnerHTML: { __html: runtime.render_background_review(review, compact, locale === 'en', t) },
  };
  return compact ? (
    <div class="background-review" {...props} />
  ) : (
    <section class="explain-section background-review" {...props} />
  );
}
