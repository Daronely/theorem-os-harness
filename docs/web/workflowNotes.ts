import notes from './archive-workflow-notes.json';
import type { Locale } from './site';

// Verification fixtures compare displayed summaries against the archived delivery notes.
export function workflowNote(deliveryId: string, locale: Locale): string | undefined {
  return locale === 'zh' && Object.hasOwn(notes, deliveryId)
    ? (notes as Record<string, string>)[deliveryId]
    : undefined;
}
