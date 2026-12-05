import interfaceMathematics from '../../resources/theorem-os-library/interface-mathematics.json';
import type {
  InstalledLibraryDeclarationContext,
  InstalledLibraryDefinition,
  InstalledLibraryEntry,
} from './installedLibraryTypes';

type Text = { zh: string; en: string };
export type InstalledLibraryMathematics = {
  summary: Text;
  conditions: { label: Text; expression: string; meaning: Text }[];
  conclusion: Text;
  expression: string;
  usage: string;
  context: Text;
  scopeConditions: { label: Text; expression: string; meaning: Text }[];
};
const text = (zh: string, en: string): Text => ({ zh, en });

// Curated summaries and definition bodies shared with the installed library service.
const explanations: Record<string, Text> = interfaceMathematics.explanations;
const definitionBodies: Record<string, string> = interfaceMathematics.definitionBodies;

const pairs: Record<string, string> = { '(': ')', '{': '}', '[': ']', '⦃': '⦄' };
function topLevelColon(value: string): number {
  const stack: string[] = [];
  for (let index = 0; index < value.length; index++) {
    const character = value[index];
    if (pairs[character]) stack.push(pairs[character]);
    else if (character === stack.at(-1)) stack.pop();
    else if (character === ':' && !stack.length && value[index + 1] !== '=') return index;
  }
  return -1;
}
function binderGroups(header: string): string[] {
  const groups: string[] = [];
  for (let index = 0; index < header.length; index++) {
    if (!pairs[header[index]]) continue;
    const start = index,
      stack = [pairs[header[index]]];
    while (stack.length && ++index < header.length) {
      if (pairs[header[index]]) stack.push(pairs[header[index]]);
      else if (header[index] === stack.at(-1)) stack.pop();
    }
    if (!stack.length) groups.push(header.slice(start, index + 1));
  }
  return groups;
}
function typeMeaning(value: string): Text {
  const basic: Record<string, Text> = {
    ℕ: text('自然数', 'natural number'),
    Nat: text('自然数', 'natural number'),
    ℤ: text('整数', 'integer'),
    ℚ: text('有理数', 'rational number'),
    ℝ: text('实数', 'real number'),
    ℂ: text('复数', 'complex number'),
    Prop: text('命题', 'proposition'),
    'Type*': text('类型', 'type'),
  };
  if (basic[value]) return basic[value];
  if (/^Finset\s/u.test(value)) return text('有限集合', 'finite set');
  if (/^Set\s/u.test(value)) return text('集合', 'set');
  if (/^Matrix\s/u.test(value)) return text('矩阵', 'matrix');
  if (/^Submodule\s/u.test(value)) return text('线性子空间', 'linear subspace');
  if (/^Seminorm\s/u.test(value)) return text('半范数', 'seminorm');
  if (/^List\s/u.test(value)) return text('列表', 'list');
  if (/^Multiset\s/u.test(value)) return text('多重集合', 'multiset');
  if (/^Fin\s/u.test(value)) return text('有限下标', 'finite index');
  if (/^Type\b|^Type\*/u.test(value)) return text('类型', 'type');
  if (/^Polynomial\s/u.test(value)) return text('多项式', 'polynomial');
  if (/^∀/u.test(value)) return text('依赖所列指标的函数', 'dependent function over the indicated indices');
  if (value.includes('≃')) return text('所示类型间的等价', 'equivalence between the displayed types');
  if (/Subrepresentation\b/u.test(value)) return text('表示的不变子空间', 'invariant subspace of a representation');
  if (/SimpleGraph\b/u.test(value)) return text('简单图', 'simple graph');
  if (/LooplessMultigraph\b/u.test(value)) return text('无自环多重图', 'loopless multigraph');
  if (/Measure\b/u.test(value)) return text('测度', 'measure');
  if (/PMF\b/u.test(value)) return text('概率质量函数', 'probability mass function');
  if (value.includes('→')) return text('具有所示定义域和值域的函数', 'function with the displayed domain and codomain');
  return text('具有所示类型的数学对象', 'mathematical object of the displayed type');
}
function hypothesisMeaning(value: string): Text {
  if (/^∀/u.test(value)) return text('对所列全部指标均成立', 'holds for every indicated index');
  if (/^∃/u.test(value)) return text('存在满足此条件的对象', 'an object satisfying this condition exists');
  if (value.includes('≠')) return text('两者不相等', 'the two expressions differ');
  if (value.includes('≤')) return text('满足所示非严格界', 'satisfies the displayed non-strict bound');
  if (value.includes('<')) return text('满足所示严格界', 'satisfies the displayed strict bound');
  if (value.includes('∈')) return text('属于所示集合', 'belongs to the displayed set');
  if (/ConvexOn/u.test(value)) return text('函数在所示集合上凸', 'the function is convex on the displayed set');
  if (/ConcaveOn/u.test(value)) return text('函数在所示集合上凹', 'the function is concave on the displayed set');
  return text('要求此命题成立', 'this proposition is assumed');
}
function condition(group: string) {
  const body = group.slice(1, -1).trim(),
    colon = topLevelColon(body);
  const names = colon < 0 ? '' : body.slice(0, colon).trim(),
    expression = colon < 0 ? body : body.slice(colon + 1).trim();
  if (group.startsWith('[')) {
    const structures: Record<string, Text> = {
      AddCommGroup: text('加法交换群结构', 'additive commutative group structure'),
      CommRing: text('交换环结构', 'commutative ring structure'),
      Field: text('域结构', 'field structure'),
      Fintype: text('有限类型及其枚举', 'finite type with an enumeration'),
      DecidableEq: text('可判定的相等关系', 'decidable equality'),
      NormedAddCommGroup: text('带范数的加法交换群', 'normed additive commutative group'),
      NormedSpace: text('赋范向量空间结构', 'normed vector space structure'),
      InnerProductSpace: text('内积空间结构', 'inner product space structure'),
      FiniteDimensional: text('有限维向量空间', 'finite-dimensional vector space'),
      Nonempty: text('类型非空', 'nonempty type'),
      Finite: text('有限类型', 'finite type'),
      Group: text('群结构', 'group structure'),
      Semiring: text('半环结构', 'semiring structure'),
    };
    return {
      label: text('结构条件', 'Structure'),
      expression,
      meaning: structures[expression.split(/\s/u)[0]] ?? text('所示类型类条件', 'the displayed typeclass condition'),
    };
  }
  const isHypothesis =
    /^h[^\s]*$/u.test(names) ||
    /^(?:∀|∃|¬|0\s*[<≤]|[A-Za-z\d_]+\s*[<≤=≠])/u.test(expression) ||
    /^(?:ConvexOn|ConcaveOn|StrictConvexOn|StrictConcaveOn|Function\.Injective|Function\.Surjective)\b/u.test(
      expression,
    );
  return {
    label: isHypothesis
      ? text(names ? `假设 ${names}` : '假设', names ? `Assumption ${names}` : 'Assumption')
      : text(names ? `参数 ${names}` : '参数', names ? `Input ${names}` : 'Input'),
    expression,
    meaning: isHypothesis ? hypothesisMeaning(expression) : typeMeaning(expression),
  };
}
function generalConclusion(entry: InstalledLibraryEntry, expression: string): Text {
  if (entry.kind === 'definition') {
    const meaning = typeMeaning(expression);
    return text(`定义一个${meaning.zh}。`, `Defines a ${meaning.en}.`);
  }
  const stack: string[] = [],
    relations: string[] = [];
  for (let index = 0; index < expression.length; index++) {
    const character = expression[index];
    if (pairs[character]) stack.push(pairs[character]);
    else if (character === stack.at(-1)) stack.pop();
    else if (!stack.length && '↔→∧∨≤<≠=∈⊆'.includes(character)) relations.push(character);
  }
  if (/^∃/u.test(expression))
    return text('存在满足所示性质的对象。', 'An object with the displayed properties exists.');
  if (/^∀/u.test(expression))
    return text(
      '所示结论对给定范围内的全部对象成立。',
      'The displayed conclusion holds for every object in the indicated range.',
    );
  if (relations.includes('↔')) return text('所示两个命题等价。', 'The two displayed propositions are equivalent.');
  if (relations.includes('→'))
    return text(
      '由箭头左侧的条件可推出右侧命题。',
      'The condition to the left of the arrow implies the proposition to its right.',
    );
  if (relations.includes('∧'))
    return text('所列数学性质同时成立。', 'The displayed mathematical properties hold together.');
  if (relations.includes('∨'))
    return text('所列数学性质至少有一个成立。', 'At least one of the displayed mathematical properties holds.');
  if (relations.includes('≤'))
    return text(
      '在给定条件下，得到以下非严格界。',
      'Under the stated conditions, the following non-strict bound holds.',
    );
  if (expression.includes('↪') || expression.includes('≃'))
    return text(
      '给出所示数学对象之间的映射或等价。',
      'Gives the displayed map or equivalence between mathematical objects.',
    );
  if (relations.includes('≠'))
    return text('在给定条件下，所示两个对象不相等。', 'Under the stated conditions, the two displayed objects differ.');
  if (relations.includes('='))
    return text(
      expression.includes('∑') ? '在给定条件下，所示有限和满足此恒等式。' : '在给定条件下，所示两个表达式相等。',
      expression.includes('∑')
        ? 'Under the stated conditions, the displayed finite sums satisfy this identity.'
        : 'Under the stated conditions, the two displayed expressions are equal.',
    );
  if (relations.includes('<'))
    return text('在给定条件下，得到以下严格界。', 'Under the stated conditions, the following strict bound holds.');
  if (relations.includes('∈'))
    return text('所示对象属于给定集合。', 'The displayed object belongs to the indicated set.');
  if (relations.includes('⊆'))
    return text('所示集合之间具有此包含关系。', 'The displayed sets satisfy this inclusion.');
  return text(
    '在给定条件下，以下数学命题成立。',
    'Under the stated conditions, the following mathematical proposition holds.',
  );
}

/** Derives visible mathematics from the frozen declaration header without inventing missing section variables. */
export function installedLibraryMathematics(
  entry: InstalledLibraryEntry,
  moduleImport: string,
  definition?: InstalledLibraryDefinition,
  sourceContext?: InstalledLibraryDeclarationContext,
): InstalledLibraryMathematics {
  const colon = topLevelColon(entry.type),
    header = colon < 0 ? entry.type : entry.type.slice(0, colon);
  const matching = entry.name === 'TheoremOS.Combinatorics.LooplessMultigraph.Matching';
  const expression =
    definition?.body ??
    definitionBodies[entry.name] ??
    (colon < 0 ? entry.type : entry.type.slice(colon + 1).trim()).replace(/\s+where\s.+$/u, '');
  const conclusion = generalConclusion(entry, expression);
  const documentation = definition?.documentation || sourceContext?.documentation;
  const scopeGroups =
    (sourceContext ?? definition)?.context
      .flatMap(binderGroups)
      .filter(group => group.startsWith('[') || topLevelColon(group.slice(1, -1)) >= 0) ?? [];
  return {
    summary: explanations[entry.name] ?? (documentation ? text(documentation, documentation) : conclusion),
    conditions: matching
      ? [
          {
            label: text('参数 G', 'Input G'),
            expression: 'G : LooplessMultigraph V E',
            meaning: text(
              '顶点类型 V、边类型 E 上的无自环多重图',
              'a loopless multigraph on vertex type V and edge type E',
            ),
          },
        ]
      : binderGroups(header).map(condition),
    conclusion,
    expression,
    scopeConditions: [...new Set(scopeGroups)].map(condition),
    usage: `${moduleImport}\n\n#check ${entry.name}\n#check @${entry.name}`,
    context: text(
      '同时展示源码中所在模块作用域的参数与假设；作用域可能含未使用的变量，#check @ 可查看 Lean 实际隐式参数。',
      'The module context shows variables and assumptions in the source scope, which may include unused variables; #check @ displays Lean’s actual implicit parameters.',
    ),
  };
}
