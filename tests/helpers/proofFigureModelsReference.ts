// Reference models used to check the archived Lean source and the Rust-rendered stages.
export type SnakyCell = readonly [number, number];
export type SnakyFigureStage = 'base' | 'placed' | 'fork';
export interface SnakyFigureModel {
  stage: SnakyFigureStage;
  required: readonly SnakyCell[];
  envelope: readonly SnakyCell[];
  gap: SnakyCell;
  parentMove: SnakyCell;
  height: number;
}

export const snakyFigureStages: readonly SnakyFigureStage[] = ['base', 'placed', 'fork'];
const shape: readonly SnakyCell[] = [
  [0, 0],
  [1, 0],
  [2, 0],
  [3, 0],
  [3, 1],
  [4, 1],
];
const origin: SnakyCell = [0, 0];
const shift: SnakyCell = [-4, -1];
const equal = (a: SnakyCell, b: SnakyCell) => a[0] === b[0] && a[1] === b[1];

/** Base row 0 and entry_6, as defined in the accepted SnakyCertificate source. */
export function snakyFigureModel(stage: SnakyFigureStage): SnakyFigureModel {
  const envelope = stage === 'base' ? shape : shape.map(([x, y]): SnakyCell => [x + shift[0], y + shift[1]]);
  const gap = stage === 'placed' ? shift : origin;
  return {
    stage,
    envelope,
    required: envelope.filter(cell => !equal(cell, gap)),
    gap,
    parentMove: origin,
    height: stage === 'fork' ? 2 : 1,
  };
}

export type SnakyForkStage = 'child4' | 'child6' | 'combine' | 'fork';
export interface SnakyForkRow {
  required: readonly SnakyCell[];
  envelope: readonly SnakyCell[];
  height: number;
}
export interface SnakyPlacedChild extends SnakyForkRow {
  child: 4 | 6;
  shift: SnakyCell;
  source: SnakyForkRow;
}
export interface SnakyForkModel {
  stage: SnakyForkStage;
  child4: SnakyPlacedChild;
  child6: SnakyPlacedChild;
  unionRequired: readonly SnakyCell[];
  unionEnvelope: readonly SnakyCell[];
  commonEnvelope: readonly SnakyCell[];
  parent: SnakyForkRow;
  addedRequired: readonly SnakyCell[];
  removedRequired: readonly SnakyCell[];
}

export const snakyForkStages: readonly SnakyForkStage[] = ['child4', 'child6', 'combine', 'fork'];
const hasCell = (cells: readonly SnakyCell[], cell: SnakyCell) => cells.some(other => equal(cell, other));
const translate = (cells: readonly SnakyCell[], [dx, dy]: SnakyCell): SnakyCell[] =>
  cells.map(([x, y]) => [x + dx, y + dy]);
const mergeCells = (...sets: readonly (readonly SnakyCell[])[]): SnakyCell[] =>
  sets
    .flat()
    .filter((cell, index, all) => all.findIndex(other => equal(cell, other)) === index)
    .sort(([ax, ay], [bx, by]) => ax - bx || ay - by);

/** entry_7 = [(4,0,3,4),(6,0,5,4)]; RowData and forkRow in the accepted source. */
export function snakyForkModel(stage: SnakyForkStage): SnakyForkModel {
  const envelope4 = translate(shape, [-3, -1]);
  const source4: SnakyForkRow = {
    required: envelope4.filter(cell => !equal(cell, origin)),
    envelope: envelope4,
    height: 1,
  };
  const source6 = snakyFigureModel('fork');
  const place = (child: 4 | 6, source: SnakyForkRow, shift: SnakyCell): SnakyPlacedChild => ({
    child,
    source,
    shift,
    required: translate(source.required, shift),
    envelope: translate(source.envelope, shift),
    height: source.height,
  });
  const child4 = place(4, source4, [-1, 0]),
    child6 = place(6, source6, [1, 0]);
  const unionRequired = mergeCells(child4.required, child6.required);
  const unionEnvelope = mergeCells(child4.envelope, child6.envelope);
  const commonEnvelope = child4.envelope.filter(cell => hasCell(child6.envelope, cell));
  const parent: SnakyForkRow = {
    required: mergeCells(unionRequired, commonEnvelope).filter(cell => !equal(cell, origin)),
    envelope: mergeCells([origin], unionEnvelope),
    height: 1 + Math.max(child4.height, child6.height),
  };
  return {
    stage,
    child4,
    child6,
    unionRequired,
    unionEnvelope,
    commonEnvelope,
    parent,
    addedRequired: parent.required.filter(cell => !hasCell(unionRequired, cell)),
    removedRequired: unionRequired.filter(cell => !hasCell(parent.required, cell)),
  };
}

export type TruffetStage = 'initial' | 'first' | 'second' | 'compare';
export const truffetStages: readonly TruffetStage[] = ['initial', 'first', 'second', 'compare'];
export interface TruffetPoint {
  coordinates: readonly [number, number, number];
  cost: number;
  row0: { rhs: number; lhs: number; holds: boolean };
  row1: { rhs: number; lhs: number; holds: boolean };
  feasible: boolean;
}
export interface TruffetModel {
  stage: TruffetStage;
  state: 'initial' | 'middle' | 'finalState';
  remaining: readonly (0 | 1)[];
  executedStep: readonly [0 | 1, 0 | 1] | null;
  fixedW1: number | null;
  fixedW0: number | null;
  objective: 'w₀' | '1+w₂';
  normalizedObjective: 'w₀' | '1';
  output: TruffetPoint;
  better: TruffetPoint;
  showOutput: boolean;
  showBetter: boolean;
  costGap: number;
}

/** Evaluate the original rows and original objective, before either substitution. */
export function truffetPoint(w0: number, w1: number, w2 = 0): TruffetPoint {
  const row0 = { rhs: w2, lhs: Math.max(w0, w1), holds: w2 <= Math.max(w0, w1) };
  const row1 = { rhs: Math.max(1 + w1, -2 + w2), lhs: w0, holds: Math.max(1 + w1, -2 + w2) <= w0 };
  return { coordinates: [w0, w1, w2], cost: w0, row0, row1, feasible: row0.holds && row1.holds };
}

/** The two ForcedSingletonStep witnesses and explicit comparison points in the accepted source. */
export function truffetModel(stage: TruffetStage): TruffetModel {
  const afterFirst = stage !== 'initial',
    afterSecond = stage === 'second' || stage === 'compare';
  const output = truffetPoint(1, 0),
    better = truffetPoint(0, -1);
  return {
    stage,
    state: afterSecond ? 'finalState' : afterFirst ? 'middle' : 'initial',
    remaining: afterSecond ? [] : afterFirst ? [0] : [0, 1],
    executedStep: stage === 'first' ? [0, 1] : stage === 'second' ? [1, 0] : null,
    fixedW1: afterFirst ? 0 : null,
    fixedW0: afterSecond ? 1 : null,
    objective: afterSecond ? '1+w₂' : 'w₀',
    normalizedObjective: afterSecond ? '1' : 'w₀',
    output,
    better,
    showOutput: afterSecond,
    showBetter: stage === 'compare',
    costGap: output.cost - better.cost,
  };
}

export type TriangleChoice = 0 | 1 | 2 | 'all';

/** New edge i joins the two tips other than i. These are local matching patterns. */
export function triangleMatching(choice: TriangleChoice) {
  const oldEdges: number[] = choice === 'all' ? [0, 1, 2] : [choice];
  const newEdges: number[] = choice === 'all' ? [] : [choice];
  return {
    oldEdges,
    newEdges,
    k: oldEdges.length,
    t: newEdges.length,
    coverage: [0, 1, 2].map(tip => Number(oldEdges.includes(tip)) + newEdges.filter(edge => edge !== tip).length),
  };
}

export type SeparationCase = 'shared' | 'distinct';
export function separationModel(kind: SeparationCase) {
  const radius = Math.sqrt(3) / 4;
  const upper = kind === 'shared' ? 2 * radius : 1 + 2 * radius;
  const lower = kind === 'shared' ? 1 : Math.sqrt(63) / 4;
  return {
    kind,
    radius,
    upper,
    lower,
    gap: lower - upper,
    segments: kind === 'shared' ? [radius, radius] : [radius, 1, radius],
  };
}

export type FiberCase = 'a' | 'b';
export type FiberStage = 'unit' | 'select' | 'sum';
export const fiberStages: readonly FiberStage[] = ['unit', 'select', 'sum'];
/** Symbolic cases of hpoint; a and b remain arbitrary distinct complex numbers. */
export function fiberModel(stage: FiberStage, branch: FiberCase) {
  return {
    stage,
    branch,
    inFiber: branch === 'a',
    cubeIdentity: branch + '·conj(v)² = v',
    selectedTerm: branch === 'a' ? '(a−b)v' : '0',
    indicator: branch === 'a' ? 1 : 0,
  };
}

/** Group the nonnegative weights of a convex combination by cut mass, for 0 ≤ μ ≤ 1. */
export function convexMassModel(mu: number) {
  const oneWeight = 1 - mu,
    threeWeight = mu,
    excess = 2 * mu;
  return { mu, oneWeight, threeWeight, mass: 1 + excess, excess, onSection: mu === 0 };
}

type Point = readonly [number, number];
export type CoverCorner = '00' | '10' | '01' | '11';

/** The same four cases used by planeEis_corners, in fractional lattice coordinates. */
export function coveringCase(p: number, q: number) {
  const corner: CoverCorner =
    2 * p + q <= 1 && p + 2 * q <= 1 ? '00' : 2 * p + q >= 2 && p + 2 * q >= 2 ? '11' : q <= p ? '10' : '01';
  const a = Number(corner[0]),
    b = Number(corner[1]);
  const u = p - a,
    v = q - b,
    quadratic = u * u + u * v + v * v;
  return {
    p,
    q,
    corner,
    a,
    b,
    u,
    v,
    quadratic,
    distanceSquared: (9 * quadratic) / 16,
    distance: (3 * Math.sqrt(quadratic)) / 4,
    radius: Math.sqrt(3) / 4,
  };
}

const lower: Point[] = [
  [0, 0],
  [0.5, 0],
  [1 / 3, 1 / 3],
  [0, 0.5],
];
const right: Point[] = [
  [0.5, 0],
  [1, 0],
  [1, 0.5],
  [2 / 3, 2 / 3],
  [1 / 3, 1 / 3],
];
export const coveringRegions: Record<CoverCorner, Point[]> = {
  '00': lower,
  '10': right,
  '01': right.map(([p, q]) => [q, p]),
  '11': lower.map(([p, q]) => [1 - p, 1 - q]),
};
// This affine map preserves the Euclidean geometry of P(p,q)=(3p/4+3q/8,3√3q/8).
export function coveringPlotPoint(p: number, q: number): Point {
  return [34 + 148 * p + 74 * q, 196 - 74 * Math.sqrt(3) * q];
}
