import { useLayoutEffect, useRef } from 'preact/hooks';
import type { ResearchFeedback, ResearchFeedbackTarget } from '../researchProjectTypes';
import type { WebGuidanceRecord } from '../collaboration';
import { locale } from '../i18n';
import { mountGuidanceOutcome } from './guidanceOutcomeModel';

export type GuidanceOutcomeProps = {
  feedback?: ResearchFeedback;
  guidance?: WebGuidanceRecord;
  onOpenTask?: (target: ResearchFeedbackTarget, task: { id: string; version: string }) => void;
  onOpenRunTask?: (task: { id: string; version: string }) => void;
};

export function GuidanceOutcome({ feedback, guidance, onOpenTask, onOpenRunTask }: GuidanceOutcomeProps) {
  const root = useRef<HTMLDivElement>(null);
  const view = useRef<ReturnType<typeof mountGuidanceOutcome>>();
  const english = locale === 'en';
  const canOpenRunTask = !!onOpenRunTask;
  useLayoutEffect(() => {
    if (!root.current) return;
    const mounted = (view.current = mountGuidanceOutcome(root.current));
    return () => {
      mounted?.free();
      view.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    view.current?.update(feedback, guidance, english, canOpenRunTask);
  }, [feedback, guidance, english, canOpenRunTask]);
  return (
    <div
      ref={root}
      style={{ display: 'contents' }}
      onClick={event => {
        const control = (event.target as Element | null)?.closest<HTMLElement>('[data-guidance-task]');
        if (!control) return;
        const { guidanceTask, guidanceTaskId: id, guidanceTaskVersion: version } = control.dataset;
        if (id === undefined || version === undefined) return;
        if (guidanceTask === 'decision') {
          onOpenRunTask?.({ id, version });
        } else if (
          feedback?.target &&
          onOpenTask &&
          event.button === 0 &&
          !event.metaKey &&
          !event.ctrlKey &&
          !event.shiftKey &&
          !event.altKey
        ) {
          event.preventDefault();
          onOpenTask(feedback.target, { id, version });
        }
      }}
    />
  );
}
