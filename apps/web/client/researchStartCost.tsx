import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale, localizeMessage, t } from '../i18n';

type ResearchCostStage = { kind: 'formalization' | 'proof'; tokens: number };
type Request = <T>(url: string, init?: RequestInit) => Promise<T>;
export type ResearchStartCostProps = {
  owner: string;
  account: boolean;
  request: Request;
  providerId: string;
  model: string;
  stages: readonly ResearchCostStage[];
  locked?: boolean;
  onSetTokenLimit?(): void;
};

type CostView = {
  update(formalization: number | undefined, proof: number, locked: boolean, canAdjust: boolean): void;
  free(): void;
};
type Runtime = {
  ResearchStartCostView: new (
    root: HTMLElement,
    provider: string,
    model: string,
    account: boolean,
    locale: string,
    translate: typeof t,
    request: (signal?: AbortSignal, body?: string) => Promise<unknown>,
    adjust: () => void,
  ) => CostView;
};

let runtime: Runtime | undefined;

export function setResearchStartCostRuntime(module: Runtime) {
  runtime = module;
}

export function ResearchStartCost(props: ResearchStartCostProps) {
  const root = useRef<HTMLDivElement>(null);
  const view = useRef<CostView>();
  const adjust = useRef(props.onSetTokenLimit);
  adjust.current = props.onSetTokenLimit;
  const formalization = props.stages.find(stage => stage.kind === 'formalization')?.tokens;
  const proof = props.stages.find(stage => stage.kind === 'proof')?.tokens ?? 0;
  const canAdjust = Boolean(props.onSetTokenLimit);
  useLayoutEffect(() => {
    if (!runtime || !root.current) return;
    const mounted = new runtime.ResearchStartCostView(
      root.current,
      props.providerId,
      props.model,
      props.account,
      locale === 'en' ? 'en-US' : 'zh-CN',
      t,
      async (signal, body) => {
        try {
          return await props.request(
            '/api/research/workspace/rates',
            body ? { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body } : { signal },
          );
        } catch (cause) {
          throw localizeMessage(cause instanceof Error ? cause.message : String(cause));
        }
      },
      () => adjust.current?.(),
    );
    view.current = mounted;
    return () => {
      mounted.free();
      view.current = undefined;
    };
  }, [props.owner, props.account, props.providerId, props.model, props.request]);
  useLayoutEffect(() => {
    view.current?.update(formalization, proof, Boolean(props.locked), canAdjust);
  });
  return <div ref={root} />;
}

export function renderResearchStartCost(target: HTMLElement, props?: ResearchStartCostProps) {
  target.hidden = !props;
  render(props ? <ResearchStartCost {...props} /> : null, target);
}
