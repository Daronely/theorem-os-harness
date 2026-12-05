import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchJourneyEvolution, ResearchObservationRef } from '../researchJourneyTypes';
import { loadLeanSource } from './sourceText';

type Props = {
  data?: ResearchJourneyEvolution;
  error?: string;
  loading: boolean;
  selected?: ResearchObservationRef;
  choose(value?: ResearchObservationRef): void;
  refresh(): void;
};
type Picker = { update(state: string): void; free(): void };
type Runtime = {
  ResearchEvolution: new (
    root: HTMLElement,
    english: boolean,
    choose: (sequence?: number, stateDigest?: string) => void,
    refresh: () => void,
  ) => Picker;
};

function update(view: Picker, { data, error, loading, selected }: Props) {
  view.update(JSON.stringify({ moments: data?.moments, error, loading, selected }));
}

export function ResearchEvolutionPicker(props: Props) {
  const host = useRef<HTMLElement>(null);
  const mounted = useRef<Picker>();
  const latest = useRef(props);
  latest.current = props;
  useLayoutEffect(() => {
    const element = host.current;
    if (!element) return;
    let active = true;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active) return;
      const { ResearchEvolution } = runtime as typeof runtime & Runtime;
      const picker = new ResearchEvolution(
        element,
        locale === 'en',
        (sequence, stateDigest) =>
          latest.current.choose(
            sequence === undefined || stateDigest === undefined ? undefined : { sequence, stateDigest },
          ),
        () => latest.current.refresh(),
      );
      mounted.current = picker;
      update(picker, latest.current);
    });
    return () => {
      active = false;
      mounted.current?.free();
      mounted.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    if (mounted.current) update(mounted.current, props);
  }, [props.data, props.error, props.loading, props.selected]);
  return <section ref={host} class="research-evolution" data-research-evolution />;
}
