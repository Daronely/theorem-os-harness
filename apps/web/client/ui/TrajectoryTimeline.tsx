import { useLayoutEffect, useRef } from 'preact/hooks';
import { t } from '../../i18n';
import { workerPhaseLabel } from '../collaborationUi';
import { createTrajectoryTimeline, type TimelineAction, type TimelineInput, type TimelineView } from '../trajectory';

type Props = {
  input: TimelineInput;
  window?: { start: number; end: number };
  cursor?: [string, string];
  onAction: TimelineAction;
};

export function TrajectoryTimeline(props: Props) {
  const root = useRef<HTMLElement>(null);
  const view = useRef<TimelineView>();
  const action = useRef(props.onAction);
  action.current = props.onAction;
  useLayoutEffect(() => {
    const instance = createTrajectoryTimeline(root.current!, t, workerPhaseLabel, (...args) => action.current(...args));
    view.current = instance;
    return () => {
      instance.free();
      view.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    view.current?.update(
      JSON.stringify(props.input),
      props.window ? [props.window.start, props.window.end] : [],
      props.cursor ?? [],
    );
  });
  return <figure ref={root} />;
}
