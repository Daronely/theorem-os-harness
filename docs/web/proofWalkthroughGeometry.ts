import type { ProofWalkthrough } from './proofWalkthroughTypes';

const t = (zh: string, en: string) => ({ zh, en });

export const geometryProofWalkthroughs: ProofWalkthrough[] = [
  {
    recordId: 'openai_brennan_sharp',
    runId: '885e367e-04a9-49ca-b82f-d7367b12c10b',
    proofSha256: '63bc780a8b0092517aba26c608eb9c58dc1033600a800a35fb1d5693b8c86e4d',
    title: {
      zh: '由 Koebe 映射的两处边界奇性得到端点发散',
      en: 'Obtain endpoint divergence from two boundary singularities of the Koebe map',
    },
    strategy: t(
      '在边界点 $+1$、$-1$ 附近分别比较 Koebe 导数与临界奇性 $|z-a|^{-2}$，证明两个端点面积矩都发散。逆映射的面积换元把 $p$ 次逆导数积分变为 $2-p$ 次导数面积矩，因此得到 $p=4$ 和 $4/3$ 的不可积性。',
      'Compare the Koebe derivative near $+1$ and $-1$ with the critical singularity $|z-a|^{-2}$ to prove divergence of both endpoint moments. Change of area converts the inverse derivative to moment $2-p$ of the original derivative, giving nonintegrability at $p=4$ and $4/3$.',
    ),
    stages: [
      {
        title: t('映射与发散模型', 'Map and divergence model'),
        summary: t(
          '证明 Koebe 映射单叶、归一化且导数不为零；另构造互不相交的边界圆盘，建立临界二次奇性的发散模型。',
          'Prove univalence, normalization and a nonzero derivative for the Koebe map. Separately, disjoint boundary balls establish divergence for the critical quadratic singularity.',
        ),
        stepIds: ['establish-the-koebe-map-and-inverse', 'sum-disjoint-boundary-balls'],
      },
      {
        title: t('两个端点分别发散', 'Divergence at both endpoints'),
        summary: t(
          '$+1$ 附近给出 $M(2/3)=\\infty$，$-1$ 附近给出 $M(-2)=\\infty$；两条比较支线为逆映射的两个指数准备输入。',
          'Comparison near $+1$ gives $M(2/3)=\\infty$, while comparison near $-1$ gives $M(-2)=\\infty$. These separate branches supply the two inverse-map exponents.',
        ),
        stepIds: ['make-the-positive-endpoint-diverge', 'make-the-negative-endpoint-diverge'],
      },
      {
        title: t('换元传递不可积性', 'Transfer nonintegrability by change of variables'),
        summary: t(
          "用 $g'\\circ k=1/k'$ 和面积 Jacobian $|k'|^2$ 得到指数 $2-p$，再代入 $p=4$、$4/3$，汇合全部五项结论。",
          "Combine $g'\\circ k=1/k'$ with the area Jacobian $|k'|^2$ to obtain exponent $2-p$. Substituting $p=4$ and $4/3$ assembles all five conclusions.",
        ),
        stepIds: ['compute-the-inverse-jacobian-weights', 'transfer-divergence-and-assemble-the-endpoints'],
      },
    ],
    goal: {
      zh: "证明 $k(z)=z/(1-z)^2$ 是归一化单叶函数，且 $\\int_D |k'|^{-2}$、$\\int_D |k'|^{2/3}$ 均为无穷；其逆映射 $g$ 在 $k(D)$ 上的 $|g'|^4$、$|g'|^{4/3}$ 也均不可积。",
      en: "Prove that $k(z)=z/(1-z)^2$ is normalized and univalent, that $\\int_D |k'|^{-2}$ and $\\int_D |k'|^{2/3}$ are infinite, and that $|g'|^4$ and $|g'|^{4/3}$ are not integrable on $k(D)$ for its inverse $g$.",
    },
    notation: {
      zh: "$D = \\{z\\in\\mathbb{C} : |z|<1\\}$；$g=\\mathrm{koebeInverse}$ 是 $k$ 在 $D$ 上的逆；面积矩 $M(t)=\\int_D |k'(z)|^t\\,dA$。$\\top$ 表示非负扩展实数积分为无穷。",
      en: "$D = \\{z\\in\\mathbb{C} : |z|<1\\}$; $g=\\mathrm{koebeInverse}$ is the inverse of $k$ on $D$; $M(t)=\\int_D |k'(z)|^t\\,dA$. The value $\\top$ denotes an infinite nonnegative extended-real integral.",
    },
    steps: [
      {
        id: 'establish-the-koebe-map-and-inverse',
        title: { zh: '先证明 Koebe 映射单叶且归一化', en: 'Establish univalence and normalization of the Koebe map' },
        given: {
          zh: '取 $k(z)=z/(1-z)^2$，定义域为开单位圆盘 $D$，因此分母在 $D$ 内不为零。',
          en: 'Take $k(z)=z/(1-z)^2$ on the open unit disk $D$, where its denominator does not vanish.',
        },
        claim: {
          zh: "$k'(z)=(1+z)/(1-z)^3$，且 $k$ 在 $D$ 上单射、$k(0)=0$、$k'(0)=1$；所以 $k$ 是 Schlicht。",
          en: "$k'(z)=(1+z)/(1-z)^3$, $k$ is injective on $D$, $k(0)=0$ and $k'(0)=1$. Thus $k$ is Schlicht.",
        },
        because: {
          zh: '商法则把导数化成上述有理式。若 $k(z)=k(w)$，清分母并因式分解得 $(z-w)(1-zw)=0$。第一因子为零即 $z=w$；第二因子为零则 $|z||w|=1$，与 $|z|,|w|<1$ 矛盾。导数公式也给出 $D$ 内处处可微，代入 $0$ 得两个归一化等式。',
          en: 'The quotient rule gives the displayed derivative. If $k(z)=k(w)$, clearing denominators and factoring yields $(z-w)(1-zw)=0$. The first factor gives $z=w$; the second would give $|z||w|=1$, impossible inside $D$. The derivative formula also gives differentiability throughout $D$, and evaluation at zero supplies the two normalization equations.',
        },
        dependsOn: [],
        derivation: [
          {
            statement: t(
              "$k'(z)=[(1-z)^2+2z(1-z)]/(1-z)^4=(1+z)/(1-z)^3$。",
              "$k'(z)=[(1-z)^2+2z(1-z)]/(1-z)^4=(1+z)/(1-z)^3$.",
            ),
            reason: t(
              '商法则先对分子 $z$ 和分母 $(1-z)^2$ 求导，再约去一个 $1-z$；$D$ 内 $z\\ne 1$，故约分合法。',
              'Apply the quotient rule to $z$ and $(1-z)^2$, then cancel one factor $1-z$, which is nonzero on $D$.',
            ),
          },
          {
            statement: t(
              '$k(z)=k(w) \\Rightarrow z(1-w)^2=w(1-z)^2 \\Rightarrow (z-w)(1-zw)=0$。',
              '$k(z)=k(w)$ implies $z(1-w)^2=w(1-z)^2$ and then $(z-w)(1-zw)=0$.',
            ),
            reason: t(
              '两处分母都非零，可以交叉相乘；展开后一次项抵消，余式恰好分解为这两个因子。',
              'Both denominators are nonzero. Cross-multiply and expand: the first-order terms cancel, leaving these two factors.',
            ),
          },
          {
            statement: t(
              '$|zw|=|z||w|<1$，因此 $1-zw\\ne 0$，只能 $z=w$。',
              'Since $|zw|=|z||w|<1$, one has $1-zw\\ne 0$ and therefore $z=w$.',
            ),
            reason: t(
              '第二因子为零会迫使 $|zw|=1$，与两点都在开单位圆盘内矛盾，得到单射性。',
              'Vanishing of the second factor would force $|zw|=1$, contradicting that both points lie in the open unit disk. This proves injectivity.',
            ),
          },
          {
            statement: t(
              "$k(0)=0$，$k'(0)=1$；并且 $D$ 内 $k'(z)\\ne 0$。",
              "$k(0)=0$ and $k'(0)=1$; also $k'(z)\\ne 0$ throughout $D$.",
            ),
            reason: t(
              '代入导数公式得到归一化；导数为零只可能在 $z=-1$，而该点不在 $D$ 内。这也为后续逆函数求导准备了非零条件。',
              'Substitution gives normalization. The derivative could vanish only at $z=-1$, outside $D$; this supplies the nonvanishing condition for later inverse differentiation.',
            ),
          },
        ],
        next: {
          zh: '接着建立一个可重复使用的边界发散模型，分别应用到边界点 $+1$ 与 $-1$。',
          en: 'Build a reusable boundary-divergence model, to be applied at $+1$ and $-1$.',
        },
        evidence: {
          theorems: ['OAI.Brennan.Sharp.schlicht_hasDerivAt_koebeMap', 'OAI.Brennan.Sharp.koebe_schlicht'],
          taskIds: ['schlicht'],
          deliveryIds: ['019284bf-c95f-400d-996c-6e6f9235a8bb'],
          checkIds: ['check-a0ab44da88d0a9350a69'],
          source: { name: 'Submission.lean', line: 121, endLine: 137 },
        },
      },
      {
        id: 'sum-disjoint-boundary-balls',
        title: {
          zh: '用每个都贡献固定正面积积分的圆盘制造发散',
          en: 'Force divergence with disjoint balls of fixed positive integral contribution',
        },
        given: {
          zh: '固定 $|a|=1$，令 $r_n=2^{-n}$，并取 $B_n=B((1-r_n)a,r_n/4)$。',
          en: 'Fix $|a|=1$, put $r_n=2^{-n}$ and take $B_n=B((1-r_n)a,r_n/4)$.',
        },
        claim: {
          zh: '这些圆盘位于 $D$ 内且互不相交；若非负可测 $F$ 在 $B_n$ 上满足 $F\\ge c(5r_n/4)^{-2}$、$c>0$，则 $\\int_D F=\\infty$。特别地 $\\int_D |z-a|^{-2}=\\infty$。',
          en: 'The balls lie in $D$ and are pairwise disjoint. If a nonnegative measurable $F$ satisfies $F\\ge c(5r_n/4)^{-2}$ on $B_n$ for $c>0$, then $\\int_D F=\\infty$. In particular $\\int_D |z-a|^{-2}=\\infty$.',
        },
        because: {
          zh: '在 $B_n$ 上 $|z|<1-r_n+r_n/4<1$，且 $|z-a|\\le 5r_n/4$。若 $n<m$，则 $r_m\\le r_n/2$，中心距 $r_n-r_m\\ge r_n/2$，大于半径和 $\\le 3r_n/8$，所以圆盘不交。每个圆盘的面积为 $\\pi(r_n/4)^2$，积分至少 $c(5r_n/4)^{-2}\\pi(r_n/4)^2=c\\pi/25$；把无穷多个固定正贡献相加，积分必发散。',
          en: 'On $B_n$, $|z|<1-r_n+r_n/4<1$ and $|z-a|\\le 5r_n/4$. For $n<m$, $r_m\\le r_n/2$, so center distance $r_n-r_m\\ge r_n/2$ exceeds the sum of radii, at most $3r_n/8$. Each ball has area $\\pi(r_n/4)^2$ and integral at least $c(5r_n/4)^{-2}\\pi(r_n/4)^2=c\\pi/25$. Summing infinitely many disjoint, fixed positive contributions forces divergence.',
        },
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$z\\in B_n \\Rightarrow |z|<1-r_n+r_n/4=1-3r_n/4<1$，故 $B_n\\subseteq D$。',
              'If $z\\in B_n$, then $|z|<1-r_n+r_n/4=1-3r_n/4<1$, so $B_n\\subseteq D$.',
            ),
            reason: t(
              '圆心模长为 $1-r_n$，半径为 $r_n/4$，$r_n=2^{-n}\\in(0,1]$；用三角不等式即可。',
              'The center has modulus $1-r_n$, the radius is $r_n/4$, and $r_n=2^{-n}\\in(0,1]$. Apply the triangle inequality.',
            ),
          },
          {
            statement: t(
              '$z\\in B_n \\Rightarrow |z-a|\\le |z-(1-r_n)a|+r_n\\le 5r_n/4$。',
              'For $z\\in B_n$, $|z-a|\\le |z-(1-r_n)a|+r_n\\le 5r_n/4$.',
            ),
            reason: t(
              '圆心距边界点 $a$ 恰好为 $r_n$，所以整个小圆盘都落在以 $a$ 为中心、半径 $5r_n/4$ 的范围内。',
              'The center is exactly $r_n$ from the boundary point $a$, placing the whole small ball within distance $5r_n/4$ of $a$.',
            ),
          },
          {
            statement: t(
              '$n<m \\Rightarrow r_m\\le r_n/2$；中心距 $r_n-r_m\\ge r_n/2>r_n/4+r_m/4$。',
              'If $n<m$, then $r_m\\le r_n/2$, and center distance $r_n-r_m\\ge r_n/2>r_n/4+r_m/4$.',
            ),
            reason: t(
              '半径和至多为 $3r_n/8$，小于中心距，因此任意两个圆盘都不相交。',
              'The sum of radii is at most $3r_n/8$, strictly below the center distance, proving pairwise disjointness.',
            ),
          },
          {
            statement: t(
              '$\\int_{B_n} F\\ge c(5r_n/4)^{-2}\\cdot\\pi(r_n/4)^2=c\\pi/25>0$；故 $\\int_D F\\ge \\sum_n c\\pi/25=\\infty$。',
              '$\\int_{B_n} F\\ge c(5r_n/4)^{-2}\\cdot\\pi(r_n/4)^2=c\\pi/25>0$, hence $\\int_D F\\ge \\sum_n c\\pi/25=\\infty$.',
            ),
            reason: t(
              '半径缩小带来的面积因子 $r_n^2$ 恰被奇性 $r_n^{-2}$ 抵消；可测非负函数在不交集合上的积分可以相加。',
              'The area factor $r_n^2$ exactly cancels the singular factor $r_n^{-2}$. Integrals of a measurable nonnegative function add over disjoint sets.',
            ),
          },
        ],
        next: {
          zh: "在 $a=+1$ 附近把 $|k'|^{2/3}$ 与这个临界 $|z-1|^{-2}$ 模型比较。",
          en: "Near $a=+1$, compare $|k'|^{2/3}$ with the critical model $|z-1|^{-2}$.",
        },
        evidence: {
          theorems: ['OAI.Brennan.Sharp.lintegral_eq_top_of_ball_ge', 'OAI.Brennan.Sharp.lintegral_norm_sub_unit_top'],
          taskIds: ['divergence_model'],
          deliveryIds: ['3d548645-5fec-44b5-89bd-c82fbe9c5be8'],
          checkIds: ['check-a0ab44da88d0a9350a69'],
          source: { name: 'Submission.lean', line: 180, endLine: 201 },
        },
      },
      {
        id: 'make-the-positive-endpoint-diverge',
        title: { zh: '在 +1 处得到 2/3 次面积矩发散', en: 'Obtain divergence of the 2/3 moment at +1' },
        given: {
          zh: "第 1 步给出 $|k'|^{2/3}=|1+z|^{2/3}/|1-z|^2$，第 2 步给出 $\\int_D |z-1|^{-2}=\\infty$。",
          en: "Step 1 gives $|k'|^{2/3}=|1+z|^{2/3}/|1-z|^2$, and Step 2 gives $\\int_D |z-1|^{-2}=\\infty$.",
        },
        claim: { zh: "$M(2/3)=\\int_D |k'|^{2/3}=\\infty$。", en: "$M(2/3)=\\int_D |k'|^{2/3}=\\infty$." },
        because: {
          zh: "在 $U=D\\cap\\{|z-1|\\le 1/2\\}$ 上，反三角不等式给出 $|1+z|\\ge 2-|1-z|\\ge 3/2\\ge 1$，因此 $|k'|^{2/3}\\ge |z-1|^{-2}$。在 $D$ 中 $U$ 以外，模型函数 $|z-1|^{-2}\\le 4$，而 $D$ 面积有限，所以这部分积分有限。总模型积分无穷，故 $U$ 上模型积分无穷；再用逐点比较，$|k'|^{2/3}$ 的圆盘积分也无穷。",
          en: "On $U=D\\cap\\{|z-1|\\le 1/2\\}$, the reverse triangle inequality gives $|1+z|\\ge 2-|1-z|\\ge 3/2\\ge 1$, hence $|k'|^{2/3}\\ge |z-1|^{-2}$. On $D$ outside $U$, the model is at most four and $D$ has finite area, so that part has finite integral. Its total integral is infinite, forcing the integral over $U$ to be infinite. Pointwise comparison then gives the claimed moment divergence.",
        },
        dependsOn: ['establish-the-koebe-map-and-inverse', 'sum-disjoint-boundary-balls'],
        derivation: [
          {
            statement: t(
              '$U=D\\cap\\{|z-1|\\le 1/2\\}$ 上，$|1+z|\\ge 2-|1-z|\\ge 3/2\\ge 1$。',
              'On $U=D\\cap\\{|z-1|\\le 1/2\\}$, $|1+z|\\ge 2-|1-z|\\ge 3/2\\ge 1$.',
            ),
            reason: t(
              '将 $2$ 写成 $(1+z)+(1-z)$，使用反三角不等式，得到导数分子远离零的具体下界。',
              'Write $2=(1+z)+(1-z)$ and use the reverse triangle inequality to bound the derivative numerator away from zero.',
            ),
          },
          {
            statement: t(
              "$|k'(z)|^{2/3}=|1+z|^{2/3}/|1-z|^2\\ge |z-1|^{-2}$，在 $U$ 上成立。",
              "$|k'(z)|^{2/3}=|1+z|^{2/3}/|1-z|^2\\ge |z-1|^{-2}$ on $U$.",
            ),
            reason: t(
              '导数分母的三次幂乘上 $2/3$ 得到临界二次幂；上一行保证分子的 $2/3$ 次幂至少为一。',
              'The cubic denominator raised to $2/3$ gives the critical inverse-square power, while the numerator power is at least one by the preceding bound.',
            ),
          },
          {
            statement: t(
              '$D\\setminus U$ 上 $|z-1|^{-2}\\le 4$，所以 $\\int_{D\\setminus U} |z-1|^{-2}\\le 4\\cdot\\mathrm{area}(D)<\\infty$。',
              'On $D\\setminus U$, $|z-1|^{-2}\\le 4$, so $\\int_{D\\setminus U} |z-1|^{-2}\\le 4\\cdot\\mathrm{area}(D)<\\infty$.',
            ),
            reason: t(
              '模型的圆盘总积分无穷，而远离 $+1$ 的部分积分有限，因此无穷只能来自 $U$。',
              'The model has infinite integral on the disk but finite integral away from $+1$, so its integral on $U$ must be infinite.',
            ),
          },
          {
            statement: t(
              "$M(2/3)\\ge \\int_U |k'|^{2/3}\\ge \\int_U |z-1|^{-2}=\\infty$。",
              "$M(2/3)\\ge \\int_U |k'|^{2/3}\\ge \\int_U |z-1|^{-2}=\\infty$.",
            ),
            reason: t(
              '先限制非负积分到 $U$，再使用已建立的逐点比较，便把模型的发散传给面积矩。',
              'Restrict the nonnegative integral to $U$, then apply the pointwise comparison to transfer the model divergence to the moment.',
            ),
          },
        ],
        next: {
          zh: '另一个指数 $-2$ 对应导数在 $-1$ 的零点，改在 $a=-1$ 的圆盘上取下界。',
          en: 'The exponent $-2$ instead detects the derivative’s zero at $-1$; estimate it on the balls with $a=-1$.',
        },
        evidence: {
          theorems: [
            'OAI.Brennan.Sharp.two_thirds_pointwise_bound_near_one',
            'OAI.Brennan.Sharp.areaMoment_two_thirds_top',
          ],
          taskIds: ['area_two_thirds'],
          deliveryIds: ['6ee1f355-1859-48a7-93f7-6d51edc176e0'],
          checkIds: ['check-a0ab44da88d0a9350a69'],
          source: { name: 'Submission.lean', line: 435, endLine: 456 },
        },
      },
      {
        id: 'make-the-negative-endpoint-diverge',
        title: { zh: '在 −1 处得到 −2 次面积矩发散', en: 'Obtain divergence of the −2 moment at −1' },
        given: {
          zh: "在朝向 $a=-1$ 的 $B_n$ 上有 $|1+z|\\le 5r_n/4$，且 $r_n\\le 1$。导数公式给出 $|k'|^{-2}=|1-z|^6/|1+z|^2$。",
          en: "On $B_n$ directed toward $a=-1$, $|1+z|\\le 5r_n/4$ and $r_n\\le 1$. The derivative formula gives $|k'|^{-2}=|1-z|^6/|1+z|^2$.",
        },
        claim: { zh: "$M(-2)=\\int_D |k'|^{-2}=\\infty$。", en: "$M(-2)=\\int_D |k'|^{-2}=\\infty$." },
        because: {
          zh: "由 $2=|(1-z)+(1+z)|\\le |1-z|+|1+z|$ 及 $|1+z|\\le 5/4$，得到 $|1-z|\\ge 3/4$。因此 $|k'|^{-2}\\ge (3/4)^6(5r_n/4)^{-2}$。第 2 步的发散引理可取固定 $c=(3/4)^6>0$，每个不交圆盘贡献至少 $c\\pi/25$，故负端点面积矩无穷。",
          en: "Since $2=|(1-z)+(1+z)|\\le |1-z|+|1+z|$ and $|1+z|\\le 5/4$, we have $|1-z|\\ge 3/4$. Therefore $|k'|^{-2}\\ge (3/4)^6(5r_n/4)^{-2}$. Apply Step 2 with the fixed positive constant $c=(3/4)^6$: every disjoint ball contributes at least $c\\pi/25$, forcing this moment to be infinite.",
        },
        dependsOn: ['establish-the-koebe-map-and-inverse', 'sum-disjoint-boundary-balls'],
        derivation: [
          {
            statement: t(
              '在朝向 $-1$ 的 $B_n$ 上，$|1+z|\\le 5r_n/4\\le 5/4$，故 $|1-z|\\ge 2-5/4=3/4$。',
              'On the balls directed toward $-1$, $|1+z|\\le 5r_n/4\\le 5/4$, hence $|1-z|\\ge 2-5/4=3/4$.',
            ),
            reason: t(
              '$r_n\\le 1$ 给出统一常数界；$2\\le |1-z|+|1+z|$ 将它转成另一个因子的下界。',
              'Use $r_n\\le 1$ for a uniform bound, then $2\\le |1-z|+|1+z|$ to bound the other factor below.',
            ),
          },
          {
            statement: t(
              "$|k'|^{-2}=|1-z|^6/|1+z|^2\\ge (3/4)^6(5r_n/4)^{-2}$。",
              "$|k'|^{-2}=|1-z|^6/|1+z|^2\\ge (3/4)^6(5r_n/4)^{-2}$.",
            ),
            reason: t(
              '导数公式取负二次幂会交换分子分母；分子用统一正下界，分母用每个圆盘上的上界。',
              'Taking the negative second power of the derivative swaps numerator and denominator. Use the uniform lower bound upstairs and the ball-wise upper bound downstairs.',
            ),
          },
          {
            statement: t(
              '取 $c=(3/4)^6$，则每个 $B_n$ 的积分至少为 $c\\pi/25$；因此 $M(-2)=\\infty$。',
              'With $c=(3/4)^6$, every $B_n$ contributes at least $c\\pi/25$; therefore $M(-2)=\\infty$.',
            ),
            reason: t(
              '$c$ 严格为正且不随 $n$ 改变，完全满足不交圆盘发散模型的假设。',
              'The constant $c$ is strictly positive and independent of $n$, exactly meeting the disjoint-ball divergence criterion.',
            ),
          },
        ],
        next: {
          zh: '两个面积矩都已发散；接下来通过逆导数公式和实 Jacobian 把它们转成逆映射的积分。',
          en: 'With both moments divergent, use the inverse derivative and real Jacobian to transfer them to integrals of the inverse map.',
        },
        evidence: {
          theorems: ['OAI.Brennan.Sharp.neg_two_uniform_bound', 'OAI.Brennan.Sharp.areaMoment_neg_two_top'],
          taskIds: ['area_neg_two'],
          deliveryIds: ['94fab87b-a43e-46c7-8a33-fc29303a7bec'],
          checkIds: ['check-a0ab44da88d0a9350a69'],
          source: { name: 'Submission.lean', line: 507, endLine: 526 },
        },
      },
      {
        id: 'compute-the-inverse-jacobian-weights',
        title: {
          zh: '换元权重把逆映射的 p 次幂变为 2−p 次面积矩',
          en: 'The change-of-variable weight turns the inverse pth power into moment 2−p',
        },
        given: {
          zh: "$k$ 在 $D$ 内单射，且 $k'(z)\\ne 0$，因为 $\\pm 1$ 均不在 $D$ 内。令 $g$ 为它在 $k(D)$ 上的逆。",
          en: "The map $k$ is injective on $D$ and $k'(z)\\ne 0$ because $\\pm 1$ lie outside $D$. Let $g$ be its inverse on $k(D)$.",
        },
        claim: {
          zh: "$g'(k(z))=1/k'(z)$，而 $|\\det D_{\\mathbb{R}} k(z)|=|k'(z)|^2$。因此 Jacobian 乘 $|g'(k(z))|^p$ 等于 $|k'(z)|^{2-p}$。",
          en: "$g'(k(z))=1/k'(z)$, while $|\\det D_{\\mathbb{R}} k(z)|=|k'(z)|^2$. Thus the Jacobian times $|g'(k(z))|^p$ equals $|k'(z)|^{2-p}$.",
        },
        because: {
          zh: "单射性给出 $g(k(z))=z$，局部逆函数求导得到 $g'(k(z))=(1-z)^3/(1+z)$。复数乘法 $k'=u+iv$ 在实平面上的矩阵为 $\\begin{pmatrix}u & -v\\\\ v & u\\end{pmatrix}$，行列式 $u^2+v^2=|k'|^2$。相乘后指数相减：$p=4$ 时为 $2-4=-2$；$p=4/3$ 时为 $2-4/3=2/3$，正好是前两步已发散的面积矩。",
          en: "Injectivity gives $g(k(z))=z$, and the local inverse theorem gives $g'(k(z))=(1-z)^3/(1+z)$. Multiplication by $k'=u+iv$ has real matrix $\\begin{pmatrix}u & -v\\\\ v & u\\end{pmatrix}$, whose determinant is $u^2+v^2=|k'|^2$. Multiplying powers gives exponent $2-p$: $-2$ for $p=4$ and $2/3$ for $p=4/3$, exactly the two divergent moments above.",
        },
        dependsOn: ['establish-the-koebe-map-and-inverse'],
        derivation: [
          {
            statement: t(
              "$g(k(z))=z \\Rightarrow g'(k(z))\\cdot k'(z)=1 \\Rightarrow g'(k(z))=(1-z)^3/(1+z)$。",
              "$g(k(z))=z$ implies $g'(k(z))\\cdot k'(z)=1$, hence $g'(k(z))=(1-z)^3/(1+z)$.",
            ),
            reason: t(
              "单射给出逆函数，$D$ 内 $k'\\ne 0$ 允许使用局部逆函数求导并除以 $k'$。",
              "Injectivity supplies the inverse, and $k'\\ne 0$ on $D$ permits local inverse differentiation and division by $k'$.",
            ),
          },
          {
            statement: t(
              "若 $k'=u+iv$，则 $D_{\\mathbb{R}} k$ 的矩阵为 $\\begin{pmatrix}u & -v\\\\ v & u\\end{pmatrix}$，行列式 $u^2+v^2=|k'|^2$。",
              "If $k'=u+iv$, the matrix of $D_{\\mathbb{R}} k$ is $\\begin{pmatrix}u & -v\\\\ v & u\\end{pmatrix}$, with determinant $u^2+v^2=|k'|^2$.",
            ),
            reason: t(
              '复可微函数的实导数是复数乘法；直接计算这个 $2\\times 2$ 实矩阵的行列式，得到面积换元所需权重。',
              'The real derivative of a complex differentiable map is complex multiplication. Computing this real $2\\times 2$ determinant gives the area-change weight.',
            ),
          },
          {
            statement: t(
              "$|\\det D_{\\mathbb{R}} k|\\cdot |g'\\circ k|^p=|k'|^2\\cdot |k'|^{-p}=|k'|^{2-p}$；$p=4$ 得 $-2$，$p=4/3$ 得 $2/3$。",
              "$|\\det D_{\\mathbb{R}} k|\\cdot |g'\\circ k|^p=|k'|^2\\cdot |k'|^{-p}=|k'|^{2-p}$; $p=4$ gives $-2$, and $p=4/3$ gives $2/3$.",
            ),
            reason: t(
              "$k'$ 的模长为正，实数幂的乘法与逆幂运算合法；这两次代入把逆导数问题准确接到已知发散指数。",
              "Since $|k'|>0$, real-power multiplication and inversion apply. These substitutions match the inverse-derivative problems to the established divergent exponents.",
            ),
          },
        ],
        next: {
          zh: '将这些逐点权重等式放进面积换元公式，证明两个逆导数积分均为无穷。',
          en: 'Insert these pointwise weights into the area change-of-variable formula to obtain two infinite inverse-derivative integrals.',
        },
        evidence: {
          theorems: [
            'OAI.Brennan.Sharp.deriv_koebeInverse',
            'OAI.Brennan.Sharp.inv43_jacobian_weight_mul',
            'OAI.Brennan.Sharp.inv4_jacobian_weight_mul',
          ],
          taskIds: ['inverse_deriv_formula', 'inv_p4_cov', 'inv_p43'],
          deliveryIds: [
            '27c19c66-f31c-4efb-9326-e36498295882',
            'daa8ff25-e9e6-4a06-90a7-d2bfb12fdf49',
            '8afd2b12-8a2d-4377-980f-8845a4a9c210',
          ],
          checkIds: ['check-a0ab44da88d0a9350a69'],
          source: { name: 'Submission.lean', line: 995, endLine: 1008 },
        },
      },
      {
        id: 'transfer-divergence-and-assemble-the-endpoints',
        title: {
          zh: '换元排除可积性，汇合五个结论',
          en: 'Transfer divergence, exclude integrability and assemble the five conclusions',
        },
        given: {
          zh: '$k$ 在可测开集 $D$ 上可微且单射；第 5 步给出两种 Jacobian 权重，第 3、4 步给出相应面积矩无穷。',
          en: 'The map $k$ is differentiable and injective on measurable open $D$. Step 5 gives both Jacobian weights, and Steps 3–4 give the corresponding infinite moments.',
        },
        claim: {
          zh: "$|g'|^4$ 与 $|g'|^{4/3}$ 在 $k(D)$ 上都不可积；结合 Schlicht 与两个面积矩发散，得到 sharp_endpoints。",
          en: "$|g'|^4$ and $|g'|^{4/3}$ are both nonintegrable on $k(D)$. Together with Schlicht and the two moment divergences, this proves sharp_endpoints.",
        },
        because: {
          zh: "实二维面积换元公式给出 $\\int_{k(D)} |g'(w)|^p\\,dA(w)=\\int_D |\\det D_{\\mathbb{R}} k(z)|\\cdot |g'(k(z))|^p\\,dA(z)=M(2-p)$。$p=4$、$4/3$ 时右端分别为 $M(-2)$、$M(2/3)$，均是无穷。若对应函数 IntegrableOn，其非负积分必须有限，与无穷矛盾。最终定理把单叶归一化、两次面积矩发散和两次不可积性组成定义所需的五个合取项。",
          en: "The real two-dimensional change-of-variable formula gives $\\int_{k(D)} |g'(w)|^p\\,dA(w)=\\int_D |\\det D_{\\mathbb{R}} k(z)|\\cdot |g'(k(z))|^p\\,dA(z)=M(2-p)$. For $p=4$ and $4/3$, these are $M(-2)$ and $M(2/3)$, both infinite. IntegrableOn would make the nonnegative integral finite, a contradiction. The final theorem combines normalization and univalence, two infinite moments and two nonintegrability results into the five required conjuncts.",
        },
        dependsOn: [
          'make-the-positive-endpoint-diverge',
          'make-the-negative-endpoint-diverge',
          'compute-the-inverse-jacobian-weights',
        ],
        derivation: [
          {
            statement: t(
              "$\\int_{k(D)} |g'(w)|^p\\,dA(w)=\\int_D |\\det D_{\\mathbb{R}} k(z)|\\cdot |g'(k(z))|^p\\,dA(z)$。",
              "$\\int_{k(D)} |g'(w)|^p\\,dA(w)=\\int_D |\\det D_{\\mathbb{R}} k(z)|\\cdot |g'(k(z))|^p\\,dA(z)$.",
            ),
            reason: t(
              '$k$ 在可测开圆盘内可微且单射，满足实二维非负积分换元公式的条件。',
              'The map is differentiable and injective on the measurable open disk, meeting the real two-dimensional change-of-variable assumptions for nonnegative integrals.',
            ),
          },
          {
            statement: t(
              '$p=4$ 时右端为 $M(-2)=\\infty$；$p=4/3$ 时为 $M(2/3)=\\infty$。',
              'For $p=4$ the right side is $M(-2)=\\infty$; for $p=4/3$ it is $M(2/3)=\\infty$.',
            ),
            reason: t(
              '代入上一步的 Jacobian 权重等式，再分别使用 $-1$ 和 $+1$ 附近的发散结论。',
              'Substitute the Jacobian-weight identity and apply the divergence results at $-1$ and $+1$ respectively.',
            ),
          },
          {
            statement: t(
              "若 $|g'|^p$ 在 $k(D)$ 可积，则其非负积分有限，与上面的无穷值矛盾。",
              "If $|g'|^p$ were integrable on $k(D)$, its nonnegative integral would be finite, contradicting the infinite value above.",
            ),
            reason: t(
              '这一步由积分等式推出的是两种指定幂的不可积性，无须假定它们存在有限的普通积分。',
              'The integral equality proves nonintegrability of the two specified powers without assuming either ordinary integral is finite.',
            ),
          },
          {
            statement: t(
              "$\\mathrm{sharp\\_endpoints}=(\\mathrm{Schlicht}, M(-2)=\\infty, M(2/3)=\\infty, \\neg\\mathrm{Integrable}\\,|g'|^4, \\neg\\mathrm{Integrable}\\,|g'|^{4/3})$。",
              "sharp_endpoints combines Schlicht, $M(-2)=\\infty$, $M(2/3)=\\infty$, nonintegrability of $|g'|^4$, and nonintegrability of $|g'|^{4/3}$.",
            ),
            reason: t(
              '五项结论各由前面的对应支线提供，将它们按原目标的合取顺序组装即可。',
              'The earlier branches provide the five conclusions, which are assembled in the conjunction order required by the target.',
            ),
          },
        ],
        next: {
          zh: '完成 Koebe 映射的端点反例结论：两个给定面积矩发散，逆映射的两个给定幂不可积。',
          en: 'This completes the Koebe endpoint result: the two specified area moments diverge and the two specified inverse-derivative powers are nonintegrable.',
        },
        evidence: {
          theorems: [
            'OAI.Brennan.Sharp.inv_deriv_four_not_integrable',
            'OAI.Brennan.Sharp.inv_deriv_four_thirds_not_integrable',
            'OAI.Brennan.Sharp.sharp_endpoints',
          ],
          taskIds: ['inv_p4', 'inv_p43', 'goal'],
          deliveryIds: ['085ff033-6f63-4009-ac8d-99dabc748a80', 'd33743b4-9767-427e-a7bf-7adca1b0ff79'],
          checkIds: ['check-a0ab44da88d0a9350a69'],
          source: { name: 'Submission.lean', line: 1042, endLine: 1056 },
        },
      },
    ],
  },
  {
    recordId: 'openai_finite_congruence_graph',
    runId: '24910705-72c7-4d57-9d54-d8c3d6cb4e2e',
    proofSha256: '6b32441db35b95aed73a9f7acdb44c57bc0f5c3e1556113478e96f921b022a3f',
    title: {
      zh: '在有限代数的同余格与带颜色图见证之间往返',
      en: 'Pass between finite congruence representations and colored graph witnesses',
    },
    strategy: t(
      '从有限代数出发，用主同余给点对着色，并把生成同余解释成兼容映射的连接链。反过来，把图上全部不增色映射列为一元操作，第五条图公理恢复所有同余，分离公理再把对应提升为序同构。',
      'Starting with a finite algebra, color pairs by principal congruences and describe generated congruences by chains of compatible images. Conversely, use every color-nonincreasing map as a unary operation: the fifth graph axiom recovers all congruences, and separation makes the correspondence an order isomorphism.',
    ),
    stages: [
      {
        title: t('从表示得到颜色图', 'From a representation to a colored graph'),
        summary: t(
          '主同余给出前四条颜色公理，种子的兼容像边所成等价闭包给出第五条，完成“可表示推出图见证”。',
          'Principal congruences give the first four color axioms; the equivalence closure of compatible seed images gives the fifth, proving that a representation yields a graph witness.',
        ),
        stepIds: [
          'read-principal-congruences-as-colors',
          'turn-generated-congruence-into-chains',
          'obtain-the-fifth-color-axiom',
        ],
      },
      {
        title: t('从颜色图构造代数', 'Construct an algebra from the graph'),
        summary: t(
          '取全部不增色自映射为一元基本操作，证明每个颜色阈值关系 $\\rho(a)$ 都是这个有限代数的同余。',
          'Take every color-nonincreasing self-map as a unary basic operation and prove that each threshold relation $\\rho(a)$ is a congruence of the finite algebra.',
        ),
        stepIds: ['construct-the-unary-witness-algebra'],
      },
      {
        title: t('恢复全部同余与格序', 'Recover all congruences and the order'),
        summary: t(
          '由 $\\theta$ 内点对颜色的 join 证明 $\\rho$ 满射，再用分离边证明它反映序，得到同余格的序同构并合并两个方向。',
          'The join of colors of pairs in $\\theta$ proves surjectivity of $\\rho$. Separating edges make $\\rho$ reflect order, yielding the congruence-lattice isomorphism and completing both directions.',
        ),
        stepIds: ['recover-every-congruence-from-its-pair-colors', 'reflect-order-and-combine-directions'],
      },
    ],
    goal: {
      zh: '对有限带底格 $L$，证明它可表示为某个非空有限代数的全部同余组成的格，当且仅当 $L$ 存在满足五条公理的非空有限带颜色图见证。',
      en: 'For a finite lattice $L$ with bottom, prove that $L$ is the full congruence lattice of a nonempty finite algebra exactly when it has a nonempty finite colored graph witness satisfying the five stated axioms.',
    },
    notation: {
      zh: '$\\mathrm{Cg}(x,y)$ 表示包含 $(x,y)$ 的最小同余；$c(x,y)\\in L$ 是边色；admissible 指 $c(fx,fy)\\le c(x,y)$。Marked 边是种子边经 admissible 映射的像，Connected 是这些边的等价闭包。PolyCompatible 在此定义为保持每一个同余的一元映射。',
      en: '$\\mathrm{Cg}(x,y)$ is the least congruence containing $(x,y)$; $c(x,y)\\in L$ is an edge color. An admissible $f$ satisfies $c(fx,fy)\\le c(x,y)$. Marked edges are admissible images of seeds, and Connected is their equivalence closure. Here PolyCompatible means a unary map preserving every congruence.',
    },
    steps: [
      {
        id: 'read-principal-congruences-as-colors',
        title: { zh: '用主同余给有限代数的点对着色', en: 'Color pairs of a finite algebra by principal congruences' },
        given: {
          zh: '先设有非空有限代数 $A$ 与序同构 $e:L\\simeq_o \\mathrm{Con}(A)$。定义 $c(x,y)=e^{-1}(\\mathrm{Cg}(x,y))$。',
          en: 'Suppose a nonempty finite algebra $A$ has an order isomorphism $e:L\\simeq_o \\mathrm{Con}(A)$. Set $c(x,y)=e^{-1}(\\mathrm{Cg}(x,y))$.',
        },
        claim: {
          zh: '这个颜色满足对称、零色当且仅当两点相等、三角 join 界，以及区分 $a\\nleq b$ 的边色见证。',
          en: 'These colors satisfy symmetry, color zero exactly on the diagonal, the triangle join bound, and separation of any $a\\nleq b$ by an edge color.',
        },
        because: {
          zh: '$\\mathrm{Cg}(x,y)$ 是所有包含 $(x,y)$ 的同余之交，故 $\\mathrm{Cg}(x,y)\\le \\theta$ 当且仅当 $x\\mathrel{\\theta} y$。交换 $x,y$ 不改变这个交，底同余是相等关系。包含 $(x,z)$、$(z,y)$ 的 join 由传递性包含 $(x,y)$，给出三角界。若 $a\\nleq b$，则 $e(a)$ 中存在 $e(b)$ 不含的点对；它的主同余在 $e(a)$ 以下却不在 $e(b)$ 以下。经 $e^{-1}$ 拉回即得四条颜色性质。',
          en: '$\\mathrm{Cg}(x,y)$ intersects all congruences containing $(x,y)$, so $\\mathrm{Cg}(x,y)\\le \\theta$ iff $x\\mathrel{\\theta} y$. Swapping the pair preserves this intersection, and the bottom congruence is equality. The join containing $(x,z)$ and $(z,y)$ contains $(x,y)$ by transitivity. If $a\\nleq b$, some pair belongs to $e(a)$ but not $e(b)$; its principal congruence lies below $e(a)$ but not $e(b)$. Applying $e^{-1}$ gives the four color properties.',
        },
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$\\mathrm{Cg}(x,y)\\le \\theta \\iff x\\mathrel{\\theta} y$；定义 $c(x,y)=e^{-1}(\\mathrm{Cg}(x,y))$。',
              '$\\mathrm{Cg}(x,y)\\le \\theta$ iff $x\\mathrel{\\theta} y$; define $c(x,y)=e^{-1}(\\mathrm{Cg}(x,y))$.',
            ),
            reason: t(
              '主同余是所有包含该点对的同余之交；它包含自己的生成点对，并且小于每个包含它的同余。',
              'The principal congruence intersects all congruences containing the pair. It contains its generating pair and lies below every congruence containing that pair.',
            ),
          },
          {
            statement: t(
              '$\\mathrm{Cg}(x,y)=\\mathrm{Cg}(y,x)$，且 $\\mathrm{Cg}(x,y)=\\bot \\iff x=y$。',
              '$\\mathrm{Cg}(x,y)=\\mathrm{Cg}(y,x)$, and $\\mathrm{Cg}(x,y)=\\bot$ iff $x=y$.',
            ),
            reason: t(
              '每个同余都是对称关系，所以交换生成点对不改变最小同余；底同余恰是相等关系。',
              'Every congruence is symmetric, so swapping the generating pair leaves the least congruence unchanged. The bottom congruence is equality.',
            ),
          },
          {
            statement: t(
              '$\\mathrm{Cg}(x,y)\\le \\mathrm{Cg}(x,z)\\lor \\mathrm{Cg}(z,y)$，因此 $c(x,y)\\le c(x,z)\\lor c(z,y)$。',
              '$\\mathrm{Cg}(x,y)\\le \\mathrm{Cg}(x,z)\\lor \\mathrm{Cg}(z,y)$, hence $c(x,y)\\le c(x,z)\\lor c(z,y)$.',
            ),
            reason: t(
              '右边同余同时包含 $x\\sim z$ 和 $z\\sim y$，传递性给出 $x\\sim y$；再用主同余最小性及序同构保持 join。',
              'The congruence on the right contains $x\\sim z$ and $z\\sim y$, hence $x\\sim y$ by transitivity. Use the least-congruence property and preservation of joins by the order isomorphism.',
            ),
          },
          {
            statement: t(
              '$a\\nleq b \\Rightarrow e(a)\\nleq e(b) \\Rightarrow$ 存在 $(x,y)\\in e(a)\\setminus e(b)$，故 $c(x,y)\\le a$ 且 $c(x,y)\\nleq b$。',
              'If $a\\nleq b$, then $e(a)\\nleq e(b)$, so some $(x,y)$ lies in $e(a)$ but not $e(b)$, giving $c(x,y)\\le a$ and $c(x,y)\\nleq b$.',
            ),
            reason: t(
              '同余的序是关系包含；不包含便有具体点对见证，再由第一行的等价把成员关系转回颜色的序界。',
              'Congruence order is relation inclusion. Failed inclusion supplies a pair, and the first equivalence converts membership into the color-order bounds.',
            ),
          },
        ],
        next: {
          zh: '第五条要求颜色的 join 界产生一条连接链；先构造能实现生成同余的链关系。',
          en: 'The fifth axiom must turn a join bound into a connecting chain; construct a chain relation that captures generated congruences.',
        },
        evidence: {
          theorems: [
            'OAI.FiniteCongruence.principal_rel_iff',
            'OAI.FiniteCongruence.Principal_le_iff',
            'OAI.FiniteCongruence.principal_bot_iff',
            'OAI.FiniteCongruence.principal_isGraphWitness',
          ],
          taskIds: ['principal_def', 'principal_rel_iff', 'principal_bot_iff', 'principal_isGraphWitness'],
          deliveryIds: ['05d4dd1c-ddaa-4d48-bbb3-0c7f0b403e68', '0f2ec26c-53da-4cfb-b620-72cbe64fc9d1'],
          checkIds: ['check-f5280639624cff185d94'],
          source: { name: 'Submission.lean', line: 59, endLine: 80 },
        },
      },
      {
        id: 'turn-generated-congruence-into-chains',
        title: {
          zh: '证明种子的兼容像边所成等价闭包本身是同余',
          en: 'Show that the equivalence closure of compatible seed images is a congruence',
        },
        given: {
          zh: '给定有限种子集 $S$，把每条种子经保持所有同余的一元映射 $f$ 的像收集为 $\\mathrm{TranslateRel}$。',
          en: 'For a finite seed set $S$, $\\mathrm{TranslateRel}$ consists of images of its pairs under unary maps $f$ preserving every congruence.',
        },
        claim: {
          zh: '若每个包含 $S$ 的同余都包含 $(x,y)$，则 $x,y$ 在 $\\mathrm{TranslateRel}$ 的等价闭包中相连。',
          en: 'If every congruence containing $S$ contains $(x,y)$, then the equivalence closure of $\\mathrm{TranslateRel}$ connects $x$ to $y$.',
        },
        because: {
          zh: '恒等映射使种子边进入 $\\mathrm{TranslateRel}$，映射复合使其对兼容一元映射封闭，等价闭包也继承这种封闭。对任意原代数操作，固定其他输入只改变一个坐标得到兼容一元映射；依次替换有限个坐标，再用传递性，就证明这个等价闭包对原操作兼容。因此它本身是包含 $S$ 的同余，可直接代入给定的“每个同余”条件。',
          en: 'Identity places seeds in $\\mathrm{TranslateRel}$; composition makes it closed under compatible unary maps, and its equivalence closure retains that closure. For any basic operation, fixing all but one input gives a compatible unary map. Replace the finitely many coordinates one at a time and use transitivity: the closure respects every operation. It is therefore itself a congruence containing $S$, so the assumed universal condition applies to it.',
        },
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '令 $R=\\mathrm{EqvGen}(\\mathrm{TranslateRel}(S))$；恒等映射把 $S$ 放入 $R$，兼容映射的复合使 $R$ 在这些映射下封闭。',
              'Let $R=\\mathrm{EqvGen}(\\mathrm{TranslateRel}(S))$. Identity places $S$ in $R$, and composition of compatible maps makes $R$ closed under those maps.',
            ),
            reason: t(
              '$\\mathrm{TranslateRel}$ 的边是 $f(u),f(v)$，其中 $(u,v)\\in S$；再作用 $g$ 后只需把映射替换为 $g\\circ f$。等价闭包的自反、对称、传递步骤也保留这一性质。',
              'An edge has endpoints $f(u),f(v)$ for $(u,v)\\in S$. Applying $g$ replaces $f$ by $g\\circ f$; reflexive, symmetric and transitive closure steps retain the same property.',
            ),
          },
          {
            statement: t(
              '对任意基本操作 $\\omega$，固定其余输入所得 $f_i(t)=\\omega(z_0,\\dots,z_{i-1},t,z_{i+1},\\dots)$ 保持全部同余。',
              'For any basic operation $\\omega$, each map $f_i(t)=\\omega(z_0,\\dots,z_{i-1},t,z_{i+1},\\dots)$ preserves every congruence.',
            ),
            reason: t(
              '两个输入列表只有第 $i$ 项相关，其余项与自身相关；将这些关系交给同余的操作兼容性即可。',
              'The two input lists are related in coordinate $i$, with identical entries elsewhere. Congruence compatibility with the operation gives the result.',
            ),
          },
          {
            statement: t(
              '若各坐标 $u_i\\mathrel{R} v_i$，按 $i$ 逐一替换得到 $\\omega(u)\\mathrel{R} \\omega(v)$。',
              'If $u_i\\mathrel{R} v_i$ in every coordinate, replace coordinates one at a time to obtain $\\omega(u)\\mathrel{R} \\omega(v)$.',
            ),
            reason: t(
              '每次替换使用上一行的兼容一元映射；有限多个替换由 $R$ 的传递性拼接，所以 $R$ 本身也是同余。',
              'Each replacement uses a compatible unary map from the preceding line. Transitivity joins the finitely many replacements, proving that $R$ is a congruence.',
            ),
          },
          {
            statement: t(
              '将 $\\theta=R$ 代入“每个包含 $S$ 的同余都包含 $(x,y)$”的假设，得到 $x\\mathrel{R} y$。',
              'Apply the hypothesis to $\\theta=R$ to obtain $x\\mathrel{R} y$.',
            ),
            reason: t(
              '第一行已使 $R$ 包含所有种子，上一行已证明它是同余，因此它正是这个全称假设允许代入的对象。',
              'The first line places every seed in $R$ and the preceding line makes $R$ a congruence, so it is a valid instance of the universal assumption.',
            ),
          },
        ],
        next: {
          zh: '把颜色的 join 上界转成“所有包含种子的同余都包含目标点对”，再应用这个链引理。',
          en: 'Convert the color join bound into the universal congruence condition and apply this chain lemma.',
        },
        evidence: {
          theorems: [
            'OAI.FiniteCongruence.coord_map_polyCompatible',
            'OAI.FiniteCongruence.eqvGenTranslate_compatible',
            'OAI.FiniteCongruence.poly_generated_eqvGen',
          ],
          taskIds: ['polyCompatible_def', 'polyCompatible_sanity', 'poly_generated_eqvGen'],
          deliveryIds: ['98d82b3f-448e-434c-810a-e07e8e0b9fae'],
          checkIds: ['check-f5280639624cff185d94'],
          source: { name: 'Submission.lean', line: 236, endLine: 250 },
        },
      },
      {
        id: 'obtain-the-fifth-color-axiom',
        title: { zh: '从种子颜色的上界得到 Marked 连接链', en: 'Obtain a Marked chain from the seed-color join bound' },
        given: {
          zh: '设 $S$ 是非空有限种子集，$T=\\bigvee_{(u,v)\\in S} c(u,v)$，且 $c(x,y)\\le T$；颜色仍由主同余经 $e^{-1}$ 定义。',
          en: 'Let $S$ be a nonempty finite seed set, $T=\\bigvee_{(u,v)\\in S} c(u,v)$, and assume $c(x,y)\\le T$, using the principal-congruence colors.',
        },
        claim: {
          zh: '$x,y$ 满足 $\\mathrm{Connected}\\,c\\,S$；五条图公理因而全部成立，表示可推出图见证。',
          en: '$\\mathrm{Connected}\\,c\\,S$ holds for $x,y$. All five graph axioms follow, giving a graph witness from a representation.',
        },
        because: {
          zh: '任意包含 $S$ 的同余 $\\theta$ 都满足 $\\mathrm{Cg}(u,v)\\le \\theta$，故 $T\\le e^{-1}\\theta$。由 $c(x,y)\\le T$ 得 $\\mathrm{Cg}(x,y)\\le \\theta$，即 $x\\mathrel{\\theta} y$。第 2 步给出 $\\mathrm{TranslateRel}$ 链。对其中每个 $f$，保持所有同余意味着 $(fx,fy)\\in \\mathrm{Cg}(x,y)$，所以 $\\mathrm{Cg}(fx,fy)\\le \\mathrm{Cg}(x,y)$；经 $e^{-1}$ 即证明 $f$ admissible。因此每条 $\\mathrm{TranslateRel}$ 边也是 Marked 边，整条等价闭包链转成 Connected。',
          en: 'Every congruence $\\theta$ containing $S$ has $\\mathrm{Cg}(u,v)\\le \\theta$ for each seed, hence $T\\le e^{-1}\\theta$. The assumed bound gives $\\mathrm{Cg}(x,y)\\le \\theta$, or $x\\mathrel{\\theta} y$. Step 2 supplies a $\\mathrm{TranslateRel}$ chain. For each map $f$ in that chain, preservation of $\\mathrm{Cg}(x,y)$ gives $\\mathrm{Cg}(fx,fy)\\le \\mathrm{Cg}(x,y)$; applying $e^{-1}$ proves $f$ admissible. Each $\\mathrm{TranslateRel}$ edge is therefore Marked, so the whole equivalence-closure chain is Connected.',
        },
        dependsOn: ['read-principal-congruences-as-colors', 'turn-generated-congruence-into-chains'],
        derivation: [
          {
            statement: t(
              '对非空有限 $S$，设 $T=\\bigvee_{(u,v)\\in S} c(u,v)$。若 $\\theta$ 包含 $S$，则每项 $c(u,v)\\le e^{-1}\\theta$，故 $T\\le e^{-1}\\theta$。',
              'For nonempty finite $S$, put $T=\\bigvee_{(u,v)\\in S} c(u,v)$. If $\\theta$ contains $S$, every $c(u,v)\\le e^{-1}\\theta$, hence $T\\le e^{-1}\\theta$.',
            ),
            reason: t(
              '种子在 $\\theta$ 内等价于它的主同余在 $\\theta$ 以下；有限 join 也仍低于这个共同上界。',
              'A seed belongs to $\\theta$ exactly when its principal congruence is below $\\theta$. The finite join is therefore below this common upper bound.',
            ),
          },
          {
            statement: t(
              '$c(x,y)\\le T\\le e^{-1}\\theta \\Rightarrow \\mathrm{Cg}(x,y)\\le \\theta \\Rightarrow x\\mathrel{\\theta} y$。',
              '$c(x,y)\\le T\\le e^{-1}\\theta$ implies $\\mathrm{Cg}(x,y)\\le \\theta$ and then $x\\mathrel{\\theta} y$.',
            ),
            reason: t(
              '这对每个包含 $S$ 的同余 $\\theta$ 都成立，因而满足上一大步产生 $\\mathrm{TranslateRel}$ 链的条件。',
              'This holds for every congruence $\\theta$ containing $S$, meeting the previous step’s condition for a $\\mathrm{TranslateRel}$ chain.',
            ),
          },
          {
            statement: t(
              '若 $f$ 保持全部同余，则 $\\mathrm{Cg}(fu,fv)\\le \\mathrm{Cg}(u,v)$，因此 $c(fu,fv)\\le c(u,v)$。',
              'If $f$ preserves all congruences, $\\mathrm{Cg}(fu,fv)\\le \\mathrm{Cg}(u,v)$, hence $c(fu,fv)\\le c(u,v)$.',
            ),
            reason: t(
              '将 $f$ 的保持性用于 $\\mathrm{Cg}(u,v)$ 中自己的生成点对；所得像点对仍在该同余内，主同余最小性给出所需界。',
              'Apply preservation by $f$ to the generating pair in $\\mathrm{Cg}(u,v)$. Its image pair remains in that congruence, and minimality of the new principal congruence gives the bound.',
            ),
          },
          {
            statement: t(
              '每条 $\\mathrm{TranslateRel}$ 边都是 admissible 像种子边，故整条链也是 $\\mathrm{Connected}\\,c\\,S$。',
              'Every $\\mathrm{TranslateRel}$ edge is an admissible image of a seed, so the entire chain is $\\mathrm{Connected}\\,c\\,S$.',
            ),
            reason: t(
              '上一行正是 admissible 的定义；逐条保留等价闭包的四种构造，就把链变成第五图公理要求的 Marked 连接。',
              'The preceding inequality is exactly admissibility. Preserving each equivalence-closure constructor converts the chain into the Marked connection required by the fifth axiom.',
            ),
          },
        ],
        next: {
          zh: '转向反方向：从任意满足五条公理的颜色图构造有限代数及其同余。',
          en: 'For the reverse direction, construct a finite algebra and its congruences from any witness satisfying the five axioms.',
        },
        evidence: {
          theorems: ['OAI.FiniteCongruence.principal_isGraphWitness', 'OAI.FiniteCongruence.representable_witness'],
          taskIds: ['principal_isGraphWitness', 'representable_witness'],
          deliveryIds: ['4f18a3a4-50f4-4874-8a6d-a06343e7c349', '40755c1d-eb04-45d8-9fe4-4b29c05e9a4a'],
          checkIds: ['check-f5280639624cff185d94'],
          source: { name: 'Submission.lean', line: 475, endLine: 496 },
        },
      },
      {
        id: 'construct-the-unary-witness-algebra',
        title: {
          zh: '把所有不增色映射列为一元基本操作',
          en: 'Use every color-nonincreasing map as a unary basic operation',
        },
        given: {
          zh: '现有有限非空顶点集 $\\mathrm{Fin}\\,n$ 及图见证 $c$。以全部 admissible 自映射作为代数基本操作；有限顶点集使这些操作的数量也有限。',
          en: 'Start with a witness $c$ on nonempty $\\mathrm{Fin}\\,n$. Take all admissible self-maps as basic unary operations; there are finitely many because the vertex set is finite.',
        },
        claim: {
          zh: '对每个 $a\\in L$，关系 $\\rho(a)(x,y)\\iff c(x,y)\\le a$ 是这个有限代数的同余。',
          en: 'For each $a\\in L$, the relation $\\rho(a)(x,y)$ iff $c(x,y)\\le a$ is a congruence of this finite algebra.',
        },
        because: {
          zh: '对角颜色为 $\\bot$，所以自反；颜色对称给出关系对称。若 $c(x,y)\\le a$、$c(y,z)\\le a$，则三角公理给出 $c(x,z)\\le c(x,y)\\lor c(y,z)\\le a$，故传递。任一基本操作 $f$ 都不增色，所以 $c(fx,fy)\\le c(x,y)\\le a$，保证与所有操作兼容。',
          en: 'Diagonal color $\\bot$ gives reflexivity, and color symmetry gives symmetry. If $c(x,y)\\le a$ and $c(y,z)\\le a$, the triangle axiom gives $c(x,z)\\le c(x,y)\\lor c(y,z)\\le a$, establishing transitivity. Each basic operation $f$ is admissible, so $c(fx,fy)\\le c(x,y)\\le a$; hence the relation respects every operation.',
        },
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '基本操作取 $\\{f:\\mathrm{Fin}\\,n\\to\\mathrm{Fin}\\,n \\mid \\forall x,y,\\, c(fx,fy)\\le c(x,y)\\}$ 中的全部映射，每个操作元数为 $1$。',
              'Take every $f:\\mathrm{Fin}\\,n\\to\\mathrm{Fin}\\,n$ satisfying $c(fx,fy)\\le c(x,y)$ as a unary basic operation.',
            ),
            reason: t(
              '$\\mathrm{Fin}\\,n$ 的自映射只有 $n^n$ 个，因此这个子集有限，可以逐个编号成为所需有限代数的操作表。',
              'There are only $n^n$ self-maps of $\\mathrm{Fin}\\,n$, so this subset is finite and can be enumerated as the operation table of a finite algebra.',
            ),
          },
          {
            statement: t(
              '定义 $\\rho(a)(x,y) \\iff c(x,y)\\le a$；由零色、对称和三角界得到自反、对称、传递。',
              'Define $\\rho(a)(x,y)$ iff $c(x,y)\\le a$. Zero color, symmetry and the triangle bound give reflexivity, symmetry and transitivity.',
            ),
            reason: t(
              '传递性具体为 $c(x,z)\\le c(x,y)\\lor c(y,z)\\le a$；因此每个 $\\rho(a)$ 先是等价关系。',
              'Transitivity reads $c(x,z)\\le c(x,y)\\lor c(y,z)\\le a$, making each $\\rho(a)$ an equivalence relation.',
            ),
          },
          {
            statement: t(
              '$x\\mathrel{\\rho(a)} y \\Rightarrow c(fx,fy)\\le c(x,y)\\le a \\Rightarrow fx\\mathrel{\\rho(a)} fy$。',
              'If $x\\mathrel{\\rho(a)} y$, then $c(fx,fy)\\le c(x,y)\\le a$, so $fx\\mathrel{\\rho(a)} fy$.',
            ),
            reason: t(
              '每个基本操作按定义不增色，故该等价关系与全部基本操作兼容，确实成为一个同余。',
              'Every basic operation is color-nonincreasing by construction, so the equivalence relation respects all basic operations and is a congruence.',
            ),
          },
        ],
        next: {
          zh: '要得到全部同余组成的格，还需证明任意同余 $\\theta$ 都能写成某个 $\\rho(a)$。',
          en: 'To represent the full congruence lattice, show that every congruence $\\theta$ equals some $\\rho(a)$.',
        },
        evidence: {
          theorems: ['OAI.FiniteCongruence.witnessAlgebra', 'OAI.FiniteCongruence.witnessRho'],
          taskIds: ['witness_representable'],
          deliveryIds: ['8c7d4186-55b3-4eca-a71b-513139ca896a'],
          checkIds: ['check-f5280639624cff185d94'],
          source: { name: 'Submission.lean', line: 264, endLine: 285 },
        },
      },
      {
        id: 'recover-every-congruence-from-its-pair-colors',
        title: { zh: '取 θ 内全部点对的颜色 join，恢复 θ', en: 'Recover θ from the join of colors of all its pairs' },
        given: {
          zh: '任取所构造代数的同余 $\\theta$，令 $S = \\{(x,y) : x\\mathrel{\\theta} y\\}$，$a=\\bigvee_{(x,y)\\in S} c(x,y)$。$n>0$ 保证 $S$ 含一个对角点对，因而非空。',
          en: 'For a congruence $\\theta$ of the constructed algebra, take $S = \\{(x,y) : x\\mathrel{\\theta} y\\}$ and $a=\\bigvee_{(x,y)\\in S} c(x,y)$. Since $n>0$, $S$ contains a diagonal pair and is nonempty.',
        },
        claim: {
          zh: '$x\\mathrel{\\theta} y$ 当且仅当 $c(x,y)\\le a$，所以 $\\theta=\\rho(a)$，映射 $\\rho$ 是满射。',
          en: '$x\\mathrel{\\theta} y$ iff $c(x,y)\\le a$. Thus $\\theta=\\rho(a)$, and $\\rho$ is surjective.',
        },
        because: {
          zh: '若 $x\\mathrel{\\theta} y$，它的颜色是有限 join 的一项，当然 $\\le a$。反之 $c(x,y)\\le a$ 时，第五图公理给出由 $S$ 产生的 Marked 连接链。$\\theta$ 包含所有种子；每条 Marked 边由 admissible 映射得到，而这些映射全是基本操作，故 $\\theta$ 仍包含其像。$\\theta$ 的自反、对称、传递性又沿等价闭包传播，最终得到 $x\\mathrel{\\theta} y$。',
          en: 'If $x\\mathrel{\\theta} y$, its color is one term of the finite join and is at most $a$. Conversely, $c(x,y)\\le a$ invokes the fifth graph axiom to give a Marked chain generated by $S$. The congruence contains every seed and its admissible images, since all such maps are basic operations. Reflexivity, symmetry and transitivity propagate membership through the equivalence closure, yielding $x\\mathrel{\\theta} y$.',
        },
        dependsOn: ['construct-the-unary-witness-algebra'],
        derivation: [
          {
            statement: t(
              '$S = \\{(u,v) : u\\mathrel{\\theta} v\\}$，$a=\\bigvee_{(u,v)\\in S} c(u,v)$；$n>0$ 使 $(x,x)\\in S$，故 $S$ 非空。',
              'Let $S = \\{(u,v) : u\\mathrel{\\theta} v\\}$ and $a=\\bigvee_{(u,v)\\in S} c(u,v)$. Since $n>0$, a diagonal pair $(x,x)$ belongs to $S$, so $S$ is nonempty.',
            ),
            reason: t(
              '顶点集有限使 $S$ 可用有限 join；$\\theta$ 自反且存在顶点，保证可以使用只针对非空种子的第五图公理。',
              'Finiteness permits the finite join. Reflexivity of $\\theta$ and existence of a vertex supply the nonempty-seed hypothesis required by the fifth axiom.',
            ),
          },
          {
            statement: t(
              '$x\\mathrel{\\theta} y \\Rightarrow (x,y)\\in S \\Rightarrow c(x,y)\\le a$，即 $\\theta\\le \\rho(a)$。',
              'If $x\\mathrel{\\theta} y$, then $(x,y)\\in S$ and $c(x,y)\\le a$; thus $\\theta\\le \\rho(a)$.',
            ),
            reason: t(
              '任一有限 join 的项都在该 join 以下，所以 $\\theta$ 中的每个点对都落入 $\\rho(a)$。',
              'Every term lies below its finite join, so every pair in $\\theta$ belongs to $\\rho(a)$.',
            ),
          },
          {
            statement: t(
              '反之 $c(x,y)\\le a \\Rightarrow \\mathrm{Connected}\\,c\\,S\\,x\\,y$；每条 Marked 边仍在 $\\theta$ 内。',
              'Conversely $c(x,y)\\le a$ gives $\\mathrm{Connected}\\,c\\,S\\,x\\,y$, and every Marked edge remains in $\\theta$.',
            ),
            reason: t(
              '种子按定义属于 $\\theta$；admissible 映射全被列为基本操作，同余兼容性保证种子的每个允许像仍属于 $\\theta$。',
              'The seeds belong to $\\theta$ by definition, and every admissible map was included as a basic operation. Congruence compatibility therefore preserves each allowed seed image.',
            ),
          },
          {
            statement: t(
              '$\\theta$ 的自反、对称、传递性沿整条连接传播，得 $x\\mathrel{\\theta} y$；所以 $\\theta=\\rho(a)$。',
              'Reflexivity, symmetry and transitivity of $\\theta$ propagate along the connection, yielding $x\\mathrel{\\theta} y$; hence $\\theta=\\rho(a)$.',
            ),
            reason: t(
              '两侧包含逐点相等，因此任意同余都由某个 $a$ 产生，$\\rho$ 是到全部同余的满射。',
              'The two inclusions give equality pointwise. Every congruence is therefore produced by some $a$, proving surjectivity of $\\rho$ onto all congruences.',
            ),
          },
        ],
        next: {
          zh: '满射排除了遗漏同余；最后用颜色分离公理证明 $\\rho$ 还准确反映 $L$ 的序。',
          en: 'Surjectivity accounts for every congruence; use color separation to show that $\\rho$ also reflects the order on $L$.',
        },
        evidence: {
          theorems: ['OAI.FiniteCongruence.mem_iff_rho_thetaSeeds', 'OAI.FiniteCongruence.witnessRho_surjective'],
          taskIds: ['witness_representable'],
          deliveryIds: ['8c7d4186-55b3-4eca-a71b-513139ca896a'],
          checkIds: ['check-f5280639624cff185d94'],
          source: { name: 'Submission.lean', line: 352, endLine: 373 },
        },
      },
      {
        id: 'reflect-order-and-combine-directions',
        title: {
          zh: '用分离边得到序同构，并合并两方向',
          en: 'Use separating edges to obtain an order isomorphism and the equivalence',
        },
        given: {
          zh: '每个 $\\rho(a)$ 是同余，且 $\\rho$ 已满射。图的分离公理说 $a\\nleq b$ 时存在 $c(x,y)\\le a$ 但 $c(x,y)\\nleq b$ 的边。',
          en: 'Each $\\rho(a)$ is a congruence and $\\rho$ is surjective. The separation axiom supplies $c(x,y)\\le a$ but $c(x,y)\\nleq b$ whenever $a\\nleq b$.',
        },
        claim: {
          zh: '$\\rho(a)\\le \\rho(b)$ 当且仅当 $a\\le b$，故 $\\rho$ 是 $L$ 与全部同余格的序同构；最终得到 $\\mathrm{Representable}\\,L\\leftrightarrow\\mathrm{HasGraphWitness}\\,L$。',
          en: '$\\rho(a)\\le \\rho(b)$ iff $a\\le b$. Thus $\\rho$ is an order isomorphism onto the full congruence lattice, proving $\\mathrm{Representable}\\,L\\leftrightarrow\\mathrm{HasGraphWitness}\\,L$.',
        },
        because: {
          zh: '$a\\le b$ 时，由 $c(x,y)\\le a\\le b$ 立即得到关系包含。若 $\\rho(a)\\le \\rho(b)$ 但 $a\\nleq b$，分离边在 $\\rho(a)$ 内却不在 $\\rho(b)$ 内，矛盾。因此 $\\rho$ 是保序嵌入，再与第 5 步的满射合成序同构，给出图见证到表示的方向。第 1–3 步已证明反向，将二者装入 iff 即是 graph_criterion。',
          en: 'If $a\\le b$, then $c(x,y)\\le a\\le b$ gives relation inclusion. If $\\rho(a)\\le \\rho(b)$ but $a\\nleq b$, a separating edge belongs to $\\rho(a)$ and not $\\rho(b)$, a contradiction. Hence $\\rho$ is an order embedding; Step 5 makes it an order isomorphism, giving a representation from the witness. Steps 1–3 gave the other direction, and the two implications form graph_criterion.',
        },
        dependsOn: ['obtain-the-fifth-color-axiom', 'recover-every-congruence-from-its-pair-colors'],
        derivation: [
          {
            statement: t(
              '$a\\le b \\Rightarrow [c(x,y)\\le a \\Rightarrow c(x,y)\\le b] \\Rightarrow \\rho(a)\\le \\rho(b)$。',
              'If $a\\le b$, then $c(x,y)\\le a$ implies $c(x,y)\\le b$, so $\\rho(a)\\le \\rho(b)$.',
            ),
            reason: t(
              '同余上的序就是点对关系的包含，因此只需逐点使用序的传递性。',
              'Congruence order is inclusion of pair relations, so transitivity of the lattice order proves monotonicity pointwise.',
            ),
          },
          {
            statement: t(
              '若 $\\rho(a)\\le \\rho(b)$ 但 $a\\nleq b$，分离公理给出 $c(x,y)\\le a$、$c(x,y)\\nleq b$，与关系包含矛盾。',
              'If $\\rho(a)\\le \\rho(b)$ but $a\\nleq b$, separation supplies $c(x,y)\\le a$ and $c(x,y)\\nleq b$, contradicting relation inclusion.',
            ),
            reason: t(
              '该点对在 $\\rho(a)$ 内却不在 $\\rho(b)$ 内，所以 $\\rho$ 也反映序，并因此单射。',
              'That pair belongs to $\\rho(a)$ but not $\\rho(b)$, so $\\rho$ reflects order and is consequently injective.',
            ),
          },
          {
            statement: t(
              '$\\rho$ 是满射序嵌入，故 $L\\simeq_o \\mathrm{Con}(A_c)$；与主同余着色方向合并，得到 $\\mathrm{Representable}\\,L\\leftrightarrow\\mathrm{HasGraphWitness}\\,L$。',
              'The map $\\rho$ is a surjective order embedding, hence $L\\simeq_o \\mathrm{Con}(A_c)$. Combine this with the principal-color construction to obtain $\\mathrm{Representable}\\,L\\leftrightarrow\\mathrm{HasGraphWitness}\\,L$.',
            ),
            reason: t(
              '恢复任意同余的步骤提供满射，当前步骤提供序反映；另一方向由前面已完成的五条颜色公理给出。',
              'Recovery of arbitrary congruences supplies surjectivity, and this step supplies order reflection. The five color axioms proved in the other branch give the reverse implication.',
            ),
          },
        ],
        next: {
          zh: '完成这个有限格的表示判别：存在表示与存在指定颜色图见证彼此等价。',
          en: 'This completes the criterion equating finite congruence representability with existence of the specified graph witness.',
        },
        evidence: {
          theorems: [
            'OAI.FiniteCongruence.witnessOrderIso',
            'OAI.FiniteCongruence.witness_representable',
            'OAI.FiniteCongruence.graph_criterion_from_directions',
            'OAI.FiniteCongruence.graph_criterion',
          ],
          taskIds: ['witness_representable', 'graph_criterion_from_directions', 'graph_criterion'],
          deliveryIds: ['838735b5-6cc5-42d8-8a05-521869f363d3', 'ac83e39c-d2e6-4025-9f9e-6e3bbb483252'],
          checkIds: ['check-f5280639624cff185d94'],
          source: { name: 'Submission.lean', line: 377, endLine: 397 },
        },
      },
    ],
  },
  {
    recordId: 'openai_plane_coloring',
    runId: '58e5a793-5940-4b38-aa6a-2a71ae0cac3f',
    proofSha256: '3e842122e50547b602873e71db599cc6782414fec9c60a08c664d43586341d12',
    title: {
      zh: '用三角格点的模 7 颜色覆盖整个平面',
      en: 'Extend a seven-color triangular lattice to the whole plane',
    },
    strategy: t(
      '先用整数二次型证明不同同色格点足够远，再证明每个平面点距某格点不超过 $r=\\sqrt{3}/4$，并继承该格点的颜色。若单位距离两点同色，共享中心会使两点太近，不同中心又会违背同色格点的分离下界。',
      'Use an integer quadratic form to separate distinct lattice centers of one color. Cover every plane point within $r=\\sqrt{3}/4$ of a center and inherit its color; equal centers would make two unit-distance points too close, while distinct centers would violate the same-color separation bound.',
    ),
    stages: [
      {
        title: t('分离同色格点', 'Separate same-color centers'),
        summary: t(
          '把距离写为 $(9/16)Q$，把同色写为模 $7$ 整除；正的 $7$ 倍数给出不同同色中心距大于 $1+2r$。',
          'Express squared distance as $(9/16)Q$ and equal colors as divisibility by seven. A positive multiple of seven makes distinct same-color centers farther apart than $1+2r$.',
        ),
        stepIds: ['encode-distance-and-color', 'separate-equal-color-centers'],
      },
      {
        title: t('覆盖并着色全平面', 'Cover and color the plane'),
        summary: t(
          '在斜坐标的四个整数角中找到距离不超过 $r$ 的中心，再固定选择并继承其模 $7$ 颜色，同时保留距离证据。',
          'Find a center within $r$ among four integer corners in oblique coordinates, then choose one and inherit its color while retaining the distance bound.',
        ),
        stepIds: ['cover-with-four-corner-candidates', 'transfer-a-chosen-center-color'],
      },
      {
        title: t('排除单位距离同色', 'Exclude equal colors at unit distance'),
        summary: t(
          '中心相同时用 $2r<1$，中心不同时用分离下界与三角不等式；两种情形都矛盾，因此得到七色着色。',
          'For a shared center use $2r<1$; for distinct centers use their separation and the triangle inequality. Both cases contradict unit distance and give a seven-coloring.',
        ),
        stepIds: ['exclude-a-shared-center', 'exclude-distinct-centers-and-finish'],
      },
    ],
    goal: {
      zh: '构造平面到 $\\mathrm{Fin}\\,7$ 的着色，使任意距离恰为 $1$ 的两点颜色不同。',
      en: 'Construct a coloring of the plane by $\\mathrm{Fin}\\,7$ such that points at distance exactly one have different colors.',
    },
    notation: {
      zh: '$P(a,b)=(3a/4+3b/8,3\\sqrt{3}b/8)$，其中 $a,b$ 为整数；$Q(p,q)=p^2+pq+q^2$；覆盖半径 $r=3/(4\\sqrt{3})=\\sqrt{3}/4$。格点颜色取 $a-2b$ 模 $7$。',
      en: 'For integers $a,b$, set $P(a,b)=(3a/4+3b/8,3\\sqrt{3}b/8)$, $Q(p,q)=p^2+pq+q^2$ and $r=3/(4\\sqrt{3})=\\sqrt{3}/4$. A lattice point has color $a-2b$ modulo seven.',
    },
    steps: [
      {
        id: 'encode-distance-and-color',
        title: {
          zh: '把格点距离与同色条件写成整数公式',
          en: 'Express lattice distances and equal colors arithmetically',
        },
        given: {
          zh: '用两个整数坐标定义三角格点 $P(a,b)$，并取颜色 $(a-2b)\\bmod 7$。',
          en: 'Define triangular lattice points $P(a,b)$ and assign the residue $(a-2b)\\bmod 7$.',
        },
        claim: {
          zh: '若 $p=a-c$、$q=b-d$，则两格点距离的平方为 $(9/16)Q(p,q)$；两格点同色当且仅当 $7$ 整除 $p-2q$。',
          en: 'For $p=a-c$ and $q=b-d$, the squared distance is $(9/16)Q(p,q)$; the colors agree exactly when seven divides $p-2q$.',
        },
        because: {
          zh: '坐标差为 $(3p/4+3q/8,3\\sqrt{3}q/8)$。平方相加得 $9p^2/16+9pq/16+(9+27)q^2/64=(9/16)Q(p,q)$。模 $7$ 的两个剩余类相等，等价于它们的差 $p-2q$ 是 $7$ 的倍数。',
          en: 'The coordinate difference is $(3p/4+3q/8,3\\sqrt{3}q/8)$. Summing its squared coordinates gives $9p^2/16+9pq/16+36q^2/64=(9/16)Q(p,q)$. Equality of residues means that their difference $p-2q$ is a multiple of seven.',
        },
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '设 $p=a-c$、$q=b-d$，则 $P(a,b)-P(c,d)=(3p/4+3q/8,\\, 3\\sqrt{3}q/8)$。',
              'Put $p=a-c$ and $q=b-d$. Then $P(a,b)-P(c,d)=(3p/4+3q/8,\\, 3\\sqrt{3}q/8)$.',
            ),
            reason: t(
              '两个格点的坐标公式逐项相减，把四个整数变量化成一个整数差向量。',
              'Subtract the coordinate formulas to reduce four integer variables to one integer difference vector.',
            ),
          },
          {
            statement: t(
              '$\\mathrm{dist}^2=(3p/4+3q/8)^2+(3\\sqrt{3}q/8)^2=(9/16)(p^2+pq+q^2)$。',
              '$\\mathrm{dist}^2=(3p/4+3q/8)^2+(3\\sqrt{3}q/8)^2=(9/16)(p^2+pq+q^2)$.',
            ),
            reason: t(
              '展开平方，$q^2$ 的系数为 $9/64+27/64=9/16$，交叉项为 $9pq/16$。',
              'Expand the squares: the $q^2$ coefficient is $9/64+27/64=9/16$ and the cross term is $9pq/16$.',
            ),
          },
          {
            statement: t(
              '$\\mathrm{colorOf}(a,b)=\\mathrm{colorOf}(c,d) \\iff 7\\mid[(a-2b)-(c-2d)] \\iff 7\\mid(p-2q)$。',
              '$\\mathrm{colorOf}(a,b)=\\mathrm{colorOf}(c,d)$ iff $7$ divides $(a-2b)-(c-2d)$, equivalently $p-2q$.',
            ),
            reason: t(
              '颜色是模 $7$ 的剩余类；两个剩余类相等，恰好要求它们的整数差为 $7$ 的倍数。',
              'Colors are residue classes modulo seven, whose equality is equivalent to divisibility of the integer difference by seven.',
            ),
          },
        ],
        next: {
          zh: '把同色的整除条件代入 $Q$，得到不同同色格点之间的距离下界。',
          en: 'Substitute the divisibility condition into $Q$ to bound the distance between distinct points of one color.',
        },
        evidence: {
          theorems: ['OAI.Problem160.colorOf_sanity', 'OAI.Problem160.triPoint_sanity', 'OAI.Problem160.lattice_norm'],
          taskIds: ['triPoint_def', 'colorOf_def', 'colorOf_sanity', 'triPoint_sanity', 'lattice_norm'],
          deliveryIds: ['eff8c260-1864-4591-92c3-6a8785d25058'],
          checkIds: ['check-186cf3d786ab8ebb8f82'],
          source: { name: 'Submission.lean', line: 15, endLine: 32 },
        },
      },
      {
        id: 'separate-equal-color-centers',
        title: { zh: '不同同色格点的距离大于 1+2r', en: 'Distinct centers of one color are farther apart than 1+2r' },
        given: {
          zh: '两个格点同色且坐标对不同，所以 $(p,q)\\ne(0,0)$，并有 $p-2q=7k$。',
          en: 'The points have one color and different coordinate pairs, so $(p,q)\\ne(0,0)$ and $p-2q=7k$.',
        },
        claim: {
          zh: '$Q(p,q)\\ge 7$，因此格点距离的平方至少为 $63/16$，距离严格大于 $1+2r$。',
          en: '$Q(p,q)\\ge 7$, so the squared distance is at least $63/16$ and the distance is strictly greater than $1+2r$.',
        },
        because: {
          zh: '由 $p=2q+7k$，展开得 $Q=7(q^2+5qk+7k^2)$。又有 $4Q=(2p+q)^2+3q^2$；非零整数对使 $Q>0$。因此 $Q$ 是正的 $7$ 倍数，至少为 $7$。距离公式给出 $d^2\\ge 63/16$；$r^2=3/16$ 且 $(1+2r)^2<63/16$，取非负平方根便得 $d>1+2r$。',
          en: 'Substitution of $p=2q+7k$ gives $Q=7(q^2+5qk+7k^2)$. Also $4Q=(2p+q)^2+3q^2>0$ for a nonzero pair. Thus $Q$ is a positive multiple of seven and is at least seven. The distance formula gives $d^2\\ge 63/16$. Since $r^2=3/16$ and $(1+2r)^2<63/16$, nonnegative square roots give $d>1+2r$.',
        },
        dependsOn: ['encode-distance-and-color'],
        derivation: [
          {
            statement: t(
              '$p-2q=7k \\Rightarrow p=2q+7k \\Rightarrow Q(p,q)=7(q^2+5qk+7k^2)$。',
              '$p-2q=7k$ implies $p=2q+7k$ and $Q(p,q)=7(q^2+5qk+7k^2)$.',
            ),
            reason: t(
              '把整除条件给出的整数 $k$ 代入 $Q=p^2+pq+q^2$，再展开并提出因子 $7$。',
              'Substitute the integer $k$ from divisibility into $Q=p^2+pq+q^2$, expand, and factor out seven.',
            ),
          },
          {
            statement: t(
              '$4Q=(2p+q)^2+3q^2>0$；$Q$ 是正整数且为 $7$ 的倍数，所以 $Q\\ge 7$。',
              '$4Q=(2p+q)^2+3q^2>0$. Since $Q$ is a positive integer divisible by seven, $Q\\ge 7$.',
            ),
            reason: t(
              '若右端为零，则 $q=0$、$p=0$，与中心坐标对不同矛盾；正的 $7$ 倍数最小为 $7$。',
              'If the right side vanished, both $q$ and $p$ would be zero, contradicting distinct coordinate pairs. The least positive multiple of seven is seven.',
            ),
          },
          {
            statement: t(
              '$\\mathrm{dist}(P(a,b),P(c,d))^2=(9/16)Q\\ge 63/16$。',
              '$\\mathrm{dist}(P(a,b),P(c,d))^2=(9/16)Q\\ge 63/16$.',
            ),
            reason: t(
              '将整数下界送入格点距离公式，乘上正系数 $9/16$，不等号方向不变。',
              'Insert the integer lower bound into the distance formula and multiply by positive $9/16$.',
            ),
          },
          {
            statement: t(
              '$r^2=3/16$、$r<1/2 \\Rightarrow (1+2r)^2=7/4+4r<15/4<63/16\\le\\mathrm{dist}^2$。',
              '$r^2=3/16$ and $r<1/2$ give $(1+2r)^2=7/4+4r<15/4<63/16\\le\\mathrm{dist}^2$.',
            ),
            reason: t(
              '这里 $r=\\sqrt{3}/4$ 为非负实数，$r<1/2$ 由 $3<4$ 得到；两边距离非负，比较平方即可推出 $\\mathrm{dist}>1+2r$。',
              'Here $r=\\sqrt{3}/4\\ge 0$, and $r<1/2$ follows from $3<4$. Both distances are nonnegative, so comparison of squares yields $\\mathrm{dist}>1+2r$.',
            ),
          },
        ],
        next: {
          zh: '为了给任意平面点着色，还需证明每一点距某个格点不超过 $r$。',
          en: 'To color arbitrary points, prove that every point lies within $r$ of a lattice center.',
        },
        evidence: {
          theorems: ['OAI.Problem160.sameColor_norm', 'OAI.Problem160.sameColor_dist_large'],
          taskIds: ['sameColor_norm', 'sameColor_dist_large'],
          deliveryIds: ['43a8be56-4f75-43ae-96f0-e0a40a252dcd'],
          checkIds: ['check-186cf3d786ab8ebb8f82'],
          source: { name: 'Submission.lean', line: 60, endLine: 81 },
        },
      },
      {
        id: 'cover-with-four-corner-candidates',
        figure: 'four-corner-cover',
        title: { zh: '在斜坐标的四个整数角中找覆盖格点', en: 'Find a covering center among four integer corners' },
        given: {
          zh: '任取 $x=(X,Y)$，反解斜坐标 $\\alpha=4X/3-4Y/(3\\sqrt{3})$、$\\beta=8Y/(3\\sqrt{3})$，取小数部分 $p,q\\in[0,1)$。',
          en: 'For $x=(X,Y)$, invert the lattice coordinates: $\\alpha=4X/3-4Y/(3\\sqrt{3})$, $\\beta=8Y/(3\\sqrt{3})$. Their fractional parts $p,q$ lie in $[0,1)$.',
        },
        claim: {
          zh: '在 $(\\lfloor\\alpha\\rfloor,\\lfloor\\beta\\rfloor)$ 的四个相邻整数角中，存在 $(m,n)$ 使 $\\mathrm{dist}(x,P(m,n))\\le r$。',
          en: 'One of the four integer corners adjacent to $(\\lfloor\\alpha\\rfloor,\\lfloor\\beta\\rfloor)$ satisfies $\\mathrm{dist}(x,P(m,n))\\le r$.',
        },
        because: {
          zh: '四个候选误差为 $(p,q)$、$(p-1,q)$、$(p,q-1)$、$(p-1,q-1)$。$Q$ 是凸函数：$00$ 区域的四个顶点上最大值为 $1/3$，$11$ 区域用反射归回 $00$；其余点按 $p$、$q$ 大小分到 $10$ 或 $01$，前者由五个顶点估计，后者交换坐标。四个区域覆盖整个小数部分方格，各自都有 $Q\\le 1/3$。最后代入 $\\mathrm{dist}^2=(9/16)Q\\le 3/16=r^2$，得到距离不超过 $r$。',
          en: 'The candidate errors are $(p,q)$, $(p-1,q)$, $(p,q-1)$ and $(p-1,q-1)$. The form $Q$ is convex: its four vertex values in region $00$ are at most $1/3$, and reflection reduces region $11$ to $00$. The remaining points split by the order of $p$ and $q$ into region $10$, bounded using five vertices, and region $01$, obtained by swapping coordinates. These regions cover the fractional-coordinate square and each gives $Q\\le 1/3$. Finally $\\mathrm{dist}^2=(9/16)Q\\le 3/16=r^2$ yields distance at most $r$.',
        },
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$\\alpha=4X/3-4Y/(3\\sqrt{3})$、$\\beta=8Y/(3\\sqrt{3}) \\Rightarrow X=3\\alpha/4+3\\beta/8$、$Y=3\\sqrt{3}\\beta/8$。',
              '$\\alpha=4X/3-4Y/(3\\sqrt{3})$ and $\\beta=8Y/(3\\sqrt{3})$ give $X=3\\alpha/4+3\\beta/8$ and $Y=3\\sqrt{3}\\beta/8$.',
            ),
            reason: t(
              '直接代回两个线性式，得到任意平面点的实斜坐标，而不是先假设该点属于格点。',
              'Substitution verifies these two linear equations, giving real oblique coordinates for any plane point without assuming it is a lattice point.',
            ),
          },
          {
            statement: t(
              '令 $p=\\alpha-\\lfloor\\alpha\\rfloor$、$q=\\beta-\\lfloor\\beta\\rfloor\\in[0,1)$；四角误差为 $(p,q)$、$(p-1,q)$、$(p,q-1)$、$(p-1,q-1)$。',
              'Let $p=\\alpha-\\lfloor\\alpha\\rfloor$ and $q=\\beta-\\lfloor\\beta\\rfloor$ lie in $[0,1)$. The four corner errors are $(p,q)$, $(p-1,q)$, $(p,q-1)$, $(p-1,q-1)$.',
            ),
            reason: t(
              '分别选择每个坐标的下整数或上整数，便把找任意整数中心的问题缩成四个具体候选。',
              'Choose either floor or floor plus one in each coordinate, reducing the search for an integer center to four explicit candidates.',
            ),
          },
          {
            statement: t(
              '$Q(u,v)=u^2+uv+v^2=(u+v/2)^2+3v^2/4$，因此 $Q$ 是凸函数，$Q(p-1,q)$ 也凸。',
              '$Q(u,v)=u^2+uv+v^2=(u+v/2)^2+3v^2/4$, so $Q$ is convex, as is $Q(p-1,q)$.',
            ),
            reason: t(
              '平方是凸函数，线性式的平方与非负加权和仍凸。多边形内任一点都是顶点的凸组合，所以函数值不超过顶点值的最大值；下面用这个事实读出 $1/3$ 的具体来源。',
              'Squares of linear forms and their nonnegative sums are convex. Every point of a polygon is a convex combination of its vertices, so its value is bounded by the largest vertex value. This explains the numerical bound $1/3$ below.',
            ),
          },
          {
            statement: t(
              '$00$ 区域为 $p,q\\ge 0$、$2p+q\\le 1$、$p+2q\\le 1$；顶点依次是 $(0,0)$、$(1/2,0)$、$(1/3,1/3)$、$(0,1/2)$，$Q$ 值依次为 $0$、$1/4$、$1/3$、$1/4$。',
              'Region $00$ is $p,q\\ge 0$, $2p+q\\le 1$, $p+2q\\le 1$. Its successive vertices are $(0,0)$, $(1/2,0)$, $(1/3,1/3)$, $(0,1/2)$, with $Q$ values $0, 1/4, 1/3, 1/4$.',
            ),
            reason: t(
              '把相邻边界联立得到四个顶点，再逐一代入 $Q$。凸性使整个区域都有 $Q(p,q)\\le 1/3$；这就是 corner00 使用的不等式。',
              'Intersect adjacent boundary lines to find the four vertices and substitute them into $Q$. Convexity gives $Q(p,q)\\le 1/3$ throughout the region, the inequality used in corner00.',
            ),
          },
          {
            statement: t(
              '在 $00$ 区域选角 $(0,0)$；若 $2p+q\\ge 2$ 且 $p+2q\\ge 2$，则选角 $(1,1)$，并有 $Q(p-1,q-1)\\le 1/3$。',
              'Choose corner $(0,0)$ in region $00$. If $2p+q\\ge 2$ and $p+2q\\ge 2$, choose $(1,1)$, with $Q(p-1,q-1)\\le 1/3$.',
            ),
            reason: t(
              '第二种情形令 $u=1-p$、$v=1-q$，则 $u,v\\ge 0$、$2u+v\\le 1$、$u+2v\\le 1$，落入 $00$ 区域。又 $Q(p-1,q-1)=Q(u,v)$，所以 corner11 由同一个 $1/3$ 上界得到。',
              'In the second case set $u=1-p$, $v=1-q$. Then $u,v\\ge 0$, $2u+v\\le 1$ and $u+2v\\le 1$, putting them in region $00$. Since $Q(p-1,q-1)=Q(u,v)$, the same bound proves corner11.',
            ),
          },
          {
            statement: t(
              '排除 $00$、$11$ 后，$q\\le p$ 时有 $1\\le 2p+q$、$p+2q\\le 2$，选角 $(1,0)$；$p\\le q$ 时选角 $(0,1)$。',
              'Outside regions $00$ and $11$, $q\\le p$ gives $1\\le 2p+q$ and $p+2q\\le 2$, selecting $(1,0)$; when $p\\le q$ select $(0,1)$.',
            ),
            reason: t(
              '$q\\le p$ 使 $2p+q\\ge p+2q$：排除 $00$ 迫使较大者大于 $1$，排除 $11$ 迫使较小者小于 $2$。交换 $p$、$q$ 得到另一支；全序比较保证剩下的点都进入其中一支。',
              'When $q\\le p$, $2p+q\\ge p+2q$. Excluding $00$ forces the larger expression above one, and excluding $11$ forces the smaller below two. Swap $p$ and $q$ for the other branch; their total order covers every remaining point.',
            ),
          },
          {
            statement: t(
              '$10$ 区域为 $q\\ge 0$、$p\\le 1$、$q\\le p$、$2p+q\\ge 1$、$p+2q\\le 2$；其顶点是 $(1/2,0)$、$(1,0)$、$(1,1/2)$、$(2/3,2/3)$、$(1/3,1/3)$。',
              'Region $10$ is $q\\ge 0$, $p\\le 1$, $q\\le p$, $2p+q\\ge 1$, $p+2q\\le 2$. Its vertices are $(1/2,0)$, $(1,0)$, $(1,1/2)$, $(2/3,2/3)$, $(1/3,1/3)$.',
            ),
            reason: t(
              '这五条线性界恰是 corner10 的假设；相邻边界相交得到所列五边形。它包含前一行 $q\\le p$ 分支的全部点，因此还需在这个区域上估计对应误差。',
              'These five linear bounds are precisely the assumptions of corner10. Adjacent boundary intersections give the listed pentagon, containing the entire $q\\le p$ branch from the preceding line.',
            ),
          },
          {
            statement: t(
              '在上述五个顶点，$Q(p-1,q)$ 依次为 $1/4$、$0$、$1/4$、$1/3$、$1/3$；故整个 $10$ 区域都有 $Q(p-1,q)\\le 1/3$。',
              'At these five vertices, $Q(p-1,q)$ has values $1/4, 0, 1/4, 1/3, 1/3$. Thus $Q(p-1,q)\\le 1/3$ throughout region $10$.',
            ),
            reason: t(
              '逐点代入平移后的二次型，再用其凸性将顶点界传到整个五边形。这给出了选择右下角 $(1,0)$ 时的覆盖估计。',
              'Evaluate the translated quadratic form at each vertex and use convexity to extend their bound to the whole pentagon. This gives the covering estimate for corner $(1,0)$.',
            ),
          },
          {
            statement: t(
              '$01$ 分支交换 $p$、$q$ 后落入 $10$ 区域，且 $Q(p,q-1)=Q(q-1,p)\\le 1/3$。',
              'Swapping $p$ and $q$ maps branch $01$ into region $10$, and $Q(p,q-1)=Q(q-1,p)\\le 1/3$.',
            ),
            reason: t(
              '$Q$ 对两个变量对称；交换后的五条假设就是 corner01 调用 corner10 时的条件。因此左上角 $(0,1)$ 也已覆盖，并与 $00$、$11$、$10$ 一起穷尽整个方格。',
              'The form $Q$ is symmetric in its two variables. The swapped five hypotheses are exactly those used when corner01 invokes corner10. This covers corner $(0,1)$ and, together with $00$, $11$ and $10$, exhausts the square.',
            ),
          },
          {
            statement: t(
              '对选中的整数角 $(m,n)$，$\\mathrm{dist}(x,P(m,n))^2=(9/16)Q(\\alpha-m,\\beta-n)\\le 3/16=r^2$。',
              'For the selected integer corner $(m,n)$, $\\mathrm{dist}(x,P(m,n))^2=(9/16)Q(\\alpha-m,\\beta-n)\\le 3/16=r^2$.',
            ),
            reason: t(
              '使用实斜坐标的距离公式与已选角的 $Q$ 界，再由距离和 $r$ 均非负取平方根，得到 $\\mathrm{dist}\\le r$。',
              'Use the distance formula in real oblique coordinates and the chosen corner bound. Since distance and $r$ are nonnegative, take square roots to obtain $\\mathrm{dist}\\le r$.',
            ),
          },
        ],
        next: {
          zh: '对每个平面点固定这样一个覆盖格点，并把格点颜色赋给它。',
          en: 'Choose such a covering center for each point and transfer its color.',
        },
        evidence: {
          theorems: [
            'OAI.Problem160.planeEis_corner00',
            'OAI.Problem160.planeEis_corner10',
            'OAI.Problem160.planeEis_corner01',
            'OAI.Problem160.planeEis_corner11',
            'OAI.Problem160.planeEis_corners',
            'OAI.Problem160.covering',
          ],
          taskIds: ['covering'],
          deliveryIds: ['f26f1ed8-7f0f-462c-a1af-fcffd7d3a30a'],
          checkIds: ['check-186cf3d786ab8ebb8f82'],
          source: { name: 'Submission.lean', line: 138, endLine: 196 },
        },
      },
      {
        id: 'transfer-a-chosen-center-color',
        title: { zh: '定义全平面着色并保留覆盖证据', en: 'Define the plane coloring together with its covering bound' },
        given: {
          zh: 'covering 已为每个点 $x$ 提供整数 $a,b$，满足 $\\mathrm{dist}(x,P(a,b))\\le r$。',
          en: 'covering supplies integers $a,b$ with $\\mathrm{dist}(x,P(a,b))\\le r$ for every $x$.',
        },
        claim: {
          zh: '$\\mathrm{triColor}(x)$ 取所选格点的颜色。每个 $x$ 都同时具有距中心不超过 $r$、颜色等于中心颜色这两条性质；并且 $r<1/2$。',
          en: '$\\mathrm{triColor}(x)$ is its chosen center’s color. Every point is within $r$ of a center of its color, and $r<1/2$.',
        },
        because: {
          zh: 'triColor 用 Classical.choose 固定 covering 的两个整数见证；Classical.choose_spec 原样保留距离不等式，因此 triColor_sanity 可以把中心、距离、同色一起取出。另由 $3^2<(2\\sqrt{3})^2=12$ 且两边为正，得到 $3<2\\sqrt{3}$，即 $r<1/2$。',
          en: 'triColor uses Classical.choose for the two integer witnesses. Classical.choose_spec retains their distance bound, so triColor_sanity returns the center, bound and color equality together. Finally $3^2<(2\\sqrt{3})^2=12$ implies $3<2\\sqrt{3}$, giving $r<1/2$.',
        },
        dependsOn: ['cover-with-four-corner-candidates'],
        derivation: [
          {
            statement: t(
              '为每个 $x$ 固定覆盖见证 $a_x,b_x$，记 $C_x=P(a_x,b_x)$；则 $\\mathrm{dist}(x,C_x)\\le r$。',
              'For each $x$ fix covering witnesses $a_x,b_x$ and put $C_x=P(a_x,b_x)$, with $\\mathrm{dist}(x,C_x)\\le r$.',
            ),
            reason: t(
              'Classical.choose 选取整数见证，choose_spec 同时保留距离界；定义着色后仍能取回这条证据。',
              'Classical.choose selects the integer witnesses, while choose_spec retains the distance bound so it remains available after defining the coloring.',
            ),
          },
          {
            statement: t(
              '$\\mathrm{triColor}(x)=\\mathrm{colorOf}(a_x,b_x)\\in\\mathrm{Fin}\\,7$。',
              '$\\mathrm{triColor}(x)=\\mathrm{colorOf}(a_x,b_x)\\in\\mathrm{Fin}\\,7$.',
            ),
            reason: t(
              '颜色直接取所选中心的模 $7$ 颜色；因此每个点都能拿出一个与自己同色、距离不超过 $r$ 的中心。',
              'Assign the modulo-seven color of the chosen center. Every point thus has a center of the same color within distance $r$.',
            ),
          },
          {
            statement: t(
              '$r^2=3/16<1/4=(1/2)^2$，且 $r\\ge 0$，所以 $2r<1$。',
              '$r^2=3/16<1/4=(1/2)^2$ and $r\\ge 0$, so $2r<1$.',
            ),
            reason: t(
              '这个严格不等式将用于排除同一中心覆盖两个单位距离点；它与前面较大的同色中心间隔分别控制两种情况。',
              'This strict inequality excludes two unit-distance points sharing a center. Together with the larger equal-color center separation, it controls the two cases separately.',
            ),
          },
        ],
        next: {
          zh: '反设两个单位距离点同色；先排除它们选中了同一个格点的情形。',
          en: 'Assume two points at distance one have one color; first exclude a shared chosen center.',
        },
        evidence: {
          theorems: [
            'OAI.Problem160.triColor',
            'OAI.Problem160.triColor_sanity',
            'OAI.Problem160.covering_radius_lt_half',
          ],
          taskIds: ['triColor_def', 'triColor_sanity'],
          deliveryIds: ['56b05be2-a8f9-40d4-857c-43b674ff9231', '7c35caac-a955-41e7-a09b-38c1264b4a8e'],
          checkIds: ['check-186cf3d786ab8ebb8f82'],
          source: { name: 'Submission.lean', line: 253, endLine: 273 },
        },
      },
      {
        id: 'exclude-a-shared-center',
        title: { zh: '同一个覆盖格点容不下单位距离的两点', en: 'A shared covering center excludes distance one' },
        given: {
          zh: '设 $\\mathrm{dist}(x,y)=1$、$\\mathrm{triColor}(x)=\\mathrm{triColor}(y)$，其所选中心分别为 $P(a,b)$、$P(c,d)$。',
          en: 'Assume $\\mathrm{dist}(x,y)=1$ and $\\mathrm{triColor}(x)=\\mathrm{triColor}(y)$, with chosen centers $P(a,b)$, $P(c,d)$.',
        },
        claim: {
          zh: '若 $(a,b)=(c,d)$，就推出 $\\mathrm{dist}(x,y)<1$，与题设矛盾。',
          en: 'If $(a,b)=(c,d)$, then $\\mathrm{dist}(x,y)<1$, contradicting the hypothesis.',
        },
        because: {
          zh: '坐标对相同给出同一个中心 $P$。三角不等式将两点距离分成 $\\mathrm{dist}(x,P)+\\mathrm{dist}(P,y)$；由覆盖界和距离对称性，两项均 $\\le r$。因此 $\\mathrm{dist}(x,y)\\le 2r<1$，而它又等于 $1$。',
          en: 'Equal coordinate pairs give a common center $P$. The triangle inequality yields $\\mathrm{dist}(x,y)\\le\\mathrm{dist}(x,P)+\\mathrm{dist}(P,y)\\le 2r<1$, using the two covering bounds and symmetry of distance. This contradicts $\\mathrm{dist}(x,y)=1$.',
        },
        dependsOn: ['transfer-a-chosen-center-color'],
        derivation: [
          {
            statement: t(
              '若 $C_x=C_y=C$，则 $\\mathrm{dist}(x,C)\\le r$ 且 $\\mathrm{dist}(C,y)=\\mathrm{dist}(y,C)\\le r$。',
              'If $C_x=C_y=C$, then $\\mathrm{dist}(x,C)\\le r$ and $\\mathrm{dist}(C,y)=\\mathrm{dist}(y,C)\\le r$.',
            ),
            reason: t(
              '把同一个中心代入两份覆盖证据，并用距离对称性使两条路段首尾相接。',
              'Use the shared center in both covering bounds and symmetry of distance to join the two segments.',
            ),
          },
          {
            statement: t(
              '$1=\\mathrm{dist}(x,y)\\le\\mathrm{dist}(x,C)+\\mathrm{dist}(C,y)\\le 2r<1$，矛盾。',
              '$1=\\mathrm{dist}(x,y)\\le\\mathrm{dist}(x,C)+\\mathrm{dist}(C,y)\\le 2r<1$, a contradiction.',
            ),
            reason: t(
              '三角不等式将单位距离压到严格小于一，故两个所选中心的整数坐标对不能相同。',
              'The triangle inequality makes the unit distance strictly less than one, so the integer coordinate pairs of the chosen centers cannot agree.',
            ),
          },
        ],
        next: {
          zh: '剩下中心坐标对不同的情形；此时同色格点的严格分离下界会产生另一矛盾。',
          en: 'For different center pairs, use the strict separation bound for equal-color lattice points.',
        },
        evidence: {
          theorems: ['OAI.Problem160.proper_coloring'],
          taskIds: ['proper_coloring'],
          deliveryIds: ['dd2dd942-d25d-4787-b291-7c46e3936df0'],
          checkIds: ['check-186cf3d786ab8ebb8f82'],
          source: { name: 'Submission.lean', line: 274, endLine: 290 },
        },
      },
      {
        id: 'exclude-distinct-centers-and-finish',
        figure: 'color-separation',
        title: { zh: '不同同色中心也与单位距离矛盾', en: 'Distinct equal-color centers give the final contradiction' },
        given: {
          zh: '两个中心不同；triColor 的相等和中心颜色等式给出 $\\mathrm{colorOf}(a,b)=\\mathrm{colorOf}(c,d)$。',
          en: 'The centers differ. Equality of triColor and the center-color identities imply $\\mathrm{colorOf}(a,b)=\\mathrm{colorOf}(c,d)$.',
        },
        claim: {
          zh: '单位距离的点必异色，因此 triColor 见证 $\\mathrm{ProperColoring}\\,7$。',
          en: 'Points at distance one have different colors, so triColor witnesses $\\mathrm{ProperColoring}\\,7$.',
        },
        because: {
          zh: '第 2 步给出 $\\mathrm{dist}(P(a,b),P(c,d))>1+2r$。但沿 $P(a,b)\\to x\\to y\\to P(c,d)$ 两次用三角不等式，得到中心距 $\\le r+1+r=1+2r$，矛盾。中心相同与不同已穷尽，所以 proper_coloring 成立；将 triColor 与它配对即得最终存在性结论。',
          en: 'Step 2 gives $\\mathrm{dist}(P(a,b),P(c,d))>1+2r$. The route $P(a,b)\\to x\\to y\\to P(c,d)$, with two triangle inequalities, gives the opposite bound $r+1+r=1+2r$. Both cases are impossible, proving proper_coloring. Pairing it with triColor supplies the required existence statement.',
        },
        dependsOn: ['separate-equal-color-centers', 'transfer-a-chosen-center-color', 'exclude-a-shared-center'],
        derivation: [
          {
            statement: t(
              '若 $\\mathrm{triColor}(x)=\\mathrm{triColor}(y)$，则 $\\mathrm{colorOf}(a_x,b_x)=\\mathrm{colorOf}(a_y,b_y)$。',
              'If $\\mathrm{triColor}(x)=\\mathrm{triColor}(y)$, then $\\mathrm{colorOf}(a_x,b_x)=\\mathrm{colorOf}(a_y,b_y)$.',
            ),
            reason: t(
              '分别展开两点颜色等于所选中心颜色的定义，使平面点的同色假设变成格点的同色条件。',
              'Expand each point’s color as its chosen center’s color, converting the plane-color assumption into equality of lattice colors.',
            ),
          },
          {
            statement: t(
              '中心坐标对不同时，$\\mathrm{dist}(C_x,C_y)>1+2r$；但 $\\mathrm{dist}(C_x,C_y)\\le\\mathrm{dist}(C_x,x)+1+\\mathrm{dist}(y,C_y)\\le 1+2r$。',
              'For distinct center pairs, $\\mathrm{dist}(C_x,C_y)>1+2r$, but $\\mathrm{dist}(C_x,C_y)\\le\\mathrm{dist}(C_x,x)+1+\\mathrm{dist}(y,C_y)\\le 1+2r$.',
            ),
            reason: t(
              '严格下界来自同色格点分离；上界沿 $C_x\\to x\\to y\\to C_y$ 使用两次三角不等式和两份覆盖界。',
              'The strict lower bound comes from equal-color lattice separation. The upper bound follows along $C_x\\to x\\to y\\to C_y$ from two triangle inequalities and the covering bounds.',
            ),
          },
          {
            statement: t(
              '中心相同与不同两支都矛盾，故 $\\mathrm{dist}(x,y)=1 \\Rightarrow \\mathrm{triColor}(x)\\ne\\mathrm{triColor}(y)$；取这个 triColor 作为七色着色。',
              'Both center cases contradict equal colors, so $\\mathrm{dist}(x,y)=1$ implies $\\mathrm{triColor}(x)\\ne\\mathrm{triColor}(y)$. Use triColor as the seven-color witness.',
            ),
            reason: t(
              '前一步排除了相同坐标对，本步排除了不同坐标对，穷尽所有可能，正好得到 $\\mathrm{ProperColoring}\\,7$ 的要求。',
              'The previous step excluded equal coordinate pairs and this step excludes unequal pairs, exhausting the possibilities and establishing $\\mathrm{ProperColoring}\\,7$.',
            ),
          },
        ],
        next: {
          zh: '证明完成：结论是存在一种七色着色，所有单位距离点均异色。',
          en: 'The proof establishes a seven-color plane coloring separating every unit-distance pair.',
        },
        evidence: {
          theorems: [
            'OAI.Problem160.sameColor_dist_large',
            'OAI.Problem160.proper_coloring',
            'OAI.Problem160.properColoring_seven',
          ],
          taskIds: ['proper_coloring', 'goal'],
          deliveryIds: ['44b4fd5d-6616-468f-932e-dfc787312cfe'],
          checkIds: ['check-186cf3d786ab8ebb8f82'],
          source: { name: 'Submission.lean', line: 291, endLine: 302 },
        },
      },
    ],
  },
];
