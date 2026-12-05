import { setBackgroundReviewRuntime, type BackgroundReviewRuntime } from './backgroundReview';
import { setCorrespondenceViewRuntime, type CorrespondenceViewRuntime } from './correspondence';
import {
  setFormalizationQuoteRuntime,
  setRichProseRuntime,
  type FormalizationQuoteRuntime,
  type RichProseRuntime,
} from './explainText';

export type EvidenceRuntime = BackgroundReviewRuntime &
  CorrespondenceViewRuntime &
  FormalizationQuoteRuntime &
  RichProseRuntime;

export function setEvidenceRuntime(module: EvidenceRuntime) {
  setBackgroundReviewRuntime(module);
  setCorrespondenceViewRuntime(module);
  setFormalizationQuoteRuntime(module);
  setRichProseRuntime(module);
}
