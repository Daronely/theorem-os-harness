type Declaration = Readonly<{ name: string; module: string }>;
type Entry = {
  names: readonly string[];
  declarations: readonly Declaration[];
  /** A description must contain at least one phrase from each group. */
  chineseDescription?: readonly (readonly string[])[];
};

// Common mathematical names can differ completely from the Lean identifiers. These
// aliases only nominate declarations. Retrieval still resolves them in the pinned corpus.
const entries: readonly Entry[] = [
  {
    names: [
      'Cayley–Hamilton theorem',
      '凯莱–哈密顿定理',
      '哈密顿–凯莱定理',
      'a matrix satisfies its own characteristic polynomial',
    ],
    chineseDescription: [['矩阵', '方阵'], ['特征多项式'], ['满足', '代入', '零化']],
    declarations: [{ name: 'Matrix.aeval_self_charpoly', module: 'Mathlib.LinearAlgebra.Matrix.Charpoly.Basic' }],
  },
  {
    names: ['Fundamental theorem of algebra', '代数基本定理', '代数学基本定理'],
    chineseDescription: [
      ['复多项式', '复系数多项式'],
      ['有根', '存在根', '有零点', '存在零点'],
    ],
    declarations: [
      { name: 'Complex.exists_root', module: 'Mathlib.Analysis.Complex.Polynomial.Basic' },
      { name: 'Complex.isAlgClosed', module: 'Mathlib.Analysis.Complex.Polynomial.Basic' },
    ],
  },
  {
    names: ['Banach fixed-point theorem', 'Banach contraction principle', '巴拿赫不动点定理', '压缩映射原理'],
    chineseDescription: [
      ['压缩映射', '压缩自映射'],
      ['不动点', '固定点'],
    ],
    declarations: [
      { name: 'ContractingWith.exists_fixedPoint', module: 'Mathlib.Topology.MetricSpace.Contracting' },
      { name: 'ContractingWith.fixedPoint_unique', module: 'Mathlib.Topology.MetricSpace.Contracting' },
    ],
  },
  {
    names: ['Hahn–Banach theorem', '哈恩–巴拿赫定理', '哈恩–巴纳赫定理'],
    chineseDescription: [['线性泛函'], ['延拓', '扩张'], ['半范数', '范数不变']],
    declarations: [
      { name: 'exists_extension_norm_eq', module: 'Mathlib.Analysis.Normed.Module.HahnBanach' },
      { name: 'Module.Dual.exists_extension_of_le_seminorm_real', module: 'Mathlib.Analysis.LocallyConvex.HahnBanach' },
    ],
  },
  {
    names: ['Lebesgue dominated convergence theorem', 'dominated convergence theorem', '支配收敛定理', '控制收敛定理'],
    chineseDescription: [['可积函数'], ['控制', '支配'], ['极限', '收敛'], ['积分']],
    declarations: [
      {
        name: 'MeasureTheory.tendsto_integral_of_dominated_convergence',
        module: 'Mathlib.MeasureTheory.Integral.DominatedConvergence',
      },
    ],
  },
  {
    names: [
      'Schröder–Bernstein theorem',
      'Cantor–Schröder–Bernstein theorem',
      '施罗德–伯恩斯坦定理',
      '康托尔–伯恩斯坦定理',
    ],
    chineseDescription: [
      ['双向单射', '互相单射', '相互单射'],
      ['双射', '等势'],
    ],
    declarations: [
      { name: 'Function.Embedding.schroeder_bernstein', module: 'Mathlib.SetTheory.Cardinal.SchroederBernstein' },
    ],
  },
  {
    names: ['Cantor’s theorem on the power set', 'Cantor’s theorem', '康托尔幂集定理', '康托尔定理'],
    chineseDescription: [['幂集'], ['没有满射', '不存在满射', '基数更大', '势更大']],
    declarations: [{ name: 'Function.cantor_surjective', module: 'Mathlib.Logic.Function.Basic' }],
  },
  {
    names: ['Lagrange’s theorem for finite groups', 'Lagrange’s theorem', '拉格朗日定理', '有限群的拉格朗日定理'],
    chineseDescription: [['子群'], ['阶'], ['整除']],
    declarations: [{ name: 'Subgroup.card_subgroup_dvd_card', module: 'Mathlib.GroupTheory.Coset.Card' }],
  },
  {
    names: ['Rank–nullity theorem', '秩–零化度定理', '秩–零度定理', '秩–零化度公式'],
    chineseDescription: [['维数'], ['像空间', '秩'], ['核空间', '零化度', '核的']],
    declarations: [
      { name: 'LinearMap.finrank_range_add_finrank_ker', module: 'Mathlib.LinearAlgebra.FiniteDimensional.Lemmas' },
    ],
  },
  {
    names: ['Fermat’s little theorem', '费马小定理'],
    declarations: [{ name: 'ZMod.pow_card_sub_one_eq_one', module: 'Mathlib.FieldTheory.Finite.Basic' }],
  },
  {
    names: ['Euler’s theorem on modular powers', 'Euler’s totient theorem', '欧拉模幂定理'],
    declarations: [{ name: 'Nat.ModEq.pow_totient', module: 'Mathlib.FieldTheory.Finite.Basic' }],
  },
  {
    names: ['Chinese remainder theorem', '中国剩余定理', '孙子定理'],
    chineseDescription: [['互素', '互质'], ['模数'], ['同余'], ['有解', '存在解']],
    declarations: [
      { name: 'Nat.chineseRemainder', module: 'Mathlib.Data.Nat.ModEq' },
      { name: 'ZMod.chineseRemainder', module: 'Mathlib.Data.ZMod.Basic' },
    ],
  },
  {
    names: [
      'Euclid’s theorem on primes',
      'infinitude of primes',
      '欧几里得无穷素数定理',
      '素数有无穷多个',
      '质数有无限多个',
    ],
    chineseDescription: [
      ['素数', '质数'],
      ['无限', '无穷'],
    ],
    declarations: [
      { name: 'Nat.infinite_setOfPred_prime', module: 'Mathlib.Data.Nat.PrimeFin' },
      { name: 'Nat.exists_infinite_primes', module: 'Mathlib.Data.Nat.Prime.Infinite' },
    ],
  },
  {
    names: ['Wilson’s theorem', '威尔逊定理', '威尔孙定理'],
    declarations: [{ name: 'Nat.prime_iff_fac_equiv_neg_one', module: 'Mathlib.NumberTheory.Wilson' }],
  },
  {
    names: ['Pythagorean theorem', '勾股定理', '毕达哥拉斯定理'],
    chineseDescription: [['直角三角形', '勾股'], ['斜边'], ['平方']],
    declarations: [
      {
        name: 'EuclideanGeometry.dist_sq_eq_dist_sq_add_dist_sq_iff_angle_eq_pi_div_two',
        module: 'Mathlib.Geometry.Euclidean.Angle.Unoriented.RightAngle',
      },
    ],
  },
  {
    names: ['Intermediate value theorem', '介值定理', '中间值定理'],
    declarations: [{ name: 'intermediate_value_Icc', module: 'Mathlib.Topology.Order.IntermediateValue' }],
  },
  {
    names: ['Mean value theorem for derivatives', 'mean value theorem', '拉格朗日中值定理', '微分中值定理'],
    declarations: [{ name: 'exists_deriv_eq_slope', module: 'Mathlib.Analysis.Calculus.Deriv.MeanValue' }],
  },
  {
    names: ['Rolle’s theorem', '罗尔定理', '洛尔定理'],
    declarations: [{ name: 'exists_deriv_eq_zero', module: 'Mathlib.Analysis.Calculus.LocalExtr.Rolle' }],
  },
  {
    names: ['Bolzano–Weierstrass theorem', '博尔扎诺–魏尔斯特拉斯定理', '有界序列的收敛子列定理'],
    chineseDescription: [['有界'], ['序列', '数列'], ['收敛子列', '子列收敛']],
    declarations: [{ name: 'tendsto_subseq_of_bounded', module: 'Mathlib.Topology.MetricSpace.Sequences' }],
  },
  {
    names: [
      'Parseval’s identity',
      'Parseval identity',
      'Parseval’s identity for Fourier series',
      '帕塞瓦尔恒等式',
      '帕塞瓦尔定理',
      '傅里叶级数帕塞瓦尔恒等式',
    ],
    declarations: [
      { name: 'tsum_sq_fourierCoeff', module: 'Mathlib.Analysis.Fourier.AddCircle' },
      { name: 'hasSum_sq_fourierCoeff', module: 'Mathlib.Analysis.Fourier.AddCircle' },
    ],
  },
];

function normalizeName(text: string): string {
  return text
    .normalize('NFKD')
    .toLowerCase()
    .replace(/\p{M}|['’]/gu, '')
    .replace(/[^\p{L}\p{N}]+/gu, ' ')
    .trim()
    .replace(/ (?:theorem|principle|lemma)$/u, '')
    .replace(/(?<=\p{Script=Han}) (?=\p{Script=Han})/gu, '');
}

const indexedNames = new Map(entries.flatMap(entry => entry.names.map(name => [normalizeName(name), entry] as const)));

export function mathlibTheoremAliases(query: string): readonly Declaration[] {
  const normalized = normalizeName(query);
  const exact = indexedNames.get(normalized);
  if (exact) return exact.declarations;
  if (!/\p{Script=Han}/u.test(normalized)) return [];
  return entries
    .filter(entry => entry.chineseDescription?.every(group => group.some(phrase => normalized.includes(phrase))))
    .flatMap(entry => entry.declarations);
}
