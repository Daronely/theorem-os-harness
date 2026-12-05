type Text = { zh: string; en: string };
export type ChatLibraryReference = {
  catalogDigest: string;
  file: string;
  declaration: string;
  title: Text;
  summary: Text;
  expression: string;
  type: string;
  import: string;
  source: string;
  conditions: { expression: string; meaning: Text }[];
  context: string[];
};

type Runtime = {
  decode_library_references(value: unknown): ChatLibraryReference[];
  library_reference_id(item: ChatLibraryReference): string;
  with_library_references(question: string, references: readonly ChatLibraryReference[], language: 'zh' | 'en'): string;
};
let runtime: Runtime | undefined;

export function setChatReferenceRuntime(module: Runtime) {
  runtime = module;
}

function referenceRuntime() {
  if (!runtime) throw new Error('The chat library reference runtime is unavailable');
  return runtime;
}

export function libraryReferenceId(item: ChatLibraryReference): string {
  return referenceRuntime().library_reference_id(item);
}

/** Persist only the mathematical reference fields, alongside the owner's unsent draft. */
export function decodeLibraryReferences(value: unknown): ChatLibraryReference[] {
  return referenceRuntime().decode_library_references(value);
}

/** The visible question stays separate; the actual message includes the complete pinned reference. */
export function withLibraryReferences(
  question: string,
  references: readonly ChatLibraryReference[],
  language: 'zh' | 'en',
): string {
  if (!references.length) return question;
  return referenceRuntime().with_library_references(question, references, language);
}
