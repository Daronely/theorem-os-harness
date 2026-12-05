import { render, type ComponentChildren } from 'preact';
import { Icon, Spinner } from './Icon';

const painted = new WeakSet<Element>();
/** Renders into an element from the static page; the first render replaces the markup Preact did not create. */
export function paint(root: Element, view: ComponentChildren) {
  if (!painted.has(root)) {
    root.textContent = '';
    painted.add(root);
  }
  render(<>{view}</>, root);
}

const glyph = (name: string) => (name === 'spinner' ? <Spinner /> : <Icon name={name} />);
/** An icon button's content: the named icon, or a spinner while it is busy. */
export function renderGlyph(root: Element, name: string) {
  paint(root, glyph(name));
}
/** A labelled button's content: icon (or spinner) followed by the label. */
export function renderGlyphLabel(root: Element, name: string, label: string) {
  paint(
    root,
    <>
      {glyph(name)}
      <span>{label}</span>
    </>,
  );
}

export function renderFacts(
  root: Element,
  facts: ReadonlyArray<readonly [label: string, value: unknown, mono?: boolean]>,
) {
  paint(
    root,
    facts.map(([label, value, mono]) => (
      <div key={label}>
        <dt>{label}</dt>
        <dd class={mono ? 'mono' : undefined}>{String(value ?? '')}</dd>
      </div>
    )),
  );
}
