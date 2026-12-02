import { leanTopLevelTokenIndexes } from './leanSyntax';

const local = /^\$\d+$/u;
const atom = /^(?:\$\d+|\d+)$/u;
const capturedBinder = /^\$i\d+$/u;
const delimiters = new Map([
  ['(', ')'],
  ['[', ']'],
  ['{', '}'],
  ['⟨', '⟩'],
  ['⦃', '⦄'],
]);

/** Match normalized conclusions by substituting concrete terms for theorem locals. */
export function goalSpecialization(goal: readonly string[], wholeEquality: boolean) {
  const equalityIndex = wholeEquality ? leanTopLevelTokenIndexes(goal).find(index => goal[index] === '=') : undefined;
  const groups = new Map<number, number>();
  const stack: number[] = [];
  for (const [index, token] of goal.entries()) {
    if (delimiters.has(token)) stack.push(index);
    else if (')]}⟩⦄'.includes(token)) {
      const open = stack.pop();
      if (open !== undefined && delimiters.get(goal[open]) === token) groups.set(open, index);
    }
  }

  return (theorem: readonly string[]) => {
    const args = new Map<string, readonly string[]>();
    let index = 0;
    let specialized = false;
    for (let slot = 0; slot < theorem.length; slot++) {
      const token = theorem[slot];
      if (!local.test(token)) {
        if (token !== goal[index++]) return undefined;
        continue;
      }

      // A whole argument of ‖…‖ may be printed without its outer parentheses.
      let end = index;
      if (theorem[slot - 1] === '‖' && theorem[slot + 1] === '‖') {
        while (end < goal.length && goal[end] !== '‖') {
          if (')]}⟩⦄'.includes(goal[end])) return undefined;
          end = (groups.get(end) ?? end) + 1;
        }
        if (goal[end] !== '‖') return undefined;
      } else if (equalityIndex !== undefined && slot === 0 && theorem[1] === '=') {
        end = equalityIndex;
      } else if (
        equalityIndex !== undefined &&
        index === equalityIndex + 1 &&
        slot === theorem.length - 1 &&
        theorem[slot - 1] === '='
      ) {
        end = goal.length;
      } else if (goal[index] === '(' && groups.has(index)) {
        end = groups.get(index)! + 1;
      } else if (index < goal.length && atom.test(goal[index])) {
        end = index + 1;
      }
      const consumed = end - index;
      let start = index;
      index = end;
      while (goal[start] === '(' && groups.get(start) === end - 1) {
        start++;
        end--;
      }
      if (end <= start) return undefined;
      const value = goal.slice(start, end);
      if (value.some(part => capturedBinder.test(part))) return undefined;
      const prior = args.get(token);
      if (prior && (prior.length !== value.length || prior.some((part, i) => part !== value[i]))) return undefined;
      args.set(token, value);
      if (consumed > 1 || !local.test(value[0])) specialized = true;
    }
    return specialized && index === goal.length ? args : undefined;
  };
}
