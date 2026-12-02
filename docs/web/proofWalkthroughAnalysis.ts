import type { ProofWalkthrough } from './proofWalkthroughTypes';

const t = (zh: string, en: string) => ({ zh, en });

export const analysisProofWalkthroughs: ProofWalkthrough[] = [
  {
    recordId: 'openai_hilbert_crouzeix',
    runId: '12ec8cde-d66b-40bb-84c7-a558d1af9cb6',
    proofSha256: 'fc4c35ba96e2fef31d57635d0cd237498eaacf87bdeba7510a0daac5d6d663af',
    title: t('从数值域几何到精确有限压缩', 'From numerical-range geometry to exact finite compression'),
    strategy: t(
      '把二维数值域写成球的线性像，得到一般情形的紧凸闭包与谱包含；另用有限条算子轨道构造精确压缩。谱包含用于证明有理分母可逆，零空间分支则单独完成退化情形的范数界。',
      'Express the two-dimensional numerical range as an image of a ball to obtain a compact convex closure containing the spectrum. Separately, finite operator orbits give exact compression; spectral inclusion inverts rational denominators, while the zero-space branch supplies the degenerate norm bounds.',
    ),
    stages: [
      {
        title: t('数值域与谱', 'Numerical range and spectrum'),
        summary: t(
          '先证明二维数值域凸，再推广到 Hilbert 空间，得到紧凸闭包 $K$ 及 $\\sigma(A) \\subseteq K$，为分母可逆性提供依据。',
          'Prove convexity in dimension two, extend it to Hilbert space, and obtain a compact convex closure $K$ with $\\sigma(A) \\subseteq K$ for the denominator argument.',
        ),
        stepIds: ['bloch-convexity', 'closed-range-geometry'],
      },
      {
        title: t('精确有限压缩', 'Exact finite compression'),
        summary: t(
          '收集给定张量所需的有限条 $A$ 的轨道；压缩在这些中间向量上不丢分量，因此精确复现该张量上的多项式作用。',
          'Collect the finitely many $A$-orbits needed by the given tensor. Compression loses no components along these vectors and exactly reproduces the polynomial action on that tensor.',
        ),
        stepIds: ['krylov-space', 'exact-compression'],
      },
      {
        title: t('其余两项支撑结论', 'The remaining support results'),
        summary: t(
          '用谱包含与谱映射排除分母的零谱点；另在零空间上证明各类求值及其范数均为零，完成指定的支撑目标。',
          'Use spectral inclusion and mapping to exclude zero from each denominator spectrum. Separately, show that all evaluations and norms vanish on the zero space, completing the stated support goals.',
        ),
        stepIds: ['rational-denominator', 'zero-space'],
      },
    ],
    goal: t(
      '证明四项支撑结论：数值域闭包紧且凸并包含谱；矩阵多项式在给定代数张量上的作用可由有限维压缩精确复现；无极点有理函数的分母在 $A$ 处可逆；零空间上的各类求值和相应范数界成立。',
      'Prove four supporting results: compact convex numerical closure containing the spectrum; exact finite compression on a given algebraic tensor; invertibility of pole-free rational denominators at $A$; and the evaluations and norm bounds in the zero-space case.',
    ),
    notation: t(
      '$W(A) = \\{\\langle x, Ax\\rangle : \\|x\\| = 1\\}$，$K = \\overline{W(A)}$。$P(A) = \\sum A^k \\otimes B_k$；压缩 $A_E = P_E A|_E$，$J_E$ 是张量完成空间间的等距包含。',
      '$W(A) = \\{\\langle x, Ax\\rangle : \\|x\\| = 1\\}$ and $K = \\overline{W(A)}$. Write $P(A) = \\sum A^k \\otimes B_k$, $A_E = P_E A|_E$, and $J_E$ for the isometric inclusion of completed tensor products.',
    ),
    steps: [
      {
        id: 'bloch-convexity',
        title: t('把二维数值域写成球的线性像', 'Express the two-dimensional numerical range as an image of a ball'),
        given: t(
          '先取 $A : \\mathbb{C}^2 \\to \\mathbb{C}^2$。对单位向量 $x = (x_0, x_1)$，令 $b(x) = (2\\operatorname{Re}(\\bar{x}_0 x_1), 2\\operatorname{Im}(\\bar{x}_0 x_1), |x_0|^2 - |x_1|^2)$。',
          'First take $A : \\mathbb{C}^2 \\to \\mathbb{C}^2$. For a unit vector $x = (x_0, x_1)$, set $b(x) = (2\\operatorname{Re}(\\bar{x}_0 x_1), 2\\operatorname{Im}(\\bar{x}_0 x_1), |x_0|^2 - |x_1|^2)$.',
        ),
        claim: t(
          '存在 $c \\in \\mathbb{C}$ 和实线性 $F : \\mathbb{R}^3 \\to \\mathbb{C}$，使 $W(A) = c + F(S^2) = c + F(B^3)$，因此 $W(A)$ 凸。',
          'There are $c \\in \\mathbb{C}$ and a real linear $F : \\mathbb{R}^3 \\to \\mathbb{C}$ with $W(A) = c + F(S^2) = c + F(B^3)$, so $W(A)$ is convex.',
        ),
        because: t(
          '展开 $\\langle x, Ax\\rangle$，常数项为 $(A_{00} + A_{11})/2$，其余三项恰为 $F(b(x))$。恒等式 $\\|b(x)\\|^2 = \\|x\\|^4$ 和已构造的逆向原像给出 $b$ 的球面满射。又因 $3 > \\dim_{\\mathbb{R}} \\mathbb{C}$，$F$ 有非零核向量 $k$；任一球内点 $n$ 可沿 $n + tk$ 移至球面而不改变 $F(n)$，故球面像等于凸球的像。',
          'Expanding $\\langle x, Ax\\rangle$ gives the constant $(A_{00} + A_{11})/2$ plus $F(b(x))$. The identity $\\|b(x)\\|^2 = \\|x\\|^4$ and an explicit preimage construction give surjectivity onto $S^2$. Since $3 > \\dim_{\\mathbb{R}} \\mathbb{C}$, $F$ has a nonzero kernel vector $k$. Moving an interior point $n$ along $n + tk$ reaches the sphere without changing $F(n)$, so the sphere image equals the image of the convex ball.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$c = (A_{00} + A_{11})/2$；$F(u) = u_1(A_{01} + A_{10})/2 + i u_2(A_{01} - A_{10})/2 + u_3(A_{00} - A_{11})/2$。',
              '$c = (A_{00} + A_{11})/2$; $F(u) = u_1(A_{01} + A_{10})/2 + i u_2(A_{01} - A_{10})/2 + u_3(A_{00} - A_{11})/2$.',
            ),
            reason: t(
              '将 $\\langle x, Ax\\rangle$ 的两个对角项按和、差重组，两个非对角项按实部、虚部重组，得到 $c + F(b(x))$。',
              'Regroup the diagonal terms of $\\langle x, Ax\\rangle$ into their sum and difference, and the off-diagonal terms into real and imaginary parts, to obtain $c + F(b(x))$.',
            ),
          },
          {
            statement: t(
              '$\\|b(x)\\|^2 = 4|x_0|^2|x_1|^2 + (|x_0|^2 - |x_1|^2)^2 = (|x_0|^2 + |x_1|^2)^2 = 1$。',
              '$\\|b(x)\\|^2 = 4|x_0|^2|x_1|^2 + (|x_0|^2 - |x_1|^2)^2 = (|x_0|^2 + |x_1|^2)^2 = 1$.',
            ),
            reason: t(
              '第一等式合并复数乘积的实、虚部平方；最后一步使用 $x$ 的单位范数。因而每个数值域点来自 $S^2$。',
              'The first equality combines the squared real and imaginary parts of the complex product. The unit norm of $x$ gives the last equality, placing every numerical-range value in the sphere image.',
            ),
          },
          {
            statement: t(
              '对 $u \\in S^2$，若 $u_3 > -1$，取 $x_0 = \\sqrt{(1 + u_3)/2}$、$x_1 = (u_1 + i u_2)/(2x_0)$；若 $u_3 = -1$，取 $x = (0, 1)$。',
              'For $u \\in S^2$ with $u_3 > -1$, take $x_0 = \\sqrt{(1 + u_3)/2}$ and $x_1 = (u_1 + i u_2)/(2x_0)$; for $u_3 = -1$, take $x = (0, 1)$.',
            ),
            reason: t(
              '由 $u_1^2 + u_2^2 = 1 - u_3^2$ 逐项验证 $\\|x\\| = 1$ 和 $b(x) = u$，得到反向包含 $W(A) = c + F(S^2)$。',
              'Use $u_1^2 + u_2^2 = 1 - u_3^2$ to check $\\|x\\| = 1$ and $b(x) = u$ coordinate by coordinate. This proves the reverse inclusion and $W(A) = c + F(S^2)$.',
            ),
          },
          {
            statement: t(
              '选 $0 \\ne k \\in \\ker F$。对 $\\|n\\| \\le 1$，可取 $t$ 使 $\\|n + tk\\| = 1$，且 $F(n + tk) = F(n)$。',
              'Choose $0 \\ne k \\in \\ker F$. For $\\|n\\| \\le 1$, choose $t$ with $\\|n + tk\\| = 1$; then $F(n + tk) = F(n)$.',
            ),
            reason: t(
              '$F$ 的实定义域维数为 $3$、值域维数至多为 $2$，所以核非零。沿核直线的范数连续且无界，必经过单位球面。',
              'The real domain dimension is three and the image dimension is at most two, so the kernel is nonzero. Norm along this kernel line is continuous and unbounded, hence reaches the unit sphere.',
            ),
          },
          {
            statement: t(
              '$c + F(S^2) = c + F(B^3)$；因此连接任意两个数值域点的整条线段仍在 $W(A)$ 内。',
              '$c + F(S^2) = c + F(B^3)$, so the full segment between any two numerical-range points remains in $W(A)$.',
            ),
            reason: t(
              '球 $B^3$ 凸，实线性映射与平移都保持凸组合。球面像与球像相等才使这个凸性结论适用于数值域。',
              'The ball is convex, and real linear maps and translation preserve convex combinations. Equality of the sphere and ball images is what transfers this convexity to $W(A)$.',
            ),
          },
        ],
        next: t(
          '对一般 Hilbert 空间中的两个单位向量，只需考察它们张成的至多二维空间，就能把这个凸性结论带回 $W(A)$。',
          'Apply this convexity result to the span of two unit vectors to handle the numerical range on a general Hilbert space.',
        ),
        evidence: {
          theorems: [
            'OAI.HilbertCrouzeix.numericalRange_fin2_param',
            'OAI.HilbertCrouzeix.realLinear_image_sphere_eq_image_closedBall',
            'OAI.HilbertCrouzeix.numericalRange_convex_fin2',
          ],
          taskIds: ['numericalRange_fin2_param', 'realLinear_image_sphere_eq_image_closedBall'],
          source: { name: 'Submission.lean', line: 457, endLine: 474 },
        },
      },
      {
        id: 'closed-range-geometry',
        title: t('得到紧凸闭包，并把谱装入其中', 'Obtain a compact convex closure containing the spectrum'),
        given: t(
          '$H$ 为完备复 Hilbert 空间，$A$ 为有界线性算子。二维凸性已经成立。',
          'Let $H$ be a complete complex Hilbert space and $A$ a bounded linear operator. The two-dimensional convexity result is available.',
        ),
        claim: t(
          '$K = \\overline{W(A)}$ 紧且凸，并且 $\\sigma(A) \\subseteq K$。',
          '$K = \\overline{W(A)}$ is compact and convex, and $\\sigma(A) \\subseteq K$.',
        ),
        because: t(
          '将两个单位向量正交化并在它们的张成空间使用上一步，得到 $W(A)$ 凸；取闭包仍凸。Cauchy–Schwarz 给出 $|\\langle x, Ax\\rangle| \\le \\|A\\|$，故 $K$ 是复平面中的紧集。若 $H = \\{0\\}$，没有单位向量，$W(A)$ 及谱均为空，包含关系立即成立。否则 $W(A)$ 非空。对 $z \\notin K$，取 $\\varepsilon = \\mathrm{dist}(z, W(A)) > 0$，令 $B = zI - A$。归一化给出 $|\\langle x, Bx\\rangle| \\ge \\varepsilon\\|x\\|^2$，再用 Cauchy–Schwarz 得 $\\|Bx\\| \\ge \\varepsilon\\|x\\|$，所以 $B$ 单射且值域闭。伴随满足 $|\\langle x, B^*x\\rangle| = |\\langle x, Bx\\rangle|$，故同样有 $\\|B^*x\\| \\ge \\varepsilon\\|x\\|$，从而 $\\ker(B^*) = \\{0\\}$；值域的正交补等于此核，所以值域稠密。值域既闭又稠密，$B$ 因而满射，逆的范数至多 $1/\\varepsilon$，故 $z \\notin \\sigma(A)$。',
          'Apply the preceding result on the span of two orthogonalized unit vectors to obtain convexity of $W(A)$, then pass to its closure. Cauchy–Schwarz bounds $|\\langle x, Ax\\rangle|$ by $\\|A\\|$, making $K$ compact in $\\mathbb{C}$. If $H = \\{0\\}$, both $W(A)$ and the spectrum are empty. Otherwise $W(A)$ is nonempty. For $z \\notin K$, set $\\varepsilon = \\mathrm{dist}(z, W(A)) > 0$ and $B = zI - A$. Normalization gives $|\\langle x, Bx\\rangle| \\ge \\varepsilon\\|x\\|^2$; Cauchy–Schwarz then gives $\\|Bx\\| \\ge \\varepsilon\\|x\\|$. Thus $B$ is injective with closed range. The adjoint satisfies $|\\langle x, B^*x\\rangle| = |\\langle x, Bx\\rangle|$, so the same bound gives $\\ker(B^*) = \\{0\\}$. Since the orthogonal complement of the range equals this kernel, the range is dense. Being closed and dense, it is all of $H$. The inverse is bounded by $1/\\varepsilon$, excluding $z$ from the spectrum.',
        ),
        dependsOn: ['bloch-convexity'],
        derivation: [
          {
            statement: t(
              '对单位向量 $x, y$，在 $\\mathrm{span}\\{x, y\\}$ 的至多二维压缩中得到两点间的整条数值域线段。',
              'For unit $x, y$, the compression to $\\mathrm{span}\\{x, y\\}$, of dimension at most two, supplies the numerical-range segment between their values.',
            ),
            reason: t(
              '压缩不改变该子空间中向量的 $\\langle u, Au\\rangle$；将二维结论嵌回 $H$ 得到 $W(A)$ 凸，取闭包后仍凸。',
              'Compression preserves $\\langle u, Au\\rangle$ for vectors in the subspace. Embed the two-dimensional result back into $H$ to obtain convex $W(A)$, and then take its convex closure.',
            ),
          },
          {
            statement: t(
              '$|\\langle x, Ax\\rangle| \\le \\|x\\|\\|Ax\\| \\le \\|A\\|$；故 $K$ 是 $\\mathbb{C}$ 中的有界闭集，因而紧。',
              '$|\\langle x, Ax\\rangle| \\le \\|x\\|\\|Ax\\| \\le \\|A\\|$; thus $K$ is closed and bounded in $\\mathbb{C}$ and hence compact.',
            ),
            reason: t(
              '此处 $\\|x\\| = 1$；闭包保持这条非严格界，复平面的有限实维数再把闭且有界转成紧。',
              'Here $\\|x\\| = 1$. Closure retains the non-strict bound, and the finite real dimension of the complex plane makes closed bounded sets compact.',
            ),
          },
          {
            statement: t(
              '$z \\notin K$ 时令 $\\varepsilon = \\mathrm{dist}(z, W(A)) > 0$、$B = zI - A$。则 $\\varepsilon\\|x\\|^2 \\le |\\langle x, Bx\\rangle| \\le \\|x\\|\\|Bx\\|$。',
              'For $z \\notin K$ put $\\varepsilon = \\mathrm{dist}(z, W(A)) > 0$ and $B = zI - A$. Then $\\varepsilon\\|x\\|^2 \\le |\\langle x, Bx\\rangle| \\le \\|x\\|\\|Bx\\|$.',
            ),
            reason: t(
              '非零 $x$ 可归一化为 $u = x/\\|x\\|$，而 $\\langle u, Bu\\rangle = z - \\langle u, Au\\rangle$ 距零至少 $\\varepsilon$；乘回 $\\|x\\|^2$ 即得左界。零向量直接满足。',
              'Normalize nonzero $x$ to $u = x/\\|x\\|$. Since $\\langle u, Bu\\rangle = z - \\langle u, Au\\rangle$ has modulus at least $\\varepsilon$, rescaling gives the lower bound; $x = 0$ satisfies it directly.',
            ),
          },
          {
            statement: t(
              '$\\|Bx\\| \\ge \\varepsilon\\|x\\|$，同样 $\\|B^*x\\| \\ge \\varepsilon\\|x\\|$；因此 $\\mathrm{ran}\\ B$ 闭且 $(\\mathrm{ran}\\ B)^\\perp = \\ker B^* = \\{0\\}$。',
              '$\\|Bx\\| \\ge \\varepsilon\\|x\\|$ and likewise $\\|B^*x\\| \\ge \\varepsilon\\|x\\|$; hence $\\mathrm{ran}\\ B$ is closed and $(\\mathrm{ran}\\ B)^\\perp = \\ker B^* = \\{0\\}$.',
            ),
            reason: t(
              '强制下界使 $B$ 单射，并使任何像中的 Cauchy 序列具有原像 Cauchy 序列，故值域闭；伴随内积与原内积互为共轭，故它也有同一下界。',
              'The lower bound makes $B$ injective and forces preimages of Cauchy sequences in its range to be Cauchy, proving closed range. The adjoint inner product is the conjugate of the original one, giving the same bound for $B^*$.',
            ),
          },
          {
            statement: t(
              '$\\mathrm{ran}\\ B = H$，且 $\\|B^{-1}\\| \\le 1/\\varepsilon$；所以 $z \\notin \\sigma(A)$，即 $\\sigma(A) \\subseteq K$。',
              '$\\mathrm{ran}\\ B = H$ and $\\|B^{-1}\\| \\le 1/\\varepsilon$; thus $z \\notin \\sigma(A)$, proving $\\sigma(A) \\subseteq K$.',
            ),
            reason: t(
              '零正交补使闭值域稠密，于是 $B$ 满射并有有界逆。若 $H$ 只有零向量，则数值域和谱都为空，单独闭合这个分支。',
              'Zero orthogonal complement makes the closed range dense and hence all of $H$, yielding a bounded inverse. If $H$ is the zero space, both the numerical range and spectrum are empty, closing that branch separately.',
            ),
          },
        ],
        next: t(
          '谱包含关系随后把“分母在 $K$ 上不为零”转成“分母在谱上不为零”；有限压缩部分则单独构造精确作用的有限子空间。',
          'The spectral inclusion will turn nonvanishing on $K$ into nonvanishing on the spectrum. The compression argument next constructs a finite subspace reproducing the required action.',
        ),
        evidence: {
          theorems: [
            'OAI.HilbertCrouzeix.numericalClosure_geometry',
            'OAI.HilbertCrouzeix.numericalRange_convex_H',
            'OAI.HilbertCrouzeix.spectrum_subset_numericalClosure',
          ],
          taskIds: ['initial_goal_1', 'numericalRange_convex', 'research_1_spectrum_subset_numclosure'],
          source: { name: 'Submission.lean', line: 890, endLine: 903 },
        },
      },
      {
        id: 'krylov-space',
        title: t('收集有限条 Krylov 轨道', 'Collect finitely many Krylov orbits'),
        given: t(
          '给定次数 $d$ 的矩阵多项式及代数张量 $\\xi \\in H \\otimes \\mathbb{C}^m$。把 $\\xi$ 写成有限和 $\\sum_s x_s \\otimes f_s$。此步不要求 $H$ 完备。',
          'Fix a matrix polynomial of degree $d$ and an algebraic tensor $\\xi \\in H \\otimes \\mathbb{C}^m$. Write $\\xi$ as a finite sum $\\sum_s x_s \\otimes f_s$. Completeness of $H$ is not needed here.',
        ),
        claim: t(
          '$E = \\mathrm{span}\\{A^j x_s : s \\in S,\\ 0 \\le j \\le d\\}$ 有限维，并同时包含所有 $x_s$ 及求值需要的中间向量。',
          '$E = \\mathrm{span}\\{A^j x_s : s \\in S,\\ 0 \\le j \\le d\\}$ is finite dimensional and contains every $x_s$ and every intermediate vector needed for evaluation.',
        ),
        because: t(
          '张量积的有限和表示给出有限集合 $S$；指标集合 $S \\times \\mathrm{Fin}(d+1)$ 仍有限，其像的线性包因而有限维。$j = 0$ 说明 $x_s \\in E$；对每个 $j \\le d$，$A^j x_s$ 本身就是生成元，所以逐次压缩时不会在这些中间向量上丢失分量。',
          'The finite-sum representation supplies a finite $S$. The image of the finite index set $S \\times \\mathrm{Fin}(d+1)$ has finite-dimensional span. Taking $j = 0$ puts $x_s$ in $E$; each $A^j x_s$ with $j \\le d$ is itself a generator, so the relevant intermediate vectors lose no component under projection.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$\\xi = \\sum_{s \\in S} x_s \\otimes f_s$，其中 $S$ 有限；生成向量以 $(s, j) \\in S \\times \\{0, \\dots, d\\}$ 编号。',
              'Write $\\xi = \\sum_{s \\in S} x_s \\otimes f_s$ with finite $S$; index the generating vectors by $(s, j) \\in S \\times \\{0, \\dots, d\\}$.',
            ),
            reason: t(
              '代数张量按定义由有限个纯张量相加得到，因此这里无须用无穷级数近似 $\\xi$。',
              'An algebraic tensor is a finite sum of pure tensors, so no infinite-series approximation of $\\xi$ is needed.',
            ),
          },
          {
            statement: t(
              '$E = \\mathrm{span}\\{A^j x_s\\}$，$\\dim E \\le |S|(d+1) < \\infty$。',
              '$E = \\mathrm{span}\\{A^j x_s\\}$, with $\\dim E \\le |S|(d+1) < \\infty$.',
            ),
            reason: t(
              '生成元集合是有限指标集的像；有限个向量的线性包至多具有生成元数目的维数。',
              'The generators are the image of a finite index set, and their span has dimension no greater than their number.',
            ),
          },
          {
            statement: t(
              '$x_s = A^0 x_s \\in E$，且 $A^j x_s \\in E$ 对每个 $0 \\le j \\le d$ 都成立。',
              '$x_s = A^0 x_s \\in E$, and $A^j x_s \\in E$ for every $0 \\le j \\le d$.',
            ),
            reason: t(
              '每个所需中间向量本身就是生成元。这保证有限次数的轨道被保存，并不要求整个 $E$ 在 $A$ 下不变。',
              'Every required intermediate vector is itself a generator. This retains the finite orbit segments without asserting that all of $E$ is invariant under $A$.',
            ),
          },
        ],
        next: t(
          '把 $x_s$ 看成 $E$ 中的向量，定义 $\\eta = \\sum_s x_s \\otimes f_s$；下一步利用这些轨道都留在 $E$ 中，证明 $J_E P(A_E)\\eta = P(A)\\xi$。',
          'Regard $x_s$ as vectors in $E$ and define $\\eta = \\sum_s x_s \\otimes f_s$. Their retained orbits will give $J_E P(A_E)\\eta = P(A)\\xi$.',
        ),
        evidence: {
          theorems: ['OAI.HilbertCrouzeix.exists_finite_compression'],
          taskIds: ['initial_goal_2'],
          source: { name: 'Submission.lean', line: 904, endLine: 925 },
        },
      },
      {
        id: 'exact-compression',
        title: t('逐次消去压缩中的投影', 'Remove the projections along each required orbit'),
        given: t(
          '$E$ 包含每个 $A^j x_s$，$0 \\le j \\le d$。令 $A_E = P_E A|_E$，并把 $\\eta$ 送入完成后的张量空间。',
          '$E$ contains $A^j x_s$ for $0 \\le j \\le d$. Let $A_E = P_E A|_E$ and view $\\eta$ in the completed tensor product.',
        ),
        claim: t(
          '$J_E\\eta = \\xi$，且 $J_E(P(A_E)\\eta) = P(A)\\xi$；这里是给定 $\\xi$ 上的精确相等。',
          '$J_E\\eta = \\xi$ and $J_E(P(A_E)\\eta) = P(A)\\xi$: these are exact equalities on the given $\\xi$.',
        ),
        because: t(
          '归纳 $j$：假设 $A_E^j x_s$ 对应 $A^j x_s$，则再作用 $A$ 后得到 $A^{j+1} x_s \\in E$，正交投影在该向量上等于恒等，故 $A_E^{j+1}$ 仍对应 $A^{j+1}$。张量算子在纯张量上按 $A^j x_s \\otimes B_j f_s$ 作用；对 $j$ 和 $s$ 求和，再用包含映射保持有限和，就得到两条等式。',
          'Induct on $j$. If $A_E^j x_s$ corresponds to $A^j x_s$, one more application of $A$ gives $A^{j+1} x_s \\in E$, where orthogonal projection is the identity. Thus $A_E^{j+1}$ also agrees. On a pure tensor the $j$th summand acts as $A^j x_s \\otimes B_j f_s$. Summing over $j$ and $s$ and using linearity of the inclusion proves both equalities.',
        ),
        dependsOn: ['krylov-space'],
        derivation: [
          {
            statement: t(
              '设 $\\tilde{x}_s$ 是 $x_s$ 在 $E$ 中的元素，$\\eta = \\sum_s \\tilde{x}_s \\otimes f_s$；由 $J_E$ 的定义，$J_E\\eta = \\sum_s x_s \\otimes f_s = \\xi$。',
              'Regard $x_s$ as $\\tilde{x}_s \\in E$ and put $\\eta = \\sum_s \\tilde{x}_s \\otimes f_s$. By definition, $J_E\\eta = \\sum_s x_s \\otimes f_s = \\xi$.',
            ),
            reason: t(
              '包含映射在纯张量上仅把 $E$ 中的向量还原为 $H$ 中同一个向量，并保持有限和。',
              'On pure tensors, the inclusion regards a vector of $E$ as the same vector of $H$, and it preserves finite sums.',
            ),
          },
          {
            statement: t(
              '若 $j < d$ 且 $A_E^j \\tilde{x}_s$ 对应 $A^j x_s$，则 $A_E^{j+1} \\tilde{x}_s = P_E(A^{j+1} x_s) = A^{j+1} x_s$。',
              'If $j < d$ and $A_E^j \\tilde{x}_s$ corresponds to $A^j x_s$, then $A_E^{j+1} \\tilde{x}_s = P_E(A^{j+1} x_s) = A^{j+1} x_s$.',
            ),
            reason: t(
              '$j+1 \\le d$ 使 $A^{j+1} x_s$ 仍在 $E$ 内，正交投影在 $E$ 上恒等；结合 $j = 0$ 的起点即可归纳到 $d$。',
              'Since $j+1 \\le d$, the next orbit vector belongs to $E$ and projection fixes it. Together with $j = 0$, this proves agreement by induction through $d$.',
            ),
          },
          {
            statement: t(
              '$J_E[(A_E^j \\otimes B_j)(\\tilde{x}_s \\otimes f_s)] = A^j x_s \\otimes B_j f_s$。',
              '$J_E[(A_E^j \\otimes B_j)(\\tilde{x}_s \\otimes f_s)] = A^j x_s \\otimes B_j f_s$.',
            ),
            reason: t(
              '张量算子分别作用于两个因子；上一行保证第一个因子的压缩幂正好等于原算子的幂。',
              'A tensor operator acts on the two factors separately, and the preceding equality identifies the compressed power on the first factor.',
            ),
          },
          {
            statement: t(
              '$J_E P(A_E)\\eta = \\sum_j \\sum_s A^j x_s \\otimes B_j f_s = P(A)\\xi$。',
              '$J_E P(A_E)\\eta = \\sum_j \\sum_s A^j x_s \\otimes B_j f_s = P(A)\\xi$.',
            ),
            reason: t(
              '将多项式的有限项和 $\\eta$ 的有限和逐项展开，再交换有限求和与线性包含，得到给定 $\\xi$ 上的精确等式。',
              'Expand the finite polynomial and tensor sums, then move their finite sums through the linear inclusion. This gives exact equality on the specified $\\xi$.',
            ),
          },
        ],
        next: t(
          '这完成有限压缩目标。另一条支线使用第 2 步的谱包含关系，保证有理函数求值中的分母确实可逆。',
          'This completes the finite-compression target. The next branch uses the spectral inclusion from step 2 to justify rational denominators.',
        ),
        evidence: {
          theorems: [
            'OAI.HilbertCrouzeix.exists_finite_compression',
            'OAI.HilbertCrouzeix.compression_pow_apply_of_mem',
            'OAI.HilbertCrouzeix.tensorInclusion_polynomialEval_sum',
          ],
          taskIds: ['initial_goal_2', 'tensorOp_tmul', 'tensorInclusion_coe'],
          source: { name: 'Submission.lean', line: 925, endLine: 943 },
        },
      },
      {
        id: 'rational-denominator',
        title: t('用谱映射证明分母算子可逆', 'Use spectral mapping to invert the denominator operator'),
        given: t(
          '$H$ 非平凡，$R$ 是有理函数矩阵，且 $K \\subseteq \\mathrm{poleFreeSet}(R)$：每个分母 $q_{ij}$ 在 $K$ 上都不为零。',
          'Assume $H$ is nontrivial and $R$ is a rational matrix whose denominators $q_{ij}$ are nonzero throughout $K$.',
        ),
        claim: t(
          '对每个矩阵指标 $i, j$，$q_{ij}(A)$ 是可逆算子。',
          'For every $i, j$, the operator $q_{ij}(A)$ is invertible.',
        ),
        because: t(
          '若 $z \\in \\sigma(A)$，第 2 步给出 $z \\in K$，因此 $q_{ij}(z) \\ne 0$。多项式谱映射把 $\\sigma(q_{ij}(A))$ 写成 $q_{ij}$ 在 $\\sigma(A)$ 上的像，所以 $0$ 不在该谱中。由“$0$ 不在谱中”等价于算子可逆，得到所需分母的可逆性。',
          'For $z \\in \\sigma(A)$, step 2 gives $z \\in K$ and hence $q_{ij}(z) \\ne 0$. Polynomial spectral mapping identifies $\\sigma(q_{ij}(A))$ with the image of $\\sigma(A)$ under $q_{ij}$. Thus $0$ is outside that spectrum, which is exactly invertibility of $q_{ij}(A)$.',
        ),
        dependsOn: ['closed-range-geometry'],
        derivation: [
          {
            statement: t(
              '若 $z \\in \\sigma(A)$，则 $z \\in K$，故每个分母 $q_{ij}(z) \\ne 0$。',
              'If $z \\in \\sigma(A)$, then $z \\in K$, so every denominator $q_{ij}(z)$ is nonzero.',
            ),
            reason: t(
              '谱包含关系使 $K$ 上的无极点假设可直接用于谱中的每个点。',
              'Spectral inclusion lets the pole-free assumption on $K$ apply to every spectral point.',
            ),
          },
          {
            statement: t(
              '$\\sigma(q_{ij}(A)) = \\{q_{ij}(z) : z \\in \\sigma(A)\\}$，所以 $0 \\notin \\sigma(q_{ij}(A))$。',
              '$\\sigma(q_{ij}(A)) = \\{q_{ij}(z) : z \\in \\sigma(A)\\}$, hence $0 \\notin \\sigma(q_{ij}(A))$.',
            ),
            reason: t(
              '多项式谱映射把新算子的谱点逐个写成旧谱点的分母值，而上一行已排除了值零。',
              'Polynomial spectral mapping expresses each new spectral point as a denominator value on the old spectrum, and the preceding line excludes zero.',
            ),
          },
          {
            statement: t(
              '$\\mathrm{IsUnit}(q_{ij}(A))$；因此有理求值中的 $q_{ij}(A)^{-1}$ 是该分母的真正逆。',
              '$\\mathrm{IsUnit}(q_{ij}(A))$; the inverse $q_{ij}(A)^{-1}$ in rational evaluation is therefore a genuine inverse.',
            ),
            reason: t(
              '在算子代数中，零不在谱内等价于可逆。此处仍沿用给定的非平凡 $H$ 假设。',
              'In the operator algebra, exclusion of zero from the spectrum is equivalent to invertibility. The stated nontriviality assumption on $H$ remains in force.',
            ),
          },
        ],
        next: t(
          '这解释有理求值中取逆的合法性。非平凡假设之外的退化情形由零空间结论单独处理。',
          'This justifies the inverse used in rational evaluation. The remaining degenerate case is handled separately on the zero space.',
        ),
        evidence: {
          theorems: [
            'OAI.HilbertCrouzeix.rational_denominator_isUnit',
            'OAI.HilbertCrouzeix.polynomial_aeval_isUnit_of_forall_eval_ne_zero',
          ],
          taskIds: ['initial_goal_3', 'polynomial_aeval_isUnit_of_forall_eval_ne_zero'],
          source: { name: 'Submission.lean', line: 944, endLine: 953 },
        },
      },
      {
        id: 'zero-space',
        title: t('在零空间上闭合退化情况', 'Close the degenerate zero-space case'),
        given: t(
          '现在假设 $H$ 只有零向量。$\\mathrm{normSup}$ 对空集按定义取 $0$。',
          'Now assume $H$ contains only the zero vector. By definition, $\\mathrm{normSup}$ on the empty set is $0$.',
        ),
        claim: t(
          '$W(A) = \\emptyset$；各张量放大空间也只有零向量；多项式、全纯及有理求值均为 $0$，因此相应的 $\\|\\text{eval}\\| \\le 2 \\cdot \\mathrm{normSup}(W(A), F)$ 都化为 $0 \\le 0$。',
          '$W(A) = \\emptyset$, every amplified space is trivial, and the polynomial, holomorphic and rational evaluations are all $0$. Their bounds $\\|\\mathrm{evaluation}\\| \\le 2 \\cdot \\mathrm{normSup}(W(A), F)$ therefore reduce to $0 \\le 0$.',
        ),
        because: t(
          '零向量的范数为 $0$，不可能满足定义数值域所需的 $\\|x\\| = 1$。与零空间的张量积以及其完备化仍只有一个元素，所以该空间上的每个线性算子都等于零算子。代入空集上界为 $0$ 的定义，即得三类求值的范数结论。',
          'The zero vector has norm $0$ and cannot witness the unit-vector condition defining $W(A)$. Tensoring a trivial space and then completing still gives a one-element space, on which every linear operator is zero. Substituting $\\mathrm{normSup}(\\emptyset, F) = 0$ proves the three norm bounds.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$H = \\{0\\} \\implies$ 不存在 $\\|x\\| = 1$ 的向量 $\\implies W(A) = \\emptyset$，$\\mathrm{normSup}(W(A), F) = 0$。',
              '$H = \\{0\\}$ implies there is no unit vector, hence $W(A) = \\emptyset$ and $\\mathrm{normSup}(W(A), F) = 0$.',
            ),
            reason: t(
              '唯一向量的范数是零；$\\mathrm{normSup}$ 对空集取零是本题给定的定义。',
              'The unique vector has norm zero, and the definition in this problem assigns zero to $\\mathrm{normSup}$ on the empty set.',
            ),
          },
          {
            statement: t(
              '$H \\otimes \\mathbb{C}^m = \\{0\\}$，其完备化也为 $\\{0\\}$；这个空间上的每个求值算子等于 $0$。',
              '$H \\otimes \\mathbb{C}^m = \\{0\\}$ and its completion is also $\\{0\\}$; every evaluation operator on this space is zero.',
            ),
            reason: t(
              '纯张量的 $H$ 因子都为零，张量和与完成空间仍只有一个元素，因此任意两个线性算子逐点相同。',
              'Every pure tensor has zero $H$ factor, so the tensor space and its completion each have one element. Any two linear operators on it therefore agree pointwise.',
            ),
          },
          {
            statement: t(
              '$\\|P(A)\\| = \\|F(A)\\| = \\|R(A)\\| = 0 \\le 2 \\cdot 0$。',
              '$\\|P(A)\\| = \\|F(A)\\| = \\|R(A)\\| = 0 \\le 2 \\cdot 0$.',
            ),
            reason: t(
              '把零算子及空集上的 $\\mathrm{normSup}$ 代入多项式、全纯、有理三类结论，即得到零空间分支的全部范数界。',
              'Substitute the zero operator and the empty-set $\\mathrm{normSup}$ into the polynomial, holomorphic and rational conclusions to obtain all bounds in this zero-space branch.',
            ),
          },
        ],
        next: t(
          '由此闭合本题四个指定支撑目标；最后这组常数 $2$ 的范数不等式适用于这里明确假设的零空间情形。',
          'This closes the four specified supporting targets. The constant-2 norm inequalities in this step apply under its explicit zero-space assumption.',
        ),
        evidence: {
          theorems: [
            'OAI.HilbertCrouzeix.zeroConclusion',
            'OAI.HilbertCrouzeix.numericalRange_eq_empty_of_subsingleton',
            'OAI.HilbertCrouzeix.subsingleton_amplification',
          ],
          taskIds: [
            'initial_goal_4',
            'numericalRange_eq_empty_of_subsingleton',
            'normSup_empty',
            'subsingleton_amplification',
          ],
          checkIds: ['check-31f42babda966afabec7'],
          source: { name: 'Submission.lean', line: 950, endLine: 968 },
        },
      },
    ],
  },
  {
    recordId: 'openai_planar_anderson_spectrum',
    runId: '818b8243-22b1-4315-954c-d5610eff1e44',
    proofSha256: '2fd7e2d1c71eff673ce58cd82f694526f9d6ed0a4ace42f800b159b26482cfc7',
    title: t('用近常值方块填满 Anderson 谱区间', 'Fill the Anderson spectral interval using nearly constant boxes'),
    strategy: t(
      '算子范数先把谱限制在 $[-4-h, 4+h]$ 内。独立随机势几乎处处含有任意大的近常值方块，将截断平面波移入这些方块就能为区间中每个值构造近似特征向量，从而证明反向包含。',
      'The operator norm first confines the spectrum to $[-4-h, 4+h]$. Almost surely, the independent potential has arbitrarily large nearly constant boxes; translating truncated plane waves into them gives approximate eigenvectors for every value in the interval and proves the reverse inclusion.',
    ),
    stages: [
      {
        title: t('谱上界与随机方块', 'Spectral upper bound and random boxes'),
        summary: t(
          '在满测度事件上构造有界自伴算子并得到谱上界；另一条支线保证同一个势同时含有所需的所有近常值方块。',
          'Construct a bounded self-adjoint operator and its spectral upper bound on a full-measure event. A separate argument supplies all required nearly constant boxes in the same potential.',
        ),
        stepIds: ['bounded-self-adjoint', 'simultaneous-boxes'],
      },
      {
        title: t('构造近似特征向量', 'Construct approximate eigenvectors'),
        summary: t(
          '截断平面波的残差只在边界，随方块变大趋零；把它移入近常值方块后，势的扰动也可任意小。',
          'The truncated plane wave has only boundary residual, which vanishes as the box grows. Moving it into a nearly constant box also makes the potential perturbation arbitrarily small.',
        ),
        stepIds: ['truncated-plane-wave', 'box-perturbation'],
      },
      {
        title: t('闭合谱区间等式', 'Complete the spectral equality'),
        summary: t(
          '单位向量上的残差趋零排除了有界逆，得到区间内每个值都在谱中；在同一个满测度事件上合并两侧包含。',
          'Vanishing residuals on unit vectors rule out a bounded inverse, putting every interval value in the spectrum. Combine both inclusions on the same full-measure event.',
        ),
        stepIds: ['spectral-lower-bound', 'almost-sure-equality'],
      },
    ],
    goal: t(
      '对 $h > 0$、在 $\\mathbb{Z}^2$ 上独立均匀取值于 $[-h, h]$ 的势 $v$，证明几乎处处存在相应的有界自伴算子 $H$，其谱恰为实区间 $[-4-h, 4+h]$。',
      'For $h > 0$ and independent uniform potentials $v(x) \\in [-h, h]$ on $\\mathbb{Z}^2$, prove that almost every configuration has a bounded self-adjoint Anderson operator $H$ with spectrum exactly the real interval $[-4-h, 4+h]$.',
    ),
    notation: t(
      '$H_v u(x) = \\sum_{|e|_1 = 1} u(x+e) + v(x)u(x)$，作用于 $\\ell^2(\\mathbb{Z}^2; \\mathbb{C})$。$H_c$ 表示常势 $c$ 的算子；$B_n = \\{x : |x_1|, |x_2| \\le n\\}$。',
      '$H_v u(x) = \\sum_{|e|_1 = 1} u(x+e) + v(x)u(x)$ on $\\ell^2(\\mathbb{Z}^2; \\mathbb{C})$. Write $H_c$ for constant potential $c$ and $B_n = \\{x : |x_1|, |x_2| \\le n\\}$.',
    ),
    steps: [
      {
        id: 'bounded-self-adjoint',
        title: t('先构造算子并得到谱的上界', 'Construct the operator and bound its spectrum'),
        given: t(
          '$h > 0$。乘积概率分布使每个 $v(x) \\in [-h, h]$ 几乎处处成立；$\\mathbb{Z}^2$ 可数，所以可同时要求所有坐标满足 $|v(x)| \\le h$。',
          'Assume $h > 0$. Each coordinate lies in $[-h, h]$ almost surely; countability of $\\mathbb{Z}^2$ gives a single full-measure event where $|v(x)| \\le h$ for every $x$.',
        ),
        claim: t(
          '$H_v$ 是有界自伴算子，$\\|H_v\\| \\le 4 + h$，因而 $\\sigma(H_v) \\subseteq [-4-h, 4+h] \\subset \\mathbb{R}$。',
          '$H_v$ is bounded and self-adjoint, with $\\|H_v\\| \\le 4 + h$. Hence $\\sigma(H_v) \\subseteq [-4-h, 4+h] \\subset \\mathbb{R}$.',
        ),
        because: t(
          '四个格点平移都是等距算子，范数至多 $1$；相反方向的平移互为伴随，所以邻接算子自伴且范数至多 $4$。实值乘法算子 $M_v$ 自伴，且 $\\sum |v(x)u(x)|^2 \\le h^2\\sum |u(x)|^2$ 给出 $\\|M_v\\| \\le h$。相加得到 $\\|H_v\\| \\le 4 + h$。自伴性使谱点为实数，而谱半径不超过算子范数，故每个谱点 $\\lambda$ 满足 $|\\lambda| \\le 4 + h$。',
          'Each of the four lattice shifts is an isometry of norm at most $1$. Opposite shifts are adjoints, so their sum is self-adjoint with norm at most $4$. Real multiplication $M_v$ is self-adjoint, and $\\sum |v(x)u(x)|^2 \\le h^2\\sum |u(x)|^2$ gives $\\|M_v\\| \\le h$. Thus $\\|H_v\\| \\le 4 + h$. Self-adjointness makes spectral points real, and the norm bound gives $|\\lambda| \\le 4 + h$ for each one.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '对每个 $x \\in \\mathbb{Z}^2$ 有 $\\Pr(|v(x)| \\le h) = 1$；可数交后，$\\Pr(\\forall x,\\ |v(x)| \\le h) = 1$。',
              'For each $x \\in \\mathbb{Z}^2$, $\\Pr(|v(x)| \\le h) = 1$; countable intersection gives $\\Pr(\\forall x,\\ |v(x)| \\le h) = 1$.',
            ),
            reason: t(
              '坐标服从 $[-h, h]$ 上的均匀分布，而格点集合可数，因此可以在同一个满测度事件上同时控制所有坐标。',
              'Each coordinate is uniform on $[-h, h]$, and the lattice is countable, so a single full-measure event controls all coordinates.',
            ),
          },
          {
            statement: t(
              '令 $T_e u(x) = u(x+e)$。$\\|T_e u\\| = \\|u\\|$，$T_e^* = T_{-e}$；故四邻居和的范数 $\\le 4$ 且自伴。',
              'Put $T_e u(x) = u(x+e)$. Then $\\|T_e u\\| = \\|u\\|$ and $T_e^* = T_{-e}$; the four-neighbor sum is self-adjoint with norm at most four.',
            ),
            reason: t(
              '平移是 $\\mathbb{Z}^2$ 的双射，重排平方和保持范数；相反方向的平移配对后等于自己的伴随。',
              'Translation bijects $\\mathbb{Z}^2$ and preserves the squared sum. Pairing opposite shifts makes their sum equal to its adjoint.',
            ),
          },
          {
            statement: t(
              '$\\|M_v u\\|^2 = \\sum_x |v(x)u(x)|^2 \\le h^2 \\sum_x |u(x)|^2$，故 $\\|M_v\\| \\le h$。',
              '$\\|M_v u\\|^2 = \\sum_x |v(x)u(x)|^2 \\le h^2 \\sum_x |u(x)|^2$, hence $\\|M_v\\| \\le h$.',
            ),
            reason: t(
              '逐项使用 $|v(x)| \\le h$；实值势又使乘法算子的伴随仍是它自己。',
              'Apply $|v(x)| \\le h$ termwise. Real-valued $v$ also makes the multiplication operator self-adjoint.',
            ),
          },
          {
            statement: t(
              '$H_v = \\sum_e T_e + M_v$，$\\|H_v\\| \\le 4 + h$；$\\lambda \\in \\sigma(H_v) \\implies \\lambda \\in \\mathbb{R}$ 且 $|\\lambda| \\le 4 + h$。',
              '$H_v = \\sum_e T_e + M_v$ and $\\|H_v\\| \\le 4 + h$; $\\lambda \\in \\sigma(H_v)$ implies $\\lambda \\in \\mathbb{R}$ and $|\\lambda| \\le 4 + h$.',
            ),
            reason: t(
              '算子范数的三角不等式给出 $4 + h$；自伴算子的谱为实数，且谱点模长不超过算子范数。',
              'The norm triangle inequality gives $4 + h$. A self-adjoint operator has real spectrum, with every spectral modulus bounded by its operator norm.',
            ),
          },
        ],
        next: t(
          '剩下的是反向包含：对区间中的每个 $\\lambda$，需要构造单位向量，使 $(H_v - \\lambda I)$ 的作用任意小。',
          'It remains to prove the reverse inclusion by finding unit vectors on which $H_v - \\lambda I$ is arbitrarily small for every $\\lambda$ in the interval.',
        ),
        evidence: {
          theorems: [
            'OAI.PlanarAnderson.ae_bounded',
            'OAI.PlanarAnderson.anderson_operator_exists_selfAdjoint',
            'OAI.PlanarAnderson.spectrum_subset_spectralInterval_of_norm_le',
          ],
          taskIds: ['ae_bounded', 'anderson_operator_exists_selfAdjoint', 'anderson_spectrum_subset'],
          source: { name: 'Submission.lean', line: 224, endLine: 245 },
        },
      },
      {
        id: 'simultaneous-boxes',
        title: t(
          '在同一个随机势中找到任意大的近常值方块',
          'Find arbitrarily large nearly constant boxes in one configuration',
        ),
        given: t(
          '给定 $c \\in [-h, h]$、$\\varepsilon > 0$ 和最小半边长 $N$，要求某个平移方块上的每个势值都满足 $|v(x) - c| < \\varepsilon$。',
          'Fix $c \\in [-h, h]$, $\\varepsilon > 0$ and a minimum half-side $N$. Seek a translated box on which every potential value satisfies $|v(x) - c| < \\varepsilon$.',
        ),
        claim: t(
          '几乎每个 $v$ 同时满足：对所有 $c$、$\\varepsilon$、$N$，都存在中心 $a$ 和 $n \\ge N$，使 $a + B_n$ 上 $|v(x) - c| < \\varepsilon$。',
          'Almost every $v$ has this property simultaneously for all $c$, $\\varepsilon$ and $N$: some $a$ and $n \\ge N$ satisfy $|v(x) - c| < \\varepsilon$ throughout $a + B_n$.',
        ),
        because: t(
          '单坐标落入 $(c - \\varepsilon, c + \\varepsilon) \\cap [-h, h]$ 的概率 $p > 0$。固定大小的方块有有限个坐标，因此全部落入的概率为 $p$ 的正整数次幂。选互不相交的平移方块，相关事件独立且概率和发散，Borel–Cantelli 给出事件无穷次发生。为避免对不可数个 $c$ 取交，先只对有理 $c$、有理 $\\varepsilon$ 和整数 $N$ 取可数交；再选离目标 $c$ 小于 $\\varepsilon/2$ 的有理数及小于 $\\varepsilon/2$ 的有理容差，用三角不等式得到所需任意实数参数。',
          'A coordinate lands in $(c - \\varepsilon, c + \\varepsilon) \\cap [-h, h]$ with probability $p > 0$. A finite box therefore has a positive probability $p$ raised to its number of sites. Disjoint translated boxes give independent events whose probabilities have divergent sum, so Borel–Cantelli yields infinitely many occurrences. First intersect only over rational centers, rational tolerances and integer $N$. For an arbitrary $c$, choose a rational center within $\\varepsilon/2$ and a rational tolerance below $\\varepsilon/2$; the triangle inequality extends the result to all real parameters.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$p = \\mathrm{length}((c - \\varepsilon, c + \\varepsilon) \\cap [-h, h])/(2h) > 0$。',
              '$p = \\mathrm{length}((c - \\varepsilon, c + \\varepsilon) \\cap [-h, h])/(2h) > 0$.',
            ),
            reason: t(
              '$h > 0$、$c \\in [-h, h]$、$\\varepsilon > 0$ 保证交集具有正长度，包括 $c$ 位于区间端点的情形。',
              'The assumptions $h > 0$, $c \\in [-h, h]$ and $\\varepsilon > 0$ ensure positive intersection length, including when $c$ is an endpoint.',
            ),
          },
          {
            statement: t(
              '固定半边长 $N$，整个方块的命中概率为 $q = p^{(2N+1)^2} > 0$。',
              'For half-side $N$, the probability that the whole box succeeds is $q = p^{(2N+1)^2} > 0$.',
            ),
            reason: t(
              '方块只有 $(2N+1)^2$ 个格点；各坐标独立，故联合概率是有限乘积。',
              'The box has $(2N+1)^2$ sites. Coordinate independence makes its success probability the finite product.',
            ),
          },
          {
            statement: t(
              '选无限多个互不相交的平移方块；相应事件独立，且 $\\sum_i q = \\infty$。',
              'Choose infinitely many disjoint translates; their events are independent and $\\sum_i q = \\infty$.',
            ),
            reason: t(
              '不同方块读取不相交的坐标，Borel–Cantelli 因而给出几乎处处有无穷多个命中方块。',
              'Disjoint boxes read disjoint coordinate sets. Borel–Cantelli therefore gives infinitely many successful boxes almost surely.',
            ),
          },
          {
            statement: t(
              "先对 $(c\', \\delta, N) \\in \\mathbb{Q} \\times \\mathbb{Q} \\times \\mathbb{N}$、$c\' \\in [-h, h]$、$\\delta > 0$ 的全部条件取可数交。",
              "First take the countable intersection over $(c\', \\delta, N) \\in \\mathbb{Q} \\times \\mathbb{Q} \\times \\mathbb{N}$ with $c\' \\in [-h, h]$ and $\\delta > 0$.",
            ),
            reason: t(
              '每个条件都有满测度，指标集可数，所以取交后仍有满测度，不需要对全部实数中心直接取交。',
              'Each condition has full measure and the indexing set is countable, so the intersection retains full measure without intersecting over all real centers.',
            ),
          },
          {
            statement: t(
              "对任意 $c, \\varepsilon$，选 $|c\' - c| < \\varepsilon/2$、$0 < \\delta < \\varepsilon/2$；于是 $|v(x) - c| \\le |v(x) - c\'| + |c\' - c| < \\varepsilon$。",
              "For arbitrary $c, \\varepsilon$, choose $|c\' - c| < \\varepsilon/2$ and $0 < \\delta < \\varepsilon/2$. Then $|v(x) - c| \\le |v(x) - c\'| + |c\' - c| < \\varepsilon$.",
            ),
            reason: t(
              "可在 $[-h, h]$ 内选有理 $c\'$ 逼近 $c$，再选有理 $\\delta$。前一行的同一个事件因此同时支持所有实数 $c$ 和正容差。",
              "Choose rational $c\'$ inside $[-h, h]$ near $c$ and a rational $\\delta$. The same event from the preceding line then handles every real $c$ and positive tolerance.",
            ),
          },
        ],
        next: t(
          '这些方块提供常势算子的局部模型；接下来先在真正的常势算子上计算近似特征向量的误差。',
          'These boxes supply local models of constant-potential operators. Next compute approximate eigenvectors for an actual constant potential.',
        ),
        evidence: {
          theorems: ['OAI.PlanarAnderson.constant_block_occurrence', 'OAI.PlanarAnderson.ae_blocks_simultaneous'],
          taskIds: ['constant_block_occurrence', 'ae_blocks_simultaneous'],
          source: { name: 'Submission.lean', line: 921, endLine: 942 },
        },
      },
      {
        id: 'truncated-plane-wave',
        title: t('把平面波截断，误差只留在边界', 'Truncate a plane wave so that only boundary error remains'),
        given: t(
          '对常势 $c$，取 $\\lambda \\in [c-4, c+4]$，令 $\\alpha = \\arccos((\\lambda - c)/4)$。在 $B_n$ 上设 $u_n(x) = \\exp(i\\alpha(x_1 + x_2))/(2n+1)$，方块外取 $0$。',
          'For constant $c$ and $\\lambda \\in [c-4, c+4]$, set $\\alpha = \\arccos((\\lambda - c)/4)$. On $B_n$ put $u_n(x) = \\exp(i\\alpha(x_1 + x_2))/(2n+1)$, and put it equal to $0$ outside.',
        ),
        claim: t(
          '$\\|u_n\\| = 1$，且 $n \\ge 1$ 时残差平方至多 $(16n + 8) \\cdot ((4 + |c| + |\\lambda|)/(2n+1))^2$，因此残差趋于 $0$。',
          '$\\|u_n\\| = 1$. For $n \\ge 1$ its squared residual is at most $(16n + 8) \\cdot ((4 + |c| + |\\lambda|)/(2n+1))^2$, so the residual tends to $0$.',
        ),
        because: t(
          '$B_n$ 有 $(2n+1)^2$ 个点，每个非零坐标模长为 $1/(2n+1)$，故范数平方为 $1$。未截断的平面波满足邻居和为 $4\\cos(\\alpha)$ 倍自身，而 $4\\cos(\\alpha) + c = \\lambda$，所以方块内部残差为 $0$。截断只影响 $B_{n+1} \\setminus B_{n-1}$ 的 $16n+8$ 个点，每点误差不超过 $(4 + |c| + |\\lambda|)/(2n+1)$；平方求和得出上界，分子线性、分母二次，故趋于 $0$。',
          'There are $(2n+1)^2$ sites in $B_n$, each with squared modulus $1/(2n+1)^2$, giving norm $1$. The untruncated wave has neighbor sum $4\\cos(\\alpha)$ times itself, and $4\\cos(\\alpha) + c = \\lambda$, so the residual vanishes in the interior. Truncation affects only the $16n+8$ sites in $B_{n+1} \\setminus B_{n-1}$. Bounding each error by $(4 + |c| + |\\lambda|)/(2n+1)$ and summing squares gives the displayed bound, which tends to $0$.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '令 $\\alpha = \\arccos((\\lambda - c)/4)$，则 $4\\cos\\alpha + c = \\lambda$。',
              'Set $\\alpha = \\arccos((\\lambda - c)/4)$; then $4\\cos\\alpha + c = \\lambda$.',
            ),
            reason: t(
              '$\\lambda \\in [c-4, c+4]$ 使 $\\arccos$ 的参数位于 $[-1, 1]$，所以 $\\cos(\\arccos t) = t$ 可在此使用。',
              'The interval assumption places the argument in $[-1, 1]$, where $\\cos(\\arccos t) = t$ applies.',
            ),
          },
          {
            statement: t(
              '$\\|u_n\\|^2 = (2n+1)^2 \\cdot (1/(2n+1))^2 = 1$。',
              '$\\|u_n\\|^2 = (2n+1)^2 \\cdot (1/(2n+1))^2 = 1$.',
            ),
            reason: t(
              '方块上的复指数模长均为一，方块外取零，因此平方范数就是格点数乘以归一化系数的平方。',
              'The complex exponentials have modulus one on the box and vanish outside it, so the squared norm is site count times the squared normalization factor.',
            ),
          },
          {
            statement: t(
              '未截断时 $\\sum_e u(x+e) = (2e^{i\\alpha} + 2e^{-i\\alpha})u(x) = 4\\cos\\alpha \\cdot u(x)$。',
              'Before truncation, $\\sum_e u(x+e) = (2e^{i\\alpha} + 2e^{-i\\alpha})u(x) = 4\\cos\\alpha \\cdot u(x)$.',
            ),
            reason: t(
              '两个正方向各增加相位 $\\alpha$，两个负方向各减少 $\\alpha$。因此内部格点的 $(H_c - \\lambda I)u_n$ 恰好为零。',
              'Each positive direction adds $\\alpha$ and each negative direction subtracts $\\alpha$. Consequently the residual $(H_c - \\lambda I)u_n$ vanishes at interior sites.',
            ),
          },
          {
            statement: t(
              '$n \\ge 1$ 时，残差支撑在 $B_{n+1} \\setminus B_{n-1}$，点数 $(2n+3)^2 - (2n-1)^2 = 16n + 8$。',
              'For $n \\ge 1$ the residual is supported in $B_{n+1} \\setminus B_{n-1}$, with $(2n+3)^2 - (2n-1)^2 = 16n + 8$ sites.',
            ),
            reason: t(
              '内部所有邻居仍在截断方块内；外部超过一层后所有相关坐标均为零。每点残差至多 $(4 + |c| + |\\lambda|)/(2n+1)$，平方求和后为 $O(1/n)$，从而残差趋零。',
              'Interior neighbors remain inside the truncation, and beyond one outer layer all relevant coordinates vanish. Each residual is bounded by $(4 + |c| + |\\lambda|)/(2n+1)$; summing its square gives $O(1/n)$, so the residual tends to zero.',
            ),
          },
        ],
        next: t(
          '先取 $n$ 足够大把这部分误差压到 $\\varepsilon/2$；再把向量移入第 2 步的近常值方块，使势的扰动贡献至多 $\\varepsilon/2$。',
          'Choose $n$ large enough that this residual is below $\\varepsilon/2$, then move the vector into a nearly constant box so that the potential perturbation contributes at most $\\varepsilon/2$.',
        ),
        evidence: {
          theorems: [
            'OAI.PlanarAnderson.cps_norm_unitVec',
            'OAI.PlanarAnderson.cps_leakage_norm_sq_le',
            'OAI.PlanarAnderson.cps_constant_approx',
          ],
          taskIds: ['finite_box_approx_eigenvector', 'constant-box-bridge'],
          source: { name: 'Submission.lean', line: 853, endLine: 874 },
        },
      },
      {
        id: 'box-perturbation',
        title: t('把常势近似转移到随机势上', 'Transfer the constant-potential approximation to the random operator'),
        given: t(
          '取 $n$ 足够大，且在 $a + B_n$ 上 $|v(x) - c| < \\varepsilon/2$。把上一步的单位向量平移到这个方块。',
          'Choose $n$ large enough and a box $a + B_n$ where $|v(x) - c| < \\varepsilon/2$. Translate the preceding unit vector to that box.',
        ),
        claim: t(
          '得到单位向量 $u$，满足 $\\|(H_v - \\lambda I)u\\| < \\varepsilon$。',
          'This gives a unit vector $u$ with $\\|(H_v - \\lambda I)u\\| < \\varepsilon$.',
        ),
        because: t(
          '$H_v - H_c$ 仅是乘法算子 $(v - c)$。$u$ 支持于该方块，故 $\\|(H_v - H_c)u\\|^2 = \\sum |v(x) - c|^2 |u(x)|^2 \\le (\\varepsilon/2)^2 \\|u\\|^2$。又 $(H_v - \\lambda I)u = (H_v - H_c)u + (H_c - \\lambda I)u$，两项范数分别至多 $\\varepsilon/2$ 和小于 $\\varepsilon/2$，三角不等式给出小于 $\\varepsilon$。平移是等距共轭，因此同一计算适用于任意中心 $a$。',
          '$H_v - H_c$ is multiplication by $v - c$. Since $u$ is supported in the box, $\\|(H_v - H_c)u\\|^2 = \\sum |v(x) - c|^2 |u(x)|^2 \\le (\\varepsilon/2)^2 \\|u\\|^2$. Decompose $(H_v - \\lambda I)u$ into this perturbation plus $(H_c - \\lambda I)u$. Their norms are at most $\\varepsilon/2$ and strictly below $\\varepsilon/2$, so the triangle inequality gives a residual below $\\varepsilon$. Translation is an isometric conjugation, making the argument valid at every center $a$.',
        ),
        dependsOn: ['bounded-self-adjoint', 'simultaneous-boxes', 'truncated-plane-wave'],
        derivation: [
          {
            statement: t(
              '把 $u_n$ 平移到 $a + B_n$ 得 $u$；$\\|u\\| = 1$，且 $\\operatorname{supp} u \\subseteq a + B_n$。',
              'Translate $u_n$ to $a + B_n$ to obtain $u$, with $\\|u\\| = 1$ and $\\operatorname{supp} u \\subseteq a + B_n$.',
            ),
            reason: t(
              '格点平移保持 $\\ell^2$ 范数，也保持常势算子的形式，故原来的常势残差界随向量一同平移。',
              'Lattice translation preserves the $\\ell^2$ norm and the constant-potential operator, so its residual estimate transfers with the vector.',
            ),
          },
          {
            statement: t(
              '$\\|(H_v - H_c)u\\|^2 = \\sum_{x \\in a + B_n} |v(x) - c|^2 |u(x)|^2 \\le (\\varepsilon/2)^2$。',
              '$\\|(H_v - H_c)u\\|^2 = \\sum_{x \\in a + B_n} |v(x) - c|^2 |u(x)|^2 \\le (\\varepsilon/2)^2$.',
            ),
            reason: t(
              '两算子的平移项抵消，只剩乘法 $v - c$；方块上的误差界及 $\\|u\\| = 1$ 控制整个平方和。',
              'The shift terms cancel, leaving multiplication by $v - c$. The box estimate and unit norm control the full squared sum.',
            ),
          },
          {
            statement: t(
              '$\\|(H_v - \\lambda I)u\\| \\le \\|(H_v - H_c)u\\| + \\|(H_c - \\lambda I)u\\| < \\varepsilon/2 + \\varepsilon/2 = \\varepsilon$。',
              '$\\|(H_v - \\lambda I)u\\| \\le \\|(H_v - H_c)u\\| + \\|(H_c - \\lambda I)u\\| < \\varepsilon/2 + \\varepsilon/2 = \\varepsilon$.',
            ),
            reason: t(
              '先用上一步把常势残差压到 $\\varepsilon/2$ 以下，再从同时成立的方块事件选取足够大的方块，使两类误差同时满足要求。',
              'First make the constant-potential residual strictly smaller than $\\varepsilon/2$, then select a sufficiently large box from the simultaneous event to meet both error requirements.',
            ),
          },
        ],
        next: t(
          '近常值方块可任意大、容差可任意小，所以对固定 $\\lambda$ 可依次令 $\\varepsilon = 1/(k+1)$，得到残差趋零的单位向量序列。',
          'Arbitrarily large boxes and arbitrarily small tolerances allow $\\varepsilon = 1/(k+1)$, producing a sequence of unit vectors with residual tending to $0$.',
        ),
        evidence: {
          theorems: [
            'OAI.PlanarAnderson.finite_box_approx_eigenvector_center0_uniform',
            'OAI.PlanarAnderson.finite_box_approx_eigenvector',
            'OAI.PlanarAnderson.nearConstant_sub_norm_le',
          ],
          taskIds: ['finite_box_approx_eigenvector'],
          source: { name: 'Submission.lean', line: 1125, endLine: 1146 },
        },
      },
      {
        id: 'spectral-lower-bound',
        title: t('用近似特征向量排除逆算子', 'Rule out an inverse using approximate eigenvectors'),
        given: t(
          '取任意 $\\lambda \\in [-4-h, 4+h]$，令 $c = \\max(-h, \\min(h, \\lambda))$。第 2 步的同时成立事件已经固定。',
          'Fix any $\\lambda \\in [-4-h, 4+h]$ and put $c = \\max(-h, \\min(h, \\lambda))$. Work on the simultaneous full-measure event from step 2.',
        ),
        claim: t(
          '$\\lambda \\in \\sigma(H_v)$，于是 $[-4-h, 4+h] \\subseteq \\sigma(H_v)$。',
          '$\\lambda \\in \\sigma(H_v)$, giving $[-4-h, 4+h] \\subseteq \\sigma(H_v)$.',
        ),
        because: t(
          '截取定义保证 $c \\in [-h, h]$ 且 $\\lambda \\in [c-4, c+4]$，所以第 3、4 步适用。对每个 $k$ 找到足够大的方块，得到 $\\|u_k\\| = 1$ 与 $\\|(H_v - \\lambda I)u_k\\| < 1/(k+1)$。若 $H_v - \\lambda I$ 有有界逆 $R$，则 $1 = \\|u_k\\| = \\|R(H_v - \\lambda I)u_k\\| \\le \\|R\\|/(k+1)$，右侧趋于 $0$，矛盾。因此 $\\lambda$ 必在谱内。',
          'Clamping gives $c \\in [-h, h]$ and $\\lambda \\in [c-4, c+4]$, so steps 3 and 4 apply. For each $k$ choose a sufficiently large box to obtain $\\|u_k\\| = 1$ and $\\|(H_v - \\lambda I)u_k\\| < 1/(k+1)$. If $H_v - \\lambda I$ had a bounded inverse $R$, then $1 = \\|u_k\\| = \\|R(H_v - \\lambda I)u_k\\| \\le \\|R\\|/(k+1)$, whose right-hand side tends to $0$. This contradiction places $\\lambda$ in the spectrum.',
        ),
        dependsOn: ['simultaneous-boxes', 'box-perturbation'],
        derivation: [
          {
            statement: t(
              '$c = \\max(-h, \\min(h, \\lambda))$：$\\lambda < -h$ 时 $c = -h$；$-h \\le \\lambda \\le h$ 时 $c = \\lambda$；$\\lambda > h$ 时 $c = h$。',
              'For $c = \\max(-h, \\min(h, \\lambda))$, one has $c = -h$ if $\\lambda < -h$, $c = \\lambda$ if $-h \\le \\lambda \\le h$, and $c = h$ if $\\lambda > h$.',
            ),
            reason: t(
              '这是截取公式的三个分支；结合 $-4-h \\le \\lambda \\le 4+h$，每一支都给出 $c \\in [-h, h]$ 和 $|\\lambda - c| \\le 4$。',
              'These are the three branches of the clamp. Together with $-4-h \\le \\lambda \\le 4+h$, each yields $c \\in [-h, h]$ and $|\\lambda - c| \\le 4$.',
            ),
          },
          {
            statement: t(
              '令 $\\varepsilon_k = 1/(k+1)$，选方块容差 $\\varepsilon_k/2$、半边长至少为 $\\max(k, N_k)$。',
              'Put $\\varepsilon_k = 1/(k+1)$, and choose a box of tolerance $\\varepsilon_k/2$ and half-side at least $\\max(k, N_k)$.',
            ),
            reason: t(
              '$N_k$ 是常势近似对误差 $\\varepsilon_k$ 要求的大小。方块事件同时允许任意最小大小与容差，因此这两项要求可共同实现。',
              '$N_k$ is the size threshold for the constant-potential approximation at error $\\varepsilon_k$. The box event permits any minimum size and tolerance, so both can be met together.',
            ),
          },
          {
            statement: t(
              '得到 $\\|u_k\\| = 1$，$0 \\le \\|(H_v - \\lambda I)u_k\\| < 1/(k+1) \\to 0$。',
              'Then $\\|u_k\\| = 1$ and $0 \\le \\|(H_v - \\lambda I)u_k\\| < 1/(k+1) \\to 0$.',
            ),
            reason: t(
              '逐次应用方块扰动结论，残差被同一个趋零数列夹住，所以得到所需的近似特征向量序列。',
              'Apply the box perturbation result at each $k$. The residuals are squeezed by a sequence tending to zero, giving the approximate eigenvectors.',
            ),
          },
          {
            statement: t(
              '若 $R = (H_v - \\lambda I)^{-1}$ 有界，则 $1 = \\|R(H_v - \\lambda I)u_k\\| \\le \\|R\\|/(k+1) \\to 0$，矛盾。',
              'If $R = (H_v - \\lambda I)^{-1}$ were bounded, then $1 = \\|R(H_v - \\lambda I)u_k\\| \\le \\|R\\|/(k+1) \\to 0$, a contradiction.',
            ),
            reason: t(
              '因此 $H_v - \\lambda I$ 不可逆，即 $\\lambda$ 在谱中；此结论适用于区间中的每个 $\\lambda$。',
              'Thus $H_v - \\lambda I$ is not invertible, placing $\\lambda$ in the spectrum for every $\\lambda$ in the interval.',
            ),
          },
        ],
        next: t(
          '这个反向包含和第 1 步的谱上界具有同一端点；将两个集合包含关系合并即可得到精确谱。',
          'This inclusion has exactly the endpoints of the upper bound in step 1. Combining them gives equality of the two sets.',
        ),
        evidence: {
          theorems: [
            'OAI.PlanarAnderson.spectrum_lower_of_blocks_pos',
            'OAI.PlanarAnderson.approx_eigenvalue_mem_spectrum',
            'OAI.PlanarAnderson.anderson_spectrum_lower',
          ],
          taskIds: ['spectrum_lower_of_blocks', 'approx_eigenvalue_mem_spectrum', 'anderson_spectrum_lower'],
          source: { name: 'Submission.lean', line: 1326, endLine: 1343 },
        },
      },
      {
        id: 'almost-sure-equality',
        title: t('在满测度事件上合并两侧包含', 'Combine both inclusions on a full-measure event'),
        given: t(
          '势处处有界和所有近常值方块存在这两个事件均为满测度；它们的交仍为满测度。',
          'The bounded-potential event and the simultaneous-box event both have full measure, and so does their intersection.',
        ),
        claim: t(
          '几乎处处存在 $H_v$，使 $H_v$ 满足给定格点公式、自伴，并且 $\\sigma(H_v) = \\{z \\in \\mathbb{C} : \\operatorname{Im} z = 0,\\ -4-h \\le \\operatorname{Re} z \\le 4+h\\}$。',
          'Almost surely there exists $H_v$ satisfying the lattice formula, self-adjointness and $\\sigma(H_v) = \\{z \\in \\mathbb{C} : \\operatorname{Im} z = 0,\\ -4-h \\le \\operatorname{Re} z \\le 4+h\\}$.',
        ),
        because: t(
          '在交事件中，先用有界势构造第 1 步的 $H_v$。上界证明给出 $\\sigma(H_v) \\subseteq I_h$；方块构造给出 $I_h \\subseteq \\sigma(H_v)$。集合的双向包含得到等式，并把同一个 $H_v$ 的格点公式和自伴性一并保留，最后正好得到原目标的存在量词和几乎处处量词。',
          'On the intersection event, construct $H_v$ from the bounded potential as in step 1. The upper argument gives $\\sigma(H_v) \\subseteq I_h$ and the box argument gives $I_h \\subseteq \\sigma(H_v)$. Antisymmetry of set inclusion yields equality while retaining the same operator, its lattice formula and self-adjointness, matching the existential and almost-sure quantifiers of the target.',
        ),
        dependsOn: ['bounded-self-adjoint', 'spectral-lower-bound'],
        derivation: [
          {
            statement: t(
              '令 $E = E_{\\mathrm{bounded}} \\cap E_{\\mathrm{boxes}}$，则 $\\Pr(E) = 1$。',
              'Let $E = E_{\\mathrm{bounded}} \\cap E_{\\mathrm{boxes}}$; then $\\Pr(E) = 1$.',
            ),
            reason: t(
              '两个补集都为零测集，有限并仍为零测集，故可在同一个事件上同时使用两条证明支线。',
              'Both complements have measure zero, as does their union, so both proof branches hold on the same event.',
            ),
          },
          {
            statement: t(
              '对 $v \\in E$，用有界势构造同一个 $H_v$，得到 $\\sigma(H_v) \\subseteq I_h$ 和 $I_h \\subseteq \\sigma(H_v)$。',
              'For $v \\in E$, construct one operator $H_v$ from the bounded potential, giving $\\sigma(H_v) \\subseteq I_h$ and $I_h \\subseteq \\sigma(H_v)$.',
            ),
            reason: t(
              '第一条包含来自算子范数，第二条来自该配置的近常值方块；两者使用同一个格点算子。',
              'The first inclusion comes from the norm bound, the second from nearly constant boxes of that configuration; both concern the same lattice operator.',
            ),
          },
          {
            statement: t(
              '$\\sigma(H_v) = I_h = \\{z : \\operatorname{Im} z = 0,\\ -4-h \\le \\operatorname{Re} z \\le 4+h\\}$。',
              '$\\sigma(H_v) = I_h = \\{z : \\operatorname{Im} z = 0,\\ -4-h \\le \\operatorname{Re} z \\le 4+h\\}$.',
            ),
            reason: t(
              '由集合双向包含得到相等，并保留构造时的格点公式与自伴性，装入原题的“几乎处处存在 $H$”结论。',
              'Two inclusions give set equality. Retain the lattice formula and self-adjointness from the construction to obtain the target almost-sure existence statement.',
            ),
          },
        ],
        next: t(
          '这闭合精确谱区间的证明；$h > 0$ 与独立均匀势的分布假设保留在最终结论中。',
          'This completes the exact spectral-interval result under the stated $h > 0$ and independent uniform-potential assumptions.',
        ),
        evidence: {
          theorems: [
            'OAI.PlanarAnderson.anderson_from_components',
            'OAI.PlanarAnderson.anderson_spectrum_ae_sorry_free',
            'OAI.PlanarAnderson.anderson_spectrum_ae',
          ],
          taskIds: ['anderson_from_components', 'anderson_spectrum_ae_sorry_free', 'anderson'],
          checkIds: ['check-1d66afce6974559d0595'],
          source: { name: 'Submission.lean', line: 1440, endLine: 1449 },
        },
      },
    ],
  },
  {
    recordId: 'openai_ising_finiteness',
    runId: 'f5737ab7-9d8d-4789-a18d-10cc5e6f7c6b',
    proofSha256: '9ae908672b96f937d19b4b2f6b74aa1952a57184e264e1a08c9a0bc847c2775a',
    title: t('用统一下界和零路径证明变分值有限', 'Prove finiteness using a uniform lower bound and the zero path'),
    strategy: t(
      '高斯递归保留有界区间，即使不额外证明离散模式收敛，也能控制 $P_f(q)$。零场给出所有候选的共同下界，场递归的代价抵消则让零路径成为有限候选，由此把变分下确界夹在两个实数之间。',
      'Gaussian recursion preserves bounded intervals and controls $P_f(q)$ without an extra convergence theorem for the discrete patterns. The zero field gives a common lower bound, while cancellation of the field-recursion costs makes the zero path a finite competitor, trapping the infimum between two real numbers.',
    ),
    stages: [
      {
        title: t('控制模式函数', 'Bound the pattern functional'),
        summary: t(
          '逐层保持 $|P_n| \\le K$，再按 limUnder 的收敛与回退两种分支得到统一实数界 $L \\le P_f(q) \\le U$。',
          'Preserve $|P_n| \\le K$ through every layer, then handle the convergent and fallback branches of limUnder to obtain uniform real bounds $L \\le P_f(q) \\le U$.',
        ),
        stepIds: ['uniform-gaussian-bound', 'limunder-finite-bounds'],
      },
      {
        title: t('建立熵项的两侧依据', 'Establish the entropy bounds'),
        summary: t(
          '零场使 $S(q) \\ge 0$；另用高斯矩母函数与 Jensen 逐层估计场递归，得到任意场的 $R(h) \\le 0$。',
          'The zero field gives $S(q) \\ge 0$. Separately, Gaussian exponential moments and Jensen bound each recursion layer, proving $R(h) \\le 0$ for every field.',
        ),
        stepIds: ['entropy-nonnegative', 'field-recursion-upper'],
      },
      {
        title: t('夹住变分下确界', 'Bound the variational infimum'),
        summary: t(
          '在零路径上两条熵估计汇合为 $S(0) = 0$；结合 $\\alpha \\ge 0$，得到 $\\alpha L \\le V \\le \\alpha U$，排除正负无穷。',
          'At the zero path the entropy estimates give $S(0) = 0$. With $\\alpha \\ge 0$, they imply $\\alpha L \\le V \\le \\alpha U$ and exclude both infinities.',
        ),
        stepIds: ['zero-path-competitor', 'finite-extended-infimum'],
      },
    ],
    goal: t(
      '设 $\\alpha \\ge 0$，$f : \\mathbb{R} \\to \\mathbb{R}$ 连续且有界。证明已定义的扩展实数变分值 $V = \\inf_q [\\alpha P_f(q) + S(q)]$ 等于某个实数 $p$，因而既不是 $+\\infty$ 也不是 $-\\infty$。',
      'For $\\alpha \\ge 0$ and continuous bounded $f : \\mathbb{R} \\to \\mathbb{R}$, prove that the defined extended-real variational value $V = \\inf_q [\\alpha P_f(q) + S(q)]$ equals a real number $p$, excluding both $+\\infty$ and $-\\infty$.',
    ),
    notation: t(
      '$Z$ 为标准高斯。$G_{s,d}U(x) = \\log \\mathbb{E}\\exp(d U(x + \\sqrt{s}Z))/d$（$d \\ne 0$），$d = 0$ 时为 $\\mathbb{E}[U(x + \\sqrt{s}Z)]$。$P_f(q) = \\mathrm{limUnder}_n\\ P_n(f, q)$，$S$ 为场阶梯函数给出的上确界。',
      '$Z$ is standard Gaussian. $G_{s,d}U(x) = \\log \\mathbb{E}\\exp(d U(x + \\sqrt{s}Z))/d$ for $d \\ne 0$, and $\\mathbb{E}[U(x + \\sqrt{s}Z)]$ for $d = 0$. Define $P_f(q) = \\mathrm{limUnder}_n\\ P_n(f, q)$; $S$ is the supremum over field steps.',
    ),
    steps: [
      {
        id: 'uniform-gaussian-bound',
        title: t('高斯变换逐层保留统一有界性', 'Preserve the uniform bound through each Gaussian transform'),
        given: t(
          '选 $K$ 使所有 $x$ 满足 $|f(x)| \\le K$，因此 $K \\ge 0$。每个离散模式 $P_n(f, q)$ 都由有限次 $G_{s,d}$ 递归作用于 $f$ 后在 $0$ 处取值得到。',
          'Choose $K$ with $|f(x)| \\le K$ for all $x$, so $K \\ge 0$. Each discrete pattern $P_n(f, q)$ is obtained by finitely many transforms $G_{s,d}$ applied to $f$, then evaluated at $0$.',
        ),
        claim: t(
          '若 $|U| \\le K$，则 $|G_{s,d}U| \\le K$；沿有限递归归纳，得到对所有 $q, n$ 都有 $|P_n(f, q)| \\le K$。',
          'If $|U| \\le K$, then $|G_{s,d}U| \\le K$. Induction through the finite recursion gives $|P_n(f, q)| \\le K$ for every $q$ and $n$.',
        ),
        because: t(
          '$d = 0$ 时，对 $-K \\le U \\le K$ 取高斯平均即可。$d \\ne 0$ 时，$dU$ 位于 $[-|d|K, |d|K]$，故其指数的平均也介于 $e^{-|d|K}$ 和 $e^{|d|K}$；取对数得到 $|\\log \\mathbb{E}[e^{dU}]| \\le |d|K$，再除以 $d$，得到同一绝对值界。每一层都把取值区间 $[-K, K]$ 送回自身，因此层数和路径 $q$ 不改变上界。',
          'For $d = 0$, average the inequalities $-K \\le U \\le K$. For $d \\ne 0$, $dU$ lies between $-|d|K$ and $|d|K$, so its exponential average lies between $e^{-|d|K}$ and $e^{|d|K}$. Taking logarithms gives $|\\log \\mathbb{E}[e^{dU}]| \\le |d|K$, and division by $d$ gives the same absolute bound. Each layer preserves $[-K, K]$, so the bound is independent of both the number of layers and $q$.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$d = 0$ 时，$-K \\le U \\le K \\implies -K \\le \\mathbb{E}[U(x + \\sqrt{s}Z)] \\le K$。',
              'For $d = 0$, $-K \\le U \\le K$ implies $-K \\le \\mathbb{E}[U(x + \\sqrt{s}Z)] \\le K$.',
            ),
            reason: t(
              '高斯测度的总质量为一，对上下常数取积分不改变它们的数值。',
              'The Gaussian measure has total mass one, so integrating the bounding constants leaves them unchanged.',
            ),
          },
          {
            statement: t(
              '$d \\ne 0$ 时，$e^{-|d|K} \\le e^{d U(x + \\sqrt{s}Z)} \\le e^{|d|K}$。',
              'For $d \\ne 0$, $e^{-|d|K} \\le e^{d U(x + \\sqrt{s}Z)} \\le e^{|d|K}$.',
            ),
            reason: t(
              '$|U| \\le K$ 给出 $|dU| \\le |d|K$，再用指数函数单调性；在可测分支中，期望仍位于同一正区间。',
              'The bound $|U| \\le K$ gives $|dU| \\le |d|K$, then monotonicity of $\\exp$ gives the displayed bounds. In the measurable branch, the expectation stays in this positive interval.',
            ),
          },
          {
            statement: t(
              '$|\\log \\mathbb{E}[e^{dU}]| \\le |d|K$，所以 $|\\log \\mathbb{E}[e^{dU}]/d| \\le K$。',
              '$|\\log \\mathbb{E}[e^{dU}]| \\le |d|K$, hence $|\\log \\mathbb{E}[e^{dU}]/d| \\le K$.',
            ),
            reason: t(
              '对正期望取单调的 $\\log$，再除以 $|d| > 0$；源码另处理积分的非可测分支，此时定义值为 $0$，仍满足同一界。',
              'Take the monotone logarithm of the positive expectation and divide by $|d| > 0$. The source also handles the nonmeasurable-integral branch: its defined value is zero and satisfies the same bound.',
            ),
          },
          {
            statement: t(
              '每一层把 $[-K, K]$ 送回自身 $\\implies |P_n(f, q)| \\le K$，对全部 $n, q$ 成立。',
              'Every layer maps $[-K, K]$ back into itself, hence $|P_n(f, q)| \\le K$ for all $n, q$.',
            ),
            reason: t(
              '从 $|f| \\le K$ 出发对有限 foldr 列表归纳；不论路径产生多少层、采用哪些参数，归纳上界都不变。',
              'Induct over the finite foldr list starting with $|f| \\le K$. The bound is unchanged by the number of layers or the parameters produced by the path.',
            ),
          },
        ],
        next: t(
          '这给出所有离散序列的共同有界区间；下一步按照 limUnder 的实际定义，把它变为 $P_f(q)$ 的统一有限界。',
          'This bounds every discrete sequence uniformly. Next use the actual definition of limUnder to obtain common finite bounds for $P_f(q)$.',
        ),
        evidence: {
          theorems: [
            'OAI.IsingPerceptron.gaussianTransform_abs_le',
            'OAI.IsingPerceptron.foldr_gaussianTransform_abs_le',
            'OAI.IsingPerceptron.uniformPattern_abs_le',
          ],
          taskIds: ['gaussian-transform-bound', 'uniformPattern-bound'],
          source: { name: 'Submission.lean', line: 235, endLine: 253 },
        },
      },
      {
        id: 'limunder-finite-bounds',
        title: t('分别处理序列收敛与回退值', 'Handle convergence and the fallback value separately'),
        given: t(
          '$P_f(q)$ 使用 Filter.limUnder。令 $c$ 为该定义在序列不收敛时采用的固定实数；定义 $L = \\min(-K, c)$，$U = \\max(K, c)$。',
          '$P_f(q)$ uses Filter.limUnder. Let $c$ be its fixed real fallback for a sequence with no limit. Put $L = \\min(-K, c)$ and $U = \\max(K, c)$.',
        ),
        claim: t(
          '对每条路径 $q$，$L \\le P_f(q) \\le U$；这里 $L$、$U$ 都是与 $q$ 无关的有限实数。',
          'For every path $q$, $L \\le P_f(q) \\le U$, with finite real $L$ and $U$ independent of $q$.',
        ),
        because: t(
          '若 $P_n(f, q)$ 收敛到 $x$，则上一层的 $-K \\le P_n \\le K$ 通过极限得到 $-K \\le x \\le K$，且 limUnder 等于 $x$，所以 $L \\le x \\le U$。若没有极限，源码中的 limUnder_of_not_tendsto 给出 $P_f(q) = c$，而 $L \\le c \\le U$ 按定义成立。这两种情形穷尽所有序列，无须另行假设离散模式收敛。',
          'If $P_n(f, q)$ converges to $x$, its bounds pass to the limit, giving $-K \\le x \\le K$, and limUnder equals $x$. Thus $L \\le x \\le U$. If no limit exists, limUnder_of_not_tendsto gives $P_f(q) = c$, and $L \\le c \\le U$ holds by definition. These cases cover every sequence without requiring an additional convergence theorem.',
        ),
        dependsOn: ['uniform-gaussian-bound'],
        derivation: [
          {
            statement: t(
              '若存在 $x$ 使 $P_n(f, q) \\to x$，则 $-K \\le x \\le K$，且 $P_f(q) = x$。',
              'If $P_n(f, q) \\to x$ for some $x$, then $-K \\le x \\le K$ and $P_f(q) = x$.',
            ),
            reason: t(
              '所有项的闭区间界随极限保留；有极限时 limUnder 等于该极限。',
              'Closed interval bounds pass to the limit, and limUnder equals that limit when it exists.',
            ),
          },
          {
            statement: t(
              '若不存在极限，则 $P_f(q) = c$，其中 $c = \\mathrm{Classical.choice}(\\mathrm{Nonempty}\\ \\mathbb{R})$ 固定不变。',
              'If no limit exists, $P_f(q) = c$, where $c = \\mathrm{Classical.choice}(\\mathrm{Nonempty}\\ \\mathbb{R})$ is fixed.',
            ),
            reason: t(
              '这是当前 limUnder 在无极限分支的定义；$c$ 与 $q$ 无关，但这里不把它假定为零。',
              'This is the current definition of limUnder in its no-limit branch. The value is independent of $q$ and is not assumed to be zero.',
            ),
          },
          {
            statement: t(
              '$L = \\min(-K, c) \\le P_f(q) \\le \\max(K, c) = U$。',
              '$L = \\min(-K, c) \\le P_f(q) \\le \\max(K, c) = U$.',
            ),
            reason: t(
              '第一分支落在 $[-K, K]$，第二分支等于 $c$；扩大端点到 $L$、$U$ 就同时覆盖两种情形。',
              'The first branch lies in $[-K, K]$ and the second equals $c$. Enlarging the endpoints to $L, U$ covers both cases.',
            ),
          },
        ],
        next: t(
          '由于 $\\alpha \\ge 0$，可将此界乘以 $\\alpha$。还需要 $S(q) \\ge 0$ 才能得到每个变分候选值的共同下界 $\\alpha L$。',
          'Since $\\alpha \\ge 0$, multiply these bounds by $\\alpha$. A lower bound $S(q) \\ge 0$ will then give the common candidate-value lower bound $\\alpha L$.',
        ),
        evidence: {
          theorems: ['OAI.IsingPerceptron.limUnder_bounds'],
          taskIds: ['limunder-pattern'],
          source: { name: 'Submission.lean', line: 873, endLine: 888 },
        },
      },
      {
        id: 'entropy-nonnegative',
        title: t('把零场放入上确界，得到熵项非负', 'Insert the zero field into the supremum to bound entropy below'),
        given: t(
          '$S(q) = \\sup_h [R(h) + \\frac{1}{2}\\int h(u)q(u)\\,du]$，上确界遍历合法的非负单调场阶梯函数。',
          '$S(q) = \\sup_h [R(h) + \\frac{1}{2}\\int h(u)q(u)\\,du]$, over admissible nonnegative monotone field steps.',
        ),
        claim: t(
          '对每个 $q$，都有 $S(q) \\ge 0$。于是 $\\alpha P_f(q) + S(q) \\ge \\alpha L$。',
          'For every $q$, $S(q) \\ge 0$, and consequently $\\alpha P_f(q) + S(q) \\ge \\alpha L$.',
        ),
        because: t(
          '选取只有一个分段且场值为 $0$ 的合法场 $h_0$。它的所有方差增量都是 $0$，终端函数为 $\\log\\cosh(x)$；递归在 $x = 0$ 处取值为 $\\log\\cosh(0) = 0$。积分项也因为 $h_0 = 0$ 而等于 $0$。所以定义 $S(q)$ 的候选集合中有数值 $0$，上确界至少为 $0$；再结合 $\\alpha P_f(q) \\ge \\alpha L$ 即得共同下界。',
          'Choose the admissible one-level field $h_0$ with value $0$. Its variance increments vanish and its terminal function is $\\log\\cosh(x)$, giving $R(h_0) = \\log\\cosh(0) = 0$. The integral term also vanishes because $h_0 = 0$. Thus $0$ is one candidate in the supremum defining $S(q)$, so $S(q) \\ge 0$. Combining this with $\\alpha P_f(q) \\ge \\alpha L$ gives the common lower bound.',
        ),
        dependsOn: ['limunder-finite-bounds'],
        derivation: [
          {
            statement: t(
              '取只有一个分段、场值为 $0$ 的 $h_0$；则 $\\mathrm{stepFunction}(h_0) = 0$，所有方差增量为 $0$。',
              'Choose the one-level field $h_0$ of value zero. Then $\\mathrm{stepFunction}(h_0) = 0$ and all variance increments vanish.',
            ),
            reason: t(
              '零场非负且单调，满足 FieldStep 的要求，因而可作为定义熵项的合法候选。',
              'The zero field is nonnegative and monotone, so it satisfies FieldStep and is an admissible candidate for the entropy supremum.',
            ),
          },
          {
            statement: t(
              '$R(h_0) + \\frac{1}{2}\\int h_0 q = \\log\\cosh(0) + 0 = 0$；故 $S(q) \\ge 0$。',
              '$R(h_0) + \\frac{1}{2}\\int h_0 q = \\log\\cosh(0) + 0 = 0$; hence $S(q) \\ge 0$.',
            ),
            reason: t(
              '零方差与零参数的递归不改变终端函数在 $0$ 的值，积分项也恒为零；上确界不小于这个候选。',
              'The zero-variance, zero-parameter recursion retains the terminal value at zero, and the integral vanishes. The supremum is at least this candidate.',
            ),
          },
          {
            statement: t(
              '$\\alpha P_f(q) + S(q) \\ge \\alpha L + 0 = \\alpha L$。',
              '$\\alpha P_f(q) + S(q) \\ge \\alpha L + 0 = \\alpha L$.',
            ),
            reason: t(
              '$\\alpha \\ge 0$ 使乘法保持 $P_f(q) \\ge L$ 的方向；再加上非负熵项即可得到与 $q$ 无关的下界。',
              'Since $\\alpha \\ge 0$, multiplication preserves $P_f(q) \\ge L$. Adding the nonnegative entropy gives a lower bound independent of $q$.',
            ),
          },
        ],
        next: t(
          '共同下界排除变分值为 $-\\infty$。要排除 $+\\infty$，只需找一条路径使熵项有有限上界；接下来选 $q = 0$。',
          'The common lower bound excludes $-\\infty$. To exclude $+\\infty$, it suffices to find one path with a finite entropy upper bound; the next steps use $q = 0$.',
        ),
        evidence: {
          theorems: [
            'OAI.IsingPerceptron.fieldRecursion_isingEntropyWitnessFieldStep',
            'OAI.IsingPerceptron.isingEntropy_nonneg',
          ],
          taskIds: ['entropy-nonneg'],
          source: { name: 'Submission.lean', line: 281, endLine: 299 },
        },
      },
      {
        id: 'field-recursion-upper',
        title: t('逐层累计高斯代价，再与终端惩罚抵消', 'Accumulate Gaussian costs and cancel the terminal penalty'),
        given: t(
          '对任意场 $h$，设最后场值为 $W \\ge 0$。方差增量 $s_i \\ge 0$ 且 $\\sum s_i = W$，分割点 $d_i \\in [0, 1]$；终端函数为 $\\log\\cosh(x) - W/2$。',
          'For a field $h$, let its final value be $W \\ge 0$. Its variance increments satisfy $s_i \\ge 0$ and $\\sum s_i = W$, and its partition values satisfy $d_i \\in [0, 1]$. The terminal function is $\\log\\cosh(x) - W/2$.',
        ),
        claim: t(
          '每层最多增加 $s_i/2$，故整个场递归满足 $R(h) \\le \\log\\cosh(0) - W/2 + \\sum s_i/2 = 0$。',
          'Each layer adds at most $s_i/2$, so the full recursion satisfies $R(h) \\le \\log\\cosh(0) - W/2 + \\sum s_i/2 = 0$.',
        ),
        because: t(
          '若 $U(x) \\le \\log\\cosh(x) + b$，高斯恒等式 $\\mathbb{E}\\cosh(x + \\sqrt{s}Z) = e^{s/2}\\cosh(x)$ 给出下一层上界。$d > 0$ 时利用 $t \\mapsto t^d$ 在 $0 < d \\le 1$ 下的凹性，$\\mathbb{E}[\\cosh(\\cdot)^d] \\le (\\mathbb{E}\\cosh(\\cdot))^d$，再取 $\\log/d$；$d = 0$ 时用 $\\mathbb{E}\\log\\cosh \\le \\log\\mathbb{E}\\cosh$。两者都给 $G_{s,d}U \\le \\log\\cosh + b + s/2$。沿各层归纳，从 $b = -W/2$ 开始；增量和的望远镜相消给出 $\\sum s_i = W$，在 $x = 0$ 处恰好抵消。',
          'If $U(x) \\le \\log\\cosh(x) + b$, use $\\mathbb{E}\\cosh(x + \\sqrt{s}Z) = e^{s/2}\\cosh(x)$. For $d > 0$, concavity of $t \\mapsto t^d$ for $0 < d \\le 1$ gives $\\mathbb{E}[\\cosh(\\cdot)^d] \\le (\\mathbb{E}\\cosh(\\cdot))^d$; then take $\\log/d$. For $d = 0$, use $\\mathbb{E}\\log\\cosh \\le \\log\\mathbb{E}\\cosh$. Both yield $G_{s,d}U \\le \\log\\cosh + b + s/2$. Induct through the layers starting from $b = -W/2$. The increments telescope to $W$, so their total cost cancels the penalty at $x = 0$.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: t(
              '$\\mathbb{E}[e^{tZ}] = e^{t^2/2} \\implies \\mathbb{E}[\\cosh(x + \\sqrt{s}Z)] = e^{s/2}\\cosh x$。',
              '$\\mathbb{E}[e^{tZ}] = e^{t^2/2}$ implies $\\mathbb{E}[\\cosh(x + \\sqrt{s}Z)] = e^{s/2}\\cosh x$.',
            ),
            reason: t(
              '把 $\\cosh$ 写成两个指数之和的一半，分别用 $t = \\sqrt{s}$ 与 $t = -\\sqrt{s}$ 的高斯矩母函数。这里 $s \\ge 0$，有限的指数矩也保证 $\\cosh$ 项可积。',
              'Write $\\cosh$ as half the sum of two exponentials and use the Gaussian moment-generating function at $t = \\sqrt{s}$ and $t = -\\sqrt{s}$, with $s \\ge 0$. These finite exponential moments also ensure integrability of the $\\cosh$ term.',
            ),
          },
          {
            statement: t(
              '$0 < d \\le 1$ 时，$\\mathbb{E}[\\cosh(Y)^d] \\le (\\mathbb{E}[\\cosh(Y)])^d$，其中 $Y = x + \\sqrt{s}Z$。',
              'For $0 < d \\le 1$, $\\mathbb{E}[\\cosh(Y)^d] \\le (\\mathbb{E}[\\cosh(Y)])^d$, where $Y = x + \\sqrt{s}Z$.',
            ),
            reason: t(
              '正数上的 $t \\mapsto t^d$ 为凹函数，Jensen 不等式给出此方向；再取 $\\log/d$，得到上界 $\\log\\cosh x + s/2$。',
              'The function $t \\mapsto t^d$ is concave on positive reals, so Jensen gives this direction. Taking $\\log/d$ yields the bound $\\log\\cosh x + s/2$.',
            ),
          },
          {
            statement: t(
              '$d = 0$ 时，$\\mathbb{E}[\\log\\cosh(Y)] \\le \\log\\mathbb{E}[\\cosh(Y)] = \\log\\cosh x + s/2$。',
              'For $d = 0$, $\\mathbb{E}[\\log\\cosh(Y)] \\le \\log\\mathbb{E}[\\cosh(Y)] = \\log\\cosh x + s/2$.',
            ),
            reason: t(
              '此时直接用 $\\log$ 的凹性。加上已有的常数 $b$ 后，两种参数情形都给 $G_{s,d}U \\le \\log\\cosh + b + s/2$。',
              'Use concavity of $\\log$ directly. Including the existing constant $b$ gives $G_{s,d}U \\le \\log\\cosh + b + s/2$ in both parameter cases.',
            ),
          },
          {
            statement: t(
              '$\\sum_i s_i = h_0 + (h_1 - h_0) + \\dots + (h_{\\mathrm{last}} - h_{\\mathrm{prev}}) = W$。',
              '$\\sum_i s_i = h_0 + (h_1 - h_0) + \\dots + (h_{\\mathrm{last}} - h_{\\mathrm{prev}}) = W$.',
            ),
            reason: t(
              'FieldStep 的非负单调性保证每个 $s_i \\ge 0$；有限差分逐项抵消，只留下末值 $W$。分割点同时保证 $0 \\le d_i \\le 1$。',
              'Nonnegativity and monotonicity of FieldStep give $s_i \\ge 0$. The finite differences telescope to $W$, and the partition gives $0 \\le d_i \\le 1$.',
            ),
          },
          {
            statement: t(
              '$R(h) \\le \\log\\cosh(0) - W/2 + \\sum_i s_i/2 = 0 - W/2 + W/2 = 0$。',
              '$R(h) \\le \\log\\cosh(0) - W/2 + \\sum_i s_i/2 = 0 - W/2 + W/2 = 0$.',
            ),
            reason: t(
              '每层的 $s_i/2$ 上界相加，恰与终端惩罚 $W/2$ 抵消。终端函数可测且不低于 $-W/2$；源码归纳同时保留可测性和下界，它们与 $\\cosh$ 上界一起保证每层期望及 Jensen 所需的可积性。',
              'The layer bounds $s_i/2$ add and exactly cancel the terminal penalty $W/2$. The terminal function is measurable and bounded below by $-W/2$. The source induction retains measurability and this lower bound; together with the $\\cosh$ upper bound they ensure the integrability needed for each expectation and Jensen step.',
            ),
          },
        ],
        next: t(
          '在零路径 $q_0$ 上，$S(q_0)$ 的积分项全为 $0$，所以上述对任意 $h$ 的 $R(h) \\le 0$ 将使整个上确界至多为 $0$。',
          'For the zero path $q_0$, every integral term in $S(q_0)$ vanishes. The bound $R(h) \\le 0$ for every $h$ will therefore bound the entire supremum by $0$.',
        ),
        evidence: {
          theorems: [
            'OAI.IsingPerceptron.gaussianTransform_step_upper',
            'OAI.IsingPerceptron.fold_gaussianTransform_bounds',
            'OAI.IsingPerceptron.sum_increments_eq',
            'OAI.IsingPerceptron.fieldRecursion_le_zero',
          ],
          taskIds: ['field-recursion-upper'],
          source: { name: 'Submission.lean', line: 826, endLine: 840 },
        },
      },
      {
        id: 'zero-path-competitor',
        title: t('零路径给出一个有限候选值', 'Use the zero path as a finite competitor'),
        given: t(
          '令 $q_0(u) = 0$，它满足路径单调性及 $0 \\le q_0 \\le 1$。已知任意 $q$ 的 $S(q) \\ge 0$，以及任意场 $h$ 的 $R(h) \\le 0$。',
          'Let $q_0(u) = 0$, an admissible monotone path with values in $[0, 1]$. We have $S(q) \\ge 0$ for every $q$ and $R(h) \\le 0$ for every field $h$.',
        ),
        claim: t(
          '$S(q_0) = 0$；因此 $\\alpha P_f(q_0) + S(q_0) = \\alpha P_f(q_0) \\le \\alpha U$，是一个有限的变分候选值。',
          '$S(q_0) = 0$. Hence $\\alpha P_f(q_0) + S(q_0) = \\alpha P_f(q_0) \\le \\alpha U$ is a finite variational candidate.',
        ),
        because: t(
          '$q_0$ 的代表函数几乎处处为 $0$，故对每个 $h$，$\\int h(u)q_0(u)\\,du = 0$。于是 $S(q_0) = \\sup_h R(h) \\le 0$；第 3 步又给出 $S(q_0) \\ge 0$，故等于 $0$。再把第 2 步的 $P_f(q_0) \\le U$ 乘以非负 $\\alpha$，便得到该候选值的有限上界。',
          'The representative of $q_0$ is $0$ almost everywhere, so $\\int h(u)q_0(u)\\,du = 0$ for every $h$. Thus $S(q_0) = \\sup_h R(h) \\le 0$, while step 3 gives $S(q_0) \\ge 0$; hence $S(q_0) = 0$. Multiplying $P_f(q_0) \\le U$ from step 2 by $\\alpha \\ge 0$ gives the finite upper bound for this candidate.',
        ),
        dependsOn: ['limunder-finite-bounds', 'entropy-nonnegative', 'field-recursion-upper'],
        derivation: [
          {
            statement: t(
              '$q_0 = 0 \\implies$ 对每个 $h$，$\\int h(u)q_0(u)\\,du = 0$。',
              '$q_0 = 0$ implies $\\int h(u)q_0(u)\\,du = 0$ for every $h$.',
            ),
            reason: t(
              '零函数满足单调性和 $[0, 1]$ 取值要求，其等价类代表几乎处处为零，所以积分消失。',
              'The zero function is monotone with values in $[0, 1]$, and its equivalence-class representative is zero almost everywhere, making the integral vanish.',
            ),
          },
          {
            statement: t(
              '$S(q_0) = \\sup_h R(h) \\le 0$，而 $S(q_0) \\ge 0$；故 $S(q_0) = 0$。',
              '$S(q_0) = \\sup_h R(h) \\le 0$, while $S(q_0) \\ge 0$; hence $S(q_0) = 0$.',
            ),
            reason: t(
              '上界使用任意 $h$ 的场递归界，下界使用零场候选。两条证明支线在这个零路径处汇合。',
              'The upper bound uses the field-recursion estimate for every $h$; the lower bound uses the zero-field candidate. These branches meet at the zero path.',
            ),
          },
          {
            statement: t(
              '$\\alpha P_f(q_0) + S(q_0) = \\alpha P_f(q_0) \\le \\alpha U < +\\infty$。',
              '$\\alpha P_f(q_0) + S(q_0) = \\alpha P_f(q_0) \\le \\alpha U < +\\infty$.',
            ),
            reason: t(
              '$P_f(q_0) \\le U$ 且 $\\alpha \\ge 0$，所以该合法路径提供一个具有有限上界的候选值。',
              'The bound $P_f(q_0) \\le U$ and $\\alpha \\ge 0$ give a finite upper bound for this admissible candidate.',
            ),
          },
        ],
        next: t(
          '下确界不大于任意候选值，尤其不大于这个零路径候选值；与第 3 步的共同下界合并，就能把 $V$ 夹在两个实数之间。',
          'The infimum is no larger than this zero-path candidate. Combine that upper bound with the common lower bound from step 3 to place $V$ between real numbers.',
        ),
        evidence: {
          theorems: ['OAI.IsingPerceptron.zeroPath_integral', 'OAI.IsingPerceptron.isingEntropy_zeroPath_le_zero'],
          taskIds: ['zero-path-upper'],
          source: { name: 'Submission.lean', line: 855, endLine: 872 },
        },
      },
      {
        id: 'finite-extended-infimum',
        title: t('用两侧实数界排除扩展无穷', 'Exclude both extended infinities using real bounds'),
        given: t(
          '每个候选值都至少为 $\\alpha L$，而零路径的候选值至多为 $\\alpha U$；$L = \\min(-K, c)$，$U = \\max(K, c)$。',
          'Every candidate is at least $\\alpha L$, and the zero-path candidate is at most $\\alpha U$, where $L = \\min(-K, c)$ and $U = \\max(K, c)$.',
        ),
        claim: t(
          '在扩展实数中有 $\\alpha L \\le V \\le \\alpha U$，因此存在 $p \\in \\mathbb{R}$，使 $V = (p : \\mathrm{EReal})$。',
          'In the extended reals, $\\alpha L \\le V \\le \\alpha U$. Therefore there exists $p \\in \\mathbb{R}$ with $V = (p : \\mathrm{EReal})$.',
        ),
        because: t(
          '对所有 $q$ 的共同下界通过 le_iInf 传递给下确界，得到 $\\alpha L \\le V$。另一方面，$V \\le \\alpha P_f(q_0) + S(q_0) \\le \\alpha U$。$\\alpha L$、$\\alpha U$ 都是有限实数：若 $V = -\\infty$ 会违反第一条不等式；若 $V = +\\infty$ 会违反第二条。排除这两端后，扩展实数的 toReal 再嵌入等于原值，取 $p = V.\\mathrm{toReal}$ 即可。',
          'The common lower bound passes to the infimum, giving $\\alpha L \\le V$. Conversely $V \\le \\alpha P_f(q_0) + S(q_0) \\le \\alpha U$. Both endpoints are finite real numbers: $V = -\\infty$ contradicts the lower bound, while $V = +\\infty$ contradicts the upper bound. After excluding those cases, embedding $V.\\mathrm{toReal}$ back into the extended reals returns $V$; take $p = V.\\mathrm{toReal}$.',
        ),
        dependsOn: ['entropy-nonnegative', 'zero-path-competitor'],
        derivation: [
          {
            statement: t(
              '$\\forall q$，$\\alpha L \\le \\alpha P_f(q) + S(q) \\implies \\alpha L \\le \\inf_q [\\alpha P_f(q) + S(q)] = V$。',
              'For all $q$, $\\alpha L \\le \\alpha P_f(q) + S(q)$, so $\\alpha L \\le \\inf_q [\\alpha P_f(q) + S(q)] = V$.',
            ),
            reason: t(
              '共同下界不依赖 $q$，因此按下确界的定义仍是 $V$ 的下界，排除 $V = -\\infty$。',
              'The common bound is independent of $q$ and hence remains a lower bound of the infimum, excluding $V = -\\infty$.',
            ),
          },
          {
            statement: t(
              '$V \\le \\alpha P_f(q_0) + S(q_0) \\le \\alpha U$。',
              '$V \\le \\alpha P_f(q_0) + S(q_0) \\le \\alpha U$.',
            ),
            reason: t(
              '下确界不大于任一候选，特别是不大于已构造的零路径候选；有限实数 $\\alpha U$ 因而排除 $V = +\\infty$。',
              'An infimum is no greater than any candidate, including the zero-path candidate. The finite real $\\alpha U$ therefore excludes $V = +\\infty$.',
            ),
          },
          {
            statement: t(
              '$V \\ne -\\infty$ 且 $V \\ne +\\infty \\implies V = (V.\\mathrm{toReal} : \\mathrm{EReal})$；取 $p = V.\\mathrm{toReal}$。',
              '$V \\ne -\\infty$ and $V \\ne +\\infty$ imply $V = (V.\\mathrm{toReal} : \\mathrm{EReal})$; take $p = V.\\mathrm{toReal}$.',
            ),
            reason: t(
              '扩展实数去掉两端后恰好是嵌入的实数。这里证明的是有限性，未额外断言下确界被某条路径达到。',
              'An extended real different from both infinities is an embedded real. This proves finiteness without additionally claiming that a path attains the infimum.',
            ),
          },
        ],
        next: t(
          '这证明所定义变分值的有限性；证明保留 limUnder 的回退实数 $c$，并不需要先证明每个离散模式序列都收敛或下确界达到。',
          'This proves finiteness of the defined variational value, retaining the limUnder fallback $c$ and requiring neither convergence of every discrete sequence nor attainment of the infimum.',
        ),
        evidence: {
          theorems: [
            'OAI.IsingPerceptron.ereal_iInf_eq_coe_of_bounds',
            'OAI.IsingPerceptron.variationalValue_real_of_continuous',
          ],
          taskIds: ['erreal-finite-inf', 'goal'],
          checkIds: ['check-8a55156ac7dc04afde55'],
          source: { name: 'Submission.lean', line: 916, endLine: 937 },
        },
      },
    ],
  },
];
