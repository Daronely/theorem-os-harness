import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import type { SolutionRoute } from '../../solutionRoute';
import { loadSolutionRouteView, mountSolutionRoute } from '../../solutionRouteView';

type Props = {
  model: SolutionRoute;
  selection?: string;
  compact?: boolean;
  onOpen?: (target: string) => void;
  onSelect?: (id: string) => void;
};

function syncSelection(
  host: HTMLDivElement,
  view: ReturnType<typeof mountSolutionRoute>,
  selection: string | undefined,
  syncing: { current: boolean },
) {
  if (
    selection === undefined ||
    host.querySelector<HTMLElement>('[data-solution-heading]')?.dataset.solutionHeading === selection
  )
    return;
  syncing.current = true;
  try {
    view.select(selection);
  } finally {
    syncing.current = false;
  }
}

/** Keep the shared graph mounted when polling or the surrounding reader redraws. */
export function SolutionRouteGraph(props: Props) {
  const host = useRef<HTMLDivElement>(null),
    current = useRef(props),
    controller = useRef<ReturnType<typeof mountSolutionRoute>>();
  const syncing = useRef(false);
  const [failed, setFailed] = useState(false);
  const [attempt, retry] = useState(0);
  current.current = props;
  useLayoutEffect(() => {
    const element = host.current;
    if (!element) return;
    let disposed = false;
    setFailed(false);
    void loadSolutionRouteView()
      .then(() => {
        if (disposed) return;
        const view = mountSolutionRoute(element, current.current.model, {
          compact: current.current.compact,
          onOpen: target => current.current.onOpen?.(target),
          onSelect: id => {
            if (!syncing.current) current.current.onSelect?.(id);
          },
        });
        controller.current = view;
        syncSelection(element, view, current.current.selection, syncing);
      })
      .catch(() => {
        if (!disposed) setFailed(true);
      });
    return () => {
      disposed = true;
      controller.current?.destroy();
      controller.current = undefined;
    };
  }, [props.model.id, attempt]);
  useLayoutEffect(() => {
    controller.current?.update(props.model);
  }, [props.model]);
  useLayoutEffect(() => {
    if (host.current && controller.current) syncSelection(host.current, controller.current, props.selection, syncing);
  }, [props.model, props.selection]);
  return (
    <>
      <div class="solution-route-host" ref={host} />
      {failed && (
        <button type="button" class="button" onClick={() => retry(value => value + 1)}>
          {props.model.locale === 'en' ? 'Reload the solution route' : '重新加载解题路线'}
        </button>
      )}
    </>
  );
}
