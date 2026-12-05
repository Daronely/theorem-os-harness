export type ProofReadingPosition = { anchor: string; proofSha: string };

type LocationRuntime = {
  focused_problem_href(href: string, anchor: string): string;
  read_proof_reading_position(parameters: URLSearchParams): ProofReadingPosition | undefined;
  theorem_directory_return(value: string | undefined, currentHref: string): string | undefined;
  archive_reading_return(
    value: string | undefined,
    proofId: string,
    currentHref: string,
    proofSha: string,
  ): string | undefined;
};

let workbenchRuntime: (LocationRuntime & { default(): Promise<unknown> }) | undefined;
let workbenchLoading: Promise<void> | undefined;
const runtime = () =>
  (globalThis as typeof globalThis & { theoremosPage?: LocationRuntime }).theoremosPage ?? workbenchRuntime;

/** The hosted editor loads the shared browser module when it opens an archive handoff. */
export function loadProofReadingLocation(): Promise<void> {
  if (runtime() || typeof window === 'undefined') return Promise.resolve();
  const path = '/browser/workbench.js';
  return (workbenchLoading ??= import(path)
    .then(async (module: NonNullable<typeof workbenchRuntime>) => {
      await module.default();
      workbenchRuntime = module;
    })
    .catch(() => {
      workbenchLoading = undefined;
    }));
}

/** A follow-up identifies a selected position; it never supplies the quoted mathematics. */
export function focusedProblemHref(href: string, anchor: string): string {
  const wasm = runtime();
  if (wasm) return wasm.focused_problem_href(href, anchor);
  // Headless rendering has no browser asset to initialize.
  const at = href.indexOf('?'),
    prefix = at < 0 ? href : href.slice(0, at);
  const parameters = new URLSearchParams(at < 0 ? '' : href.slice(at + 1));
  parameters.set('archiveFocus', anchor);
  return `${prefix}?${parameters}`;
}

/** A position belongs to the exact accepted source, rather than a historical run. */
export function readProofReadingPosition(parameters: URLSearchParams): ProofReadingPosition | undefined {
  const wasm = runtime();
  if (wasm) return wasm.read_proof_reading_position(parameters);
  const anchor = parameters.get('reading') ?? '',
    proofSha = parameters.get('readingSha') ?? '';
  return anchor.length <= 200 &&
    /^proof-(?:derivation-[A-Za-z0-9_-]+|source-(?:target|helper)-[1-9][0-9]*)$/u.test(anchor) &&
    /^[a-f0-9]{64}$/u.test(proofSha)
    ? { anchor, proofSha }
    : undefined;
}

/** Only the originating workbench directory may be a proof's return destination. */
export function theoremDirectoryReturn(value: string | null, currentHref: string): string | undefined {
  const wasm = runtime();
  if (wasm) return wasm.theorem_directory_return(value ?? undefined, currentHref);
  if (!value) return undefined;
  try {
    const current = new URL(currentHref),
      destination = new URL(value, current);
    const directory = new URL(
      current.pathname.endsWith('/en/archive.html') ? '../../theorems.html' : '../theorems.html',
      current,
    );
    if (
      destination.origin !== current.origin ||
      destination.pathname !== directory.pathname ||
      destination.username ||
      destination.password ||
      destination.searchParams.get('collection') !== 'solved'
    )
      return undefined;
    return `${destination.pathname}${destination.search}${destination.hash}`;
  } catch {
    return undefined;
  }
}

/** The handoff may remember a reading location, never choose another problem or source. */
export function archiveReadingReturn(
  value: string | undefined,
  proofId: string,
  currentHref: string,
  proofSha: string,
): string | undefined {
  const wasm = runtime();
  if (wasm) return wasm.archive_reading_return(value, proofId, currentHref, proofSha);
  if (!value) return undefined;
  try {
    const current = new URL(currentHref),
      destination = new URL(value, current);
    if (
      destination.origin !== current.origin ||
      destination.username ||
      destination.password ||
      !['/classics/archive.html', '/classics/en/archive.html'].includes(destination.pathname)
    )
      return undefined;
    const original = new URLSearchParams(destination.hash.slice(1));
    if (original.get('proof') !== proofId || original.get('tab') !== 'reading') return undefined;
    const parameters = new URLSearchParams({ proof: proofId, tab: 'reading', status: 'verified' });
    const position = readProofReadingPosition(original);
    if (position?.proofSha === proofSha) {
      parameters.set('reading', position.anchor);
      parameters.set('readingSha', position.proofSha);
    }
    const directory = theoremDirectoryReturn(original.get('return'), destination.href);
    if (directory) parameters.set('return', directory);
    destination.search = '';
    destination.hash = parameters.toString();
    return destination.href;
  } catch {
    return undefined;
  }
}
