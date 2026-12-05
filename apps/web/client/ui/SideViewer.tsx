import type { ComponentChildren } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { revealViewer } from '../motion';
import { NativeWorkbenchSideViewer, type WorkbenchSideViewer } from '../sourceText';
import { t } from '../../i18n';

export type ViewerMode = { id: string; label: string; current: boolean; select: () => void };
export type SideViewerProps = {
  id: string;
  title: ComponentChildren;
  subtitle?: string;
  modes?: ViewerMode[];
  actions?: ComponentChildren;
  /** Identifies viewer controls when the surrounding result rerenders. */
  focusKey: string;
  onClose: () => void;
  children: ComponentChildren;
};

/** The workbench supplies the title, body and actions to the native side viewer. */
export function SideViewer(props: SideViewerProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  const modes = useRef<HTMLDivElement>(null);
  const view = useRef<WorkbenchSideViewer>();
  const current = useRef(props);
  current.current = props;

  useLayoutEffect(() => {
    if (!NativeWorkbenchSideViewer) throw new Error('The side viewer runtime is unavailable');
    const instance = new NativeWorkbenchSideViewer(dialog.current!, close.current!, modes.current!, t, mode => {
      if (mode === undefined) current.current.onClose();
      else current.current.modes?.find(candidate => candidate.id === mode)?.select();
    });
    view.current = instance;
    if (dialog.current!.open) revealViewer(dialog.current!, () => instance.opening_animation());
    return () => {
      instance.free();
      view.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    view.current?.update(props.focusKey, JSON.stringify(props.modes ?? []));
  });

  const heading = `${props.id}-heading`;
  return (
    <dialog ref={dialog} id={props.id} class="side-viewer" aria-labelledby={heading}>
      <header class="side-viewer-heading">
        <div class="side-viewer-title">
          <h4 id={heading}>{props.title}</h4>
          {props.subtitle && <p>{props.subtitle}</p>}
        </div>
        {props.actions}
        <button ref={close} type="button" class="icon-button" />
      </header>
      <div ref={modes} class="source-switch side-viewer-modes" />
      <div class="side-viewer-body">{props.children}</div>
    </dialog>
  );
}
