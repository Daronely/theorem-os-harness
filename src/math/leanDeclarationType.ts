import { nativeProcess } from './nativeProcess';
import { isSimpleLeanName, leanNameWithoutRoot, maskLeanComments, maskLeanCommentsAndStrings } from './leanSyntax';

/** Convert a pasted declaration signature to a type term. Lean still checks the type and universe parameters. */
export function parseLeanDeclarationType(
  type: string,
  declarationNames: readonly string[],
): { type: string; universes?: string[] } {
  if (nativeProcess) return nativeProcess.parseLeanDeclarationType(type, declarationNames);
  const masked = maskLeanCommentsAndStrings(type);
  const first = masked.search(/\S/u);
  if (first < 0) return { type };
  const nameStart = masked.startsWith('_root_.', first) ? first + '_root_.'.length : first;
  const name = declarationNames.map(leanNameWithoutRoot).find(candidate => {
    const end = nameStart + candidate.length;
    return (
      masked.startsWith(candidate, nameStart) && (masked.startsWith('.{', end) || /[\s:([{⦃]/u.test(masked[end] ?? ''))
    );
  });
  let start = name ? nameStart + name.length : first;
  let universes: string[] | undefined;
  if (name && masked.startsWith('.{', start)) {
    const end = masked.indexOf('}', start + 2);
    if (end < 0) return { type };
    universes = masked
      .slice(start + 2, end)
      .trim()
      .split(/\s*,\s*/u);
    if (!universes.every(universe => isSimpleLeanName(universe) && !universe.includes('.'))) return { type };
    start = end + 1;
  }
  const pairs: Readonly<Record<string, string>> = { '(': ')', '[': ']', '{': '}', '⦃': '⦄', '⟨': '⟩' };
  const closing: string[] = [];
  for (let position = start; position < masked.length; position++) {
    const character = masked[position]!;
    if (!closing.length && character === ':' && masked[position + 1] !== '=') {
      // Removing binder comments prevents a trailing line comment from swallowing the inserted comma.
      const binders = maskLeanComments(type.slice(start, position)).trim();
      const conclusion = type.slice(position + 1).trimEnd();
      if (!conclusion.trimStart()) return { type };
      // Lean uses the first line's indentation to distinguish a local binding's value from its body.
      const multiline = /[\r\n]/u.test(conclusion);
      const body = multiline ? conclusion : conclusion.trimStart();
      return { type: binders ? `∀ ${binders},${multiline ? '' : ' '}${body}` : body, ...(universes && { universes }) };
    }
    if (character === closing.at(-1)) closing.pop();
    else if (Object.hasOwn(pairs, character) && (closing.length || character !== '⟨')) closing.push(pairs[character]!);
    else if (!closing.length && !/\s/u.test(character)) return { type };
  }
  return { type };
}
