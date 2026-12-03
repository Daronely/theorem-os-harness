import { maskLeanComments } from '../math/leanSyntax';
import { inspectLeanDeclarationRegions } from '../math/leanSource';
import { nativeProcess } from '../math/nativeProcess';

// Attribute lines and `omit/include/open/... in` commands bind to the next command, which is `end NS` once their declaration is removed.
const modifiers =
  /^(?:private|protected|public|noncomputable|nonrec|unsafe|partial|meta)(?:\s+(?:private|protected|public|noncomputable|nonrec|unsafe|partial|meta))*$/u;
const inPrefix =
  /^(?:(?:local|scoped|private|public)\s+)*(?:omit|include|open|set_option|variable|attribute|unseal|notation|macro|syntax)\b[\s\S]*\sin$/u;
function attributes(command: string): boolean {
  let depth = 0;
  for (let index = 0; index < command.length; index++) {
    if (depth) depth += command[index] === '[' ? 1 : command[index] === ']' ? -1 : 0;
    else if (command.startsWith('@[', index)) {
      depth = 1;
      index++;
    } else if (!/\s/u.test(command[index])) return false;
  }
  return !depth;
}

/** Move an attached document comment, attribute lines and `... in` prefix commands with their declaration
 * without changing archived patch text. The result never precedes `floor`, the previous declaration's end. */
export function declarationStartWithDoc(source: string, startOffset: number, floor?: number): number {
  if (nativeProcess) return nativeProcess.taskDeclarationStart(source, startOffset, floor);
  const lineStart = source.lastIndexOf('\n', startOffset - 1) + 1;
  const low = Math.min(
    lineStart,
    floor ??
      Math.max(
        0,
        ...inspectLeanDeclarationRegions(source)
          .filter(region => region.endOffset <= lineStart)
          .map(region => region.endOffset),
      ),
  );
  const masked = maskLeanComments(source.slice(low)),
    at = (offset: number) => offset - low;
  const indentation = startOffset - lineStart - source.slice(lineStart, startOffset).trimStart().length;
  let start = lineStart;
  for (;;) {
    const doc = docCommentStart(source, start);
    if (doc >= low && doc < start) {
      start = doc;
      continue;
    }
    // Walk over blank, comment and continuation lines to the head of the previous command.
    let head = start;
    while (head > low) {
      const line = at(head) < 2 ? low : masked.lastIndexOf('\n', at(head) - 2) + 1 + low;
      const text = masked.slice(at(line), at(head)).replace(/\r?\n$/u, '');
      head = line;
      if (text.trim() && text.length - text.trimStart().length <= indentation) break;
    }
    const command = masked.slice(at(head), at(start)).trim();
    if (head >= start || !command || (!attributes(command) && !modifiers.test(command) && !inPrefix.test(command)))
      return start;
    start = head;
  }
}

function docCommentStart(source: string, lineStart: number): number {
  let cursor = lineStart;
  while (cursor > 0 && /\s/u.test(source[cursor - 1])) cursor--;
  if (source.slice(cursor - 2, cursor) !== '-/') return lineStart;
  cursor -= 2;
  let depth = 1;
  while (cursor > 0) {
    const pair = source.slice(cursor - 2, cursor);
    if (pair === '-/') {
      depth++;
      cursor -= 2;
    } else if (pair === '/-') {
      cursor -= 2;
      if (--depth === 0) {
        const commentLine = source.lastIndexOf('\n', cursor - 1) + 1;
        return source.startsWith('/--', cursor) && !source.slice(commentLine, cursor).trim() ? commentLine : lineStart;
      }
    } else cursor--;
  }
  return lineStart;
}
