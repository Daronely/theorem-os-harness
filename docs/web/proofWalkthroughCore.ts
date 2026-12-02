import type { ProofWalkthrough } from './proofWalkthroughTypes';

const text = (zh: string, en: string) => ({ zh, en });

export const coreProofWalkthroughs: ProofWalkthrough[] = [
  {
    recordId: 'openai_triangle_face',
    runId: 'd77dc453-baf2-4ffd-9afa-ae2af96decba',
    proofSha256: '1f05b4d19928f89030bbe1ef6430f9b06bcca2273e082c8e339f77e44cdcf450',
    title: text('把三角展开的匹配截面还原为原多面体', 'Recovering the original polytope inside the triangle expansion'),
    strategy: text(
      '先在匹配指示向量上计算三角形割的质量，再用凸组合证明质量为一的截面恰是 $f(P)$。最后用旧边限制还原输入，把最小面随这组互逆映射传递。',
      'Count crossings at the three triangle tips. Convex combinations identify the mass-one face with $f(P)$; restriction supplies the inverse and transfers minimal faces.',
    ),
    stages: [
      {
        title: text('构造与局部计数', 'Construction and local counts'),
        summary: text(
          '定义展开映射 $f$，并由三个顶点的覆盖次数得到割质量至少为一；这个下界将用于识别面。',
          'Define $f$ and count tip incidences: every matching has cut mass at least one.',
        ),
        stepIds: ['label-and-extend', 'identify-the-cut', 'count-the-three-tips'],
      },
      {
        title: text('从匹配得到面', 'From matchings to a face'),
        summary: text(
          '质量一的匹配与原图匹配对应；取凸包得到 $Q = f(P)$，再由线性下界证明 $Q$ 是展开多面体的面。',
          'Match mass-one generators with old matchings. Convex hulls give $Q = f(P)$; the lower bound makes $Q$ a face.',
        ),
        stepIds: ['match-the-generators', 'take-the-slice-of-the-hull', 'prove-the-face-property'],
      },
      {
        title: text('互逆与最小面', 'Inverse maps and minimal faces'),
        summary: text(
          '旧边限制给出 $f$ 在 $Q$ 上的逆，因而 $P$ 与 $Q$ 的面一一对应；结合 $Q$ 本身是面，得到原题的最小面等式。',
          'Restriction inverts $f$ on $Q$. Transfer faces between $P$ and $Q$ to obtain the minimal-face equality.',
        ),
        stepIds: ['recover-the-inverse', 'transport-minimal-faces'],
      },
    ],
    goal: text(
      '设有限无自环图 $G$ 的顶点 $v$ 恰有三条关联边，且 $G$ 有完美匹配。把 $v$ 展开为三个顶点组成的三角形，构造线性映射 $f$，使原匹配多面体 $P$ 的像恰是展开图匹配多面体中割质量为一的面 $Q$，并证明限制映射是其逆、最小面随 $f$ 传递。',
      'Let $G$ be a finite loopless graph with exactly three edges incident to $v$ and at least one perfect matching. Replace $v$ by a triangle. Construct a linear map $f$ taking the original matching polytope $P$ onto the cut-mass-one face $Q$ of the expanded matching polytope, with restriction as its inverse, and show that minimal faces are transported by $f$.',
    ),
    notation: text(
      '$e_i$ 是 $v$ 处标签为 $i$ 的旧边；三角形新边 $i$ 连接其余两个顶点。$H$ 为展开图，$T$ 为三个三角形顶点，$P$、$R$ 分别为 $G$、$H$ 的完美匹配指示向量的凸包；$L(y) = y(\\delta(T))$ 是割质量，$g$ 是只取旧边坐标的限制映射。',
      'Write $e_i$ for the old incident edge labelled $i$; new triangle edge $i$ joins the other two tips. $H$ is the expanded graph and $T$ its three tips. $P$ and $R$ are the convex hulls of perfect-matching indicators of $G$ and $H$. $L(y) = y(\\delta(T))$ is the cut mass; $g$ restricts to old-edge coordinates.',
    ),
    steps: [
      {
        id: 'label-and-extend',
        title: text('给三条旧边编号并定义展开映射', 'Label the three old edges and define the extension'),
        given: text(
          '$v$ 恰有三条关联边，可选标签 $c$，使每个 $i \\in \\{0, 1, 2\\}$ 对应唯一一条 $e_i$。',
          'Exactly three edges meet $v$, so choose labels $c$ with a unique incident edge $e_i$ for each $i \\in \\{0, 1, 2\\}$.',
        ),
        claim: text(
          '把旧边 $e_i$ 接到三角形顶点 $i$，定义 $f(x)$ 的旧边坐标仍为 $x(e)$，新边 $i$ 的坐标为 $x(e_i)$。$f$ 是线性映射。',
          'Attach old edge $e_i$ to tip $i$. Set $f(x)(\\mathrm{old}\\ e) = x(e)$ and $f(x)(\\mathrm{new}\\ i) = x(e_i)$. This defines a linear map.',
        ),
        because: text(
          '三条关联边与 $\\mathrm{Fin}\\ 3$ 的双射给出标签；每条旧边只改变 $v$ 这一端的位置，因此三角形外的关联关系不变。新边 $i$ 恰好避开顶点 $i$，复制 $x(e_i)$ 正好把“选旧边 $e_i$”对应到“再选其对面的三角形边”。逐坐标复制保持加法和实数倍。',
          'A bijection between the incident edges and $\\mathrm{Fin}\\ 3$ supplies the labels. Reattaching only the endpoint $v$ leaves incidences outside the triangle unchanged. New edge $i$ avoids tip $i$, so copying $x(e_i)$ pairs the choice of old edge $e_i$ with the opposite triangle edge. Copying coordinates preserves addition and real scalar multiplication.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: text(
              '把关联边集合与 $\\{0, 1, 2\\}$ 配成双射，记 $c(e_i) = i$。',
              'Match the incident-edge set bijectively with $\\{0, 1, 2\\}$, writing $c(e_i) = i$.',
            ),
            reason: text(
              '关联边恰有三条，因此每个标签既有对应边，又不会对应两条边。',
              'There are exactly three incident edges, so every label has exactly one corresponding edge.',
            ),
          },
          {
            statement: text(
              '$f(x)(\\mathrm{old}\\ e) = x(e)$，$f(x)(\\mathrm{new}\\ i) = x(e_i)$。',
              '$f(x)(\\mathrm{old}\\ e) = x(e)$, and $f(x)(\\mathrm{new}\\ i) = x(e_i)$.',
            ),
            reason: text(
              '新边 $i$ 连接另外两个顶点；旧边 $e_i$ 选中时，复制它的坐标使对面的新边同时选中。',
              'New edge $i$ joins the other two tips. Copying the coordinate of $e_i$ selects that opposite edge whenever $e_i$ is selected.',
            ),
          },
          {
            statement: text(
              '$f(ax + by)(\\mathrm{old}\\ e) = a \\cdot x(e) + b \\cdot y(e)$，新边坐标同样成立。',
              '$f(ax + by)(\\mathrm{old}\\ e) = a \\cdot x(e) + b \\cdot y(e)$, with the same identity on new-edge coordinates.',
            ),
            reason: text(
              '每个输出坐标都只读取一个输入坐标，所以加法与数乘可以逐坐标移到 $f$ 外。',
              'Each output coordinate reads just one input coordinate, so addition and scalar multiplication commute with $f$ coordinate by coordinate.',
            ),
          },
        ],
        next: text(
          '这个坐标公式既决定匹配怎样展开，也使下一步能把三角形的割质量写成旧边坐标之和。',
          'These coordinates determine how a matching expands and let the next step express the triangle cut entirely in old-edge coordinates.',
        ),
        evidence: {
          theorems: ['OAI.TriangleFace198.existsLocalLabels', 'OAI.TriangleFace198.localExtension'],
          taskIds: ['local_labels_exists', 'triangle_face_goal'],
          checkIds: ['check-eabf122f7f3f7b3fffab'],
          source: { name: 'Submission.lean', line: 141, endLine: 160 },
        },
      },
      {
        id: 'identify-the-cut',
        title: text('割质量只计算重新接入的旧边', 'Only reattached old edges contribute to the cut'),
        given: text(
          '$T$ 是三角形的三个顶点，$L(y)$ 是一端在 $T$、一端在外的边的坐标总和。',
          '$T$ consists of the three triangle tips; $L(y)$ sums coordinates of edges with exactly one endpoint in $T$.',
        ),
        claim: text(
          '$L(y) = \\sum_{e \\ni v} y(\\mathrm{old}\\ e)$。对完美匹配 $M$ 的指示向量 $\\mathbf{1}_M$，这正是 $M$ 使用的跨割旧边数量 $k$。',
          '$L(y) = \\sum_{e \\ni v} y(\\mathrm{old}\\ e)$. For a perfect-matching indicator $\\mathbf{1}_M$, this equals the number $k$ of old matching edges crossing the cut.',
        ),
        because: text(
          '新三角形边两端都在 $T$ 内，所以不穿过割。旧图无自环：旧边若关联 $v$，则重新接入后恰有一端在 $T$；若不关联 $v$，则两端都在外。于是割和中恰好留下旧图中关联 $v$ 的各项；在指示向量上，每条被选边贡献一，其余贡献零。',
          'Every new triangle edge has both endpoints in $T$ and contributes nothing. Looplessness means that an old edge incident to $v$ has exactly one endpoint reattached into $T$, while every other old edge remains outside. Thus precisely the old incident edges survive in the cut sum. On an indicator each selected edge contributes one and every other edge contributes zero.',
        ),
        dependsOn: ['label-and-extend'],
        derivation: [
          {
            statement: text(
              '$\\mathrm{new}\\ i$ 的两端都在 $T$ 中，所以 $\\mathrm{new}\\ i \\notin \\delta(T)$。',
              'Both endpoints of $\\mathrm{new}\\ i$ lie in $T$, so $\\mathrm{new}\\ i \\notin \\delta(T)$.',
            ),
            reason: text(
              '割 $\\delta(T)$ 只保留恰有一个端点属于 $T$ 的边，三角形内部边不满足这个条件。',
              'The cut $\\delta(T)$ contains edges with exactly one endpoint in $T$, which excludes internal triangle edges.',
            ),
          },
          {
            statement: text(
              '$\\mathrm{old}\\ e \\in \\delta(T) \\iff e$ 关联原顶点 $v$。',
              '$\\mathrm{old}\\ e \\in \\delta(T)$ if and only if $e$ was incident to $v$.',
            ),
            reason: text(
              '关联 $v$ 的旧边只有 $v$ 端被接入 $T$；无自环保证另一端在 $T$ 外。不关联 $v$ 的旧边两端都留在外面。',
              'Only the endpoint $v$ is reattached into $T$. Looplessness keeps the other endpoint outside; old edges not incident to $v$ remain entirely outside.',
            ),
          },
          {
            statement: text(
              '$L(y) = \\sum_{e \\ni v} y(\\mathrm{old}\\ e)$；$L(\\mathbf{1}_M) = \\sum_{e \\ni v} 1_{\\{\\mathrm{old}\\ e \\in M\\}} = k$。',
              '$L(y) = \\sum_{e \\ni v} y(\\mathrm{old}\\ e)$; $L(\\mathbf{1}_M) = \\sum_{e \\ni v} 1_{\\{\\mathrm{old}\\ e \\in M\\}} = k$.',
            ),
            reason: text(
              '先按割中的边重写求和，再对指示向量把每个坐标读成零或一，就把线性泛函变成了边数。',
              'Rewrite the sum over cut edges, then read indicator coordinates as zero or one to turn the linear functional into an edge count.',
            ),
          },
        ],
        next: text(
          '现在可以通过三角形三个顶点的覆盖次数约束整数 $k$，而不必枚举整个展开图的匹配。',
          'We can now constrain the integer $k$ by counting how the three tips are covered, without enumerating matchings of the whole expanded graph.',
        ),
        evidence: {
          theorems: ['OAI.TriangleFace198.cutMass_triangleVertices'],
          taskIds: ['cutMass_triangleVertices'],
          checkIds: ['check-eabf122f7f3f7b3fffab'],
          source: { name: 'Submission.lean', line: 232, endLine: 247 },
        },
      },
      {
        id: 'count-the-three-tips',
        figure: 'triangle-matchings',
        title: text('三个顶点只允许两种局部匹配方式', 'The three tips allow only two local matching patterns'),
        given: text(
          '$M$ 是 $H$ 的完美匹配，$k$ 是它选中的跨割旧边数，$t$ 是选中的三角形内部边数。这里讨论的是匹配指示向量。',
          'Let $M$ be a perfect matching of $H$, with $k$ selected crossing old edges and $t$ selected internal triangle edges. At this step we consider matching indicators.',
        ),
        claim: text(
          '每个三角形顶点恰被覆盖一次，所以 $k + 2t = 3$；任意两条三角形边共享顶点，所以 $t \\le 1$。因此 $(k, t)$ 只能是 $(1, 1)$ 或 $(3, 0)$，$L(\\mathbf{1}_M) \\in \\{1, 3\\}$。',
          'Each tip is covered exactly once, so $k + 2t = 3$. Any two triangle edges share a tip, so $t \\le 1$. Hence $(k, t)$ is either $(1, 1)$ or $(3, 0)$, and $L(\\mathbf{1}_M) \\in \\{1, 3\\}$.',
        ),
        because: text(
          '一条跨割边覆盖 $T$ 中的一个顶点，一条内部边覆盖两个，完美匹配又禁止重复覆盖，因而计数总和是三。内部边数只能为零或一，代入得到两个可能值。最终源码用内部边唯一性和“不可能只靠内部边覆盖三顶点”证明所需的 $k \\ge 1$，再在 $k = 1$ 时恢复唯一的内部边。',
          'A crossing edge covers one tip and an internal edge covers two; a perfect matching covers all three with no overlap. Thus the total is three. Substituting $t = 0$ or $t = 1$ gives the two possibilities; it does not assert both occur for every $G$. The final code obtains the needed $k \\ge 1$ from uniqueness of an internal edge and impossibility of covering all three tips internally, then recovers the unique internal edge when $k = 1$.',
        ),
        dependsOn: ['identify-the-cut'],
        derivation: [
          {
            statement: text(
              '三角形三个顶点的覆盖次数之和为 $3$。',
              'The sum of matching-cover incidences at the three tips is $3$.',
            ),
            reason: text(
              '完美匹配要求每个顶点恰被一条选中边覆盖，三个顶点各贡献一次。',
              'A perfect matching covers each tip by exactly one selected edge, contributing one incidence per tip.',
            ),
          },
          {
            statement: text(
              '跨割边各贡献 $1$，内部边各贡献 $2$，所以 $k + 2t = 3$。',
              'A crossing edge contributes $1$ incidence and an internal edge contributes $2$, so $k + 2t = 3$.',
            ),
            reason: text(
              '这里只统计边在 $T$ 内覆盖的端点数，外部顶点的覆盖不计入这条等式。',
              'Count only covered endpoints inside $T$; incidences at outside vertices do not enter this identity.',
            ),
          },
          {
            statement: text(
              '任意两条三角形边相交，故 $t \\in \\{0, 1\\}$；代入得到 $(k, t) = (3, 0)$ 或 $(1, 1)$。',
              'Any two triangle edges intersect, so $t \\in \\{0, 1\\}$; substitution gives $(k, t) = (3, 0)$ or $(1, 1)$.',
            ),
            reason: text(
              '匹配不允许两条选中边共用顶点，因此不能选中两条内部边。这列出允许的局部模式，不保证每幅 $G$ 都实现两种模式。',
              'A matching cannot select two edges sharing a tip. These are the allowed local patterns, without asserting that both occur for every $G$.',
            ),
          },
          {
            statement: text(
              '每个匹配生成元都有 $L(\\mathbf{1}_M) \\ge 1$；此处尚未把取值限制推广到整个凸包。',
              'Every matching generator satisfies $L(\\mathbf{1}_M) \\ge 1$; the two-value restriction has not been extended to the convex hull.',
            ),
            reason: text(
              '上一步 $L(\\mathbf{1}_M) = k$。凸组合可以产生介于一和三之间的质量，后面只继承统一下界。',
              'The preceding identity gives $L(\\mathbf{1}_M) = k$. Convex combinations may have intermediate masses, so only the common lower bound will pass to the whole polytope.',
            ),
          },
        ],
        next: text(
          '$k = 1$ 的生成元将与原图匹配一一对应；所有生成元都有 $L \\ge 1$，则将在凸组合层面把 $L = 1$ 变成一个面。',
          'The generators with $k = 1$ will correspond to old matchings. The bound $L \\ge 1$ on every generator will then make $L = 1$ a face at the convex-combination level.',
        ),
        evidence: {
          theorems: ['OAI.TriangleFace198.triangle_edge_unique', 'OAI.TriangleFace198.exists_incident_old_of_matching'],
          taskIds: ['triangle_face_goal'],
          checkIds: ['check-eabf122f7f3f7b3fffab'],
          source: { name: 'Submission.lean', line: 396, endLine: 417 },
        },
      },
      {
        id: 'match-the-generators',
        title: text('质量为一的匹配恰好来自原图', 'Mass-one matching generators come exactly from the old graph'),
        given: text(
          '原图匹配 $N$ 在 $v$ 处恰选一条 $e_i$；反过来，若 $H$ 的匹配 $M$ 有 $L(\\mathbf{1}_M) = 1$，则它在 $T$ 处恰选一条旧边。',
          'An old matching $N$ uses exactly one edge $e_i$ at $v$. Conversely, an expanded matching $M$ with $L(\\mathbf{1}_M) = 1$ uses exactly one old edge at the triangle.',
        ),
        claim: text(
          '$N$ 展开成 $N$ 的全部旧边加新边 $i$，其指示向量等于 $f(\\mathbf{1}_N)$。质量为一的 $M$ 去掉内部边后是 $G$ 的完美匹配，并且 $\\mathbf{1}_M = f(\\mathbf{1}_{\\mathrm{oldPart}(M)})$。',
          'Expand $N$ by retaining its old edges and adding new edge $i$; its indicator is $f(\\mathbf{1}_N)$. Removing the internal edge from a mass-one $M$ gives a perfect matching of $G$, and $\\mathbf{1}_M = f(\\mathbf{1}_{\\mathrm{oldPart}(M)})$.',
        ),
        because: text(
          '展开时，旧边 $e_i$ 覆盖顶点 $i$，对面的新边覆盖另外两个顶点，其余旧顶点的覆盖不变。反向时，唯一跨割旧边在收缩后恰覆盖 $v$ 一次；外部顶点只能由旧边覆盖，所以仍恰覆盖一次。内部边必须避开那条旧边所在顶点，因而只能是其对边 $i$；逐坐标得到上述 $f$ 的等式。',
          'In the expansion, old edge $e_i$ covers tip $i$ and the opposite new edge covers the other two tips; all other old vertices retain their covering edges. Conversely the unique crossing old edge covers the collapsed vertex $v$ exactly once, and external vertices remain covered exactly once by old edges. The internal edge must avoid the tip already covered, so it is exactly opposite edge $i$. Checking coordinates gives the stated identities for $f$.',
        ),
        dependsOn: ['label-and-extend', 'count-the-three-tips'],
        derivation: [
          {
            statement: text(
              '若 $N$ 在 $v$ 处选中 $e_i$，则令 $M = \\{\\mathrm{old}\\ e : e \\in N\\} \\cup \\{\\mathrm{new}\\ i\\}$。',
              'If $N$ selects $e_i$ at $v$, set $M = \\{\\mathrm{old}\\ e : e \\in N\\} \\cup \\{\\mathrm{new}\\ i\\}$.',
            ),
            reason: text(
              '$e_i$ 在展开图中覆盖顶点 $i$，新边 $i$ 覆盖另两个顶点；三角形外的匹配边保持原样。',
              'The reattached $e_i$ covers tip $i$ and new edge $i$ covers the other two tips, while all outside matching edges remain unchanged.',
            ),
          },
          {
            statement: text(
              '$\\mathbf{1}_M(\\mathrm{old}\\ e) = \\mathbf{1}_N(e)$，$\\mathbf{1}_M(\\mathrm{new}\\ j) = \\mathbf{1}_N(e_j)$，故 $\\mathbf{1}_M = f(\\mathbf{1}_N)$。',
              '$\\mathbf{1}_M(\\mathrm{old}\\ e) = \\mathbf{1}_N(e)$ and $\\mathbf{1}_M(\\mathrm{new}\\ j) = \\mathbf{1}_N(e_j)$, hence $\\mathbf{1}_M = f(\\mathbf{1}_N)$.',
            ),
            reason: text(
              '原匹配在 $v$ 处只选 $e_i$，因此新边等式两侧都恰在 $j = i$ 时取一。',
              'The old matching selects only $e_i$ at $v$, so the new-edge coordinate formula is one exactly when $j = i$.',
            ),
          },
          {
            statement: text(
              '若 $L(\\mathbf{1}_M) = 1$，则 $k = 1$、$t = 1$；把 $T$ 收缩回 $v$ 后，$\\mathrm{oldPart}(M)$ 在 $v$ 处恰覆盖一次。',
              'If $L(\\mathbf{1}_M) = 1$, then $k = t = 1$; collapsing $T$ back to $v$ makes $\\mathrm{oldPart}(M)$ cover $v$ exactly once.',
            ),
            reason: text(
              '唯一跨割边负责覆盖收缩后的 $v$；三角形外的每个顶点仍由原先那条旧边恰好覆盖一次。',
              'The unique crossing edge covers the collapsed $v$, and each outside vertex remains covered by its unique old matching edge.',
            ),
          },
          {
            statement: text(
              '唯一跨割边是 $\\mathrm{old}\\ e_i$ 时，内部边只能是 $\\mathrm{new}\\ i$，因此 $\\mathbf{1}_M = f(\\mathbf{1}_{\\mathrm{oldPart}(M)})$。',
              'When the unique crossing edge is $\\mathrm{old}\\ e_i$, the internal edge must be $\\mathrm{new}\\ i$, giving $\\mathbf{1}_M = f(\\mathbf{1}_{\\mathrm{oldPart}(M)})$.',
            ),
            reason: text(
              '顶点 $i$ 已被跨割边覆盖，内部边只能连接另外两个顶点；这排除了反向还原中多选或漏选新边的可能。',
              'Tip $i$ is already covered by the crossing edge, so the internal edge must join the remaining tips. This uniquely determines the new-edge coordinates in the inverse construction.',
            ),
          },
        ],
        next: text(
          '这给出了质量一的指示向量集合 $= f($原图指示向量集合$)$。下一步取凸包，把这个生成元等式提升为 $Q = f(P)$。',
          'Thus the set of mass-one indicators equals $f$ of the set of old indicators. Taking convex hulls in the next step upgrades this generator identity to $Q = f(P)$.',
        ),
        evidence: {
          theorems: [
            'OAI.TriangleFace198.oldPart_perfect',
            'OAI.TriangleFace198.indicator_eq_localExtension_of_mass_one',
            'OAI.TriangleFace198.localExtension_indicator_eq',
          ],
          taskIds: ['triangle_face_goal'],
          checkIds: ['check-eabf122f7f3f7b3fffab'],
          source: { name: 'Submission.lean', line: 997, endLine: 1017 },
        },
      },
      {
        id: 'take-the-slice-of-the-hull',
        figure: 'convex-mass-section',
        title: text(
          '凸组合达到质量一时只能使用质量一的生成元',
          'A mass-one convex combination only uses mass-one generators',
        ),
        given: text(
          '任取 $y = \\sum_j w_j s_j \\in R$，其中 $s_j$ 是匹配指示向量、$w_j \\ge 0$、$\\sum_j w_j = 1$，并假设 $L(y) = 1$。',
          'Take $y = \\sum_j w_j s_j \\in R$, with matching indicators $s_j$, weights $w_j \\ge 0$ and $\\sum_j w_j = 1$, and assume $L(y) = 1$.',
        ),
        claim: text(
          '所有正权项都满足 $L(s_j) = 1$，故 $Q = R \\cap \\{L = 1\\} = \\mathrm{conv}\\{s \\in \\text{gen} : L(s) = 1\\} = f(P)$。一般 $y \\in R$ 的割质量可取中间值，并不局限于一或三。',
          'Every positive-weight term satisfies $L(s_j) = 1$. Hence $Q = R \\cap \\{L = 1\\} = \\mathrm{conv}\\{\\text{generators } s : L(s) = 1\\} = f(P)$. A general point of $R$ may have an intermediate cut mass, rather than only one or three.',
        ),
        because: text(
          '上一阶段给出每个 $L(s_j) \\ge 1$，因此 $w_j(L(s_j) - 1) \\ge 0$。线性性与权重和为一给出 $\\sum_j w_j(L(s_j) - 1) = L(y) - 1 = 0$，每个非负项都必须为零；$L(s_j) > 1$ 的项只能有零权重。留下的生成元恰是上一阶段构造的 $f(\\mathbf{1}_N)$，而线性映射与凸组合交换，故其凸包就是 $f(P)$。',
          'Each $L(s_j) \\ge 1$, so $w_j(L(s_j) - 1) \\ge 0$. Linearity and the sum of the weights give $\\sum_j w_j(L(s_j) - 1) = L(y) - 1 = 0$. Every nonnegative term must vanish, so a generator with $L(s_j) > 1$ can only have zero weight. The remaining generators are exactly the $f(\\mathbf{1}_N)$ constructed above. A linear map commutes with convex combinations, so their convex hull is $f(P)$.',
        ),
        dependsOn: ['count-the-three-tips', 'match-the-generators'],
        derivation: [
          {
            statement: text(
              '$L(y) - 1 = \\sum_j w_j L(s_j) - \\sum_j w_j = \\sum_j w_j(L(s_j) - 1)$。',
              '$L(y) - 1 = \\sum_j w_j L(s_j) - \\sum_j w_j = \\sum_j w_j(L(s_j) - 1)$.',
            ),
            reason: text(
              '把 $y$ 的凸组合代入线性泛函，并使用权重和为一；差值被写成每个生成元超出下界的加权总量。',
              'Apply the linear functional to the convex combination and use the unit weight sum. The difference becomes the weighted total excess above the lower bound.',
            ),
          },
          {
            statement: text(
              '$L(y) = 1$ 时，$\\sum_j w_j(L(s_j) - 1) = 0$，且每一项均非负。',
              'If $L(y) = 1$, the sum $\\sum_j w_j(L(s_j) - 1)$ is zero and every summand is nonnegative.',
            ),
            reason: text(
              '$w_j \\ge 0$ 来自凸组合，$L(s_j) - 1 \\ge 0$ 来自匹配生成元的计数下界，因此不存在正负相抵。',
              'The weights are nonnegative and the matching count gives $L(s_j) - 1 \\ge 0$, so cancellation between positive and negative terms is impossible.',
            ),
          },
          {
            statement: text(
              '$w_j > 0 \\implies L(s_j) = 1$；删去零权项后，$y$ 仍是质量一生成元的凸组合。',
              '$w_j > 0$ implies $L(s_j) = 1$. Removing zero-weight terms leaves $y$ as a convex combination of mass-one generators.',
            ),
            reason: text(
              '非负有限和为零使每一项为零；正权重可以约去。删掉的项既不改变向量和，也不改变权重和。',
              'Every term in a zero nonnegative finite sum vanishes, and a positive weight can be cancelled. Removing zero-weight terms preserves both the vector sum and total weight.',
            ),
          },
          {
            statement: text(
              '$Q = \\mathrm{conv}\\{f(\\mathbf{1}_N) : N \\in \\mathcal{M}(G)\\} = f(\\mathrm{conv}\\{\\mathbf{1}_N\\}) = f(P)$。',
              '$Q = \\mathrm{conv}\\{f(\\mathbf{1}_N) : N \\text{ is a matching of } G\\} = f(\\mathrm{conv}\\{\\mathbf{1}_N\\}) = f(P)$.',
            ),
            reason: text(
              '用前一步的生成元双向对应替换集合，再用 $f(\\sum w_j x_j) = \\sum w_j f(x_j)$ 把 $f$ 移出凸包。',
              'Replace the generators using the preceding two-way correspondence, then commute $f$ with each convex combination to move it outside the convex hull.',
            ),
          },
        ],
        next: text(
          '$Q = f(P)$ 确定了像的集合；接下来利用同一个下界 $L \\ge 1$，证明 $Q$ 确实是 $R$ 的面。',
          'The equality $Q = f(P)$ identifies the image. The same bound $L \\ge 1$ now proves that this image is a face of $R$.',
        ),
        evidence: {
          theorems: [
            'OAI.TriangleFace198.convexHull_section_eq',
            'OAI.TriangleFace198.mass_one_generators_eq',
            'OAI.TriangleFace198.cut_one_image_eq',
          ],
          taskIds: ['triangle_face_goal'],
          checkIds: ['check-eabf122f7f3f7b3fffab'],
          source: { name: 'Submission.lean', line: 435, endLine: 455 },
        },
      },
      {
        id: 'prove-the-face-property',
        title: text('达到线性下界的截面是一个面', 'The section attaining the linear lower bound is a face'),
        given: text(
          '$R$ 是凸包，故为凸集；所有 $y \\in R$ 都满足 $L(y) \\ge 1$，$Q = R \\cap \\{L = 1\\}$。',
          '$R$ is a convex hull and thus convex. Every $y \\in R$ satisfies $L(y) \\ge 1$, and $Q = R \\cap \\{L = 1\\}$.',
        ),
        claim: text(
          '$Q$ 为凸集，并且当 $z = \\alpha x + \\beta y \\in Q$、$x, y \\in R$、$\\alpha, \\beta > 0$、$\\alpha + \\beta = 1$ 时，必有 $x, y \\in Q$。',
          '$Q$ is convex. If $z = \\alpha x + \\beta y \\in Q$ with $x, y \\in R$, $\\alpha, \\beta > 0$ and $\\alpha + \\beta = 1$, then $x, y \\in Q$.',
        ),
        because: text(
          '凸集与线性超平面的交仍然凸。对线段内部点，$1 = L(z) = \\alpha L(x) + \\beta L(y)$，而两项的质量均至少为一；若任一端点的质量大于一，由严格正的权重可知加权平均也大于一，矛盾。因此两个端点都达到一，这正是源码 IsExtreme 使用的面条件。',
          'Intersecting a convex set with a linear hyperplane preserves convexity. For an interior point of the segment, $1 = L(z) = \\alpha L(x) + \\beta L(y)$, while both endpoint masses are at least one. If either exceeded one, its strictly positive weight would make the average exceed one, a contradiction. Both endpoints therefore attain one, which is the face condition expressed by IsExtreme in the source.',
        ),
        dependsOn: ['count-the-three-tips', 'take-the-slice-of-the-hull'],
        derivation: [
          {
            statement: text(
              '若 $y = \\sum_j w_j s_j \\in R$，则 $L(y) = \\sum_j w_j L(s_j) \\ge \\sum_j w_j = 1$。',
              'For $y = \\sum_j w_j s_j \\in R$, $L(y) = \\sum_j w_j L(s_j) \\ge \\sum_j w_j = 1$.',
            ),
            reason: text(
              '每个生成元的下界由非负权重保留下来，这里得到的是整个 $R$ 上的下界。',
              'Nonnegative weights preserve the generator bound, giving the lower bound on all of $R$.',
            ),
          },
          {
            statement: text(
              '$z = \\alpha x + \\beta y \\in Q \\implies \\alpha(L(x) - 1) + \\beta(L(y) - 1) = 0$。',
              'If $z = \\alpha x + \\beta y \\in Q$, then $\\alpha(L(x) - 1) + \\beta(L(y) - 1) = 0$.',
            ),
            reason: text(
              '线性性给出 $L(z) = \\alpha L(x) + \\beta L(y) = 1$，再减去 $\\alpha + \\beta = 1$。两项都非负。',
              'Linearity gives $L(z) = \\alpha L(x) + \\beta L(y) = 1$; subtract $\\alpha + \\beta = 1$. Both resulting terms are nonnegative.',
            ),
          },
          {
            statement: text(
              '$\\alpha, \\beta > 0 \\implies L(x) = L(y) = 1$；再结合 $Q = R \\cap \\{L = 1\\}$ 的凸性，得到 $Q$ 是 $R$ 的面。',
              'Since $\\alpha, \\beta > 0$, $L(x) = L(y) = 1$. Together with convexity of $Q = R \\cap \\{L = 1\\}$, this makes $Q$ a face of $R$.',
            ),
            reason: text(
              '非负两项和为零使二者同时为零。这样内部点落在 $Q$ 的线段，其两个端点也必须落在 $Q$。',
              'A zero sum of two nonnegative terms forces both to vanish. Thus whenever an interior point of a segment in $R$ lies in $Q$, both endpoints lie in $Q$ as well.',
            ),
          },
        ],
        next: text(
          '像 $f(P)$ 已被证明是 $R$ 的面；这使最后的最小面传递可以先限制到 $Q$ 内，再用 $f$ 与限制映射互相转换。',
          'We now know $f(P)$ is a face of $R$. This will let the minimal-face argument first stay inside $Q$ and then transfer faces using $f$ and restriction.',
        ),
        evidence: {
          theorems: [
            'OAI.TriangleFace198.convex_polytope_cut_eq_one',
            'OAI.TriangleFace198.isExtreme_polytope_cut_eq_one',
          ],
          taskIds: ['triangle_face_goal'],
          checkIds: ['check-eabf122f7f3f7b3fffab'],
          source: { name: 'Submission.lean', line: 549, endLine: 569 },
        },
      },
      {
        id: 'recover-the-inverse',
        title: text('旧边限制给出展开映射的逆', 'Restriction to old edges inverts the extension'),
        given: text(
          '$g$ 只保留旧边坐标，$f$ 在旧边上原样复制；同时已经知道 $Q = f(P)$。',
          'The map $g$ retains old-edge coordinates, $f$ copies those coordinates unchanged, and $Q = f(P)$.',
        ),
        claim: text(
          '对所有 $x$ 有 $g(f(x)) = x$；对 $y \\in Q$ 有 $f(g(y)) = y$。因而 $f : P \\to Q$ 是线性同构，且对常量向量 $x \\equiv 1/3$ 有 $f(x) \\equiv 1/3$。',
          'For every $x$, $g(f(x)) = x$; for $y \\in Q$, $f(g(y)) = y$. Thus $f : P \\to Q$ is a linear isomorphism, and a constant vector $x \\equiv 1/3$ is sent to $f(x) \\equiv 1/3$.',
        ),
        because: text(
          '第一个等式逐个旧边坐标成立，也立即推出 $f$ 单射。对 $y \\in Q$，由像等式取 $x \\in P$ 使 $y = f(x)$，于是 $f(g(y)) = f(g(f(x))) = f(x) = y$。新边坐标复制的是某个旧边坐标，所以旧边全为三分之一时，新边也全为三分之一。',
          'The first identity holds in each old-edge coordinate and immediately makes $f$ injective. If $y \\in Q$, write $y = f(x)$ with $x \\in P$ using the image equality. Then $f(g(y)) = f(g(f(x))) = f(x) = y$. Since each new coordinate copies an old one, constant old coordinates of one third give constant new coordinates of one third as well.',
        ),
        dependsOn: ['label-and-extend', 'take-the-slice-of-the-hull'],
        derivation: [
          {
            statement: text(
              '$g(f(x))(e) = f(x)(\\mathrm{old}\\ e) = x(e)$，所以 $g \\circ f = \\mathrm{id}$。',
              '$g(f(x))(e) = f(x)(\\mathrm{old}\\ e) = x(e)$, so $g \\circ f = \\mathrm{id}$.',
            ),
            reason: text(
              '$g$ 的定义就是读取旧边坐标，$f$ 在这些坐标上没有改变输入。',
              'By definition $g$ reads old-edge coordinates, and $f$ leaves those coordinates unchanged.',
            ),
          },
          {
            statement: text(
              "$f(x) = f(x') \\implies x = g(f(x)) = g(f(x')) = x'$。",
              "If $f(x) = f(x')$, then $x = g(f(x)) = g(f(x')) = x'$.",
            ),
            reason: text(
              '在两边应用 $g$，把输出相等还原成输入相等，因此 $f$ 单射。',
              'Applying $g$ to both sides recovers equality of the inputs, proving injectivity of $f$.',
            ),
          },
          {
            statement: text(
              '$y \\in Q = f(P) \\implies y = f(x) \\implies f(g(y)) = f(g(f(x))) = f(x) = y$。',
              'If $y \\in Q = f(P)$, write $y = f(x)$; then $f(g(y)) = f(g(f(x))) = f(x) = y$.',
            ),
            reason: text(
              '像的等式提供 $x \\in P$；中间的 $g(f(x))$ 再用第一行消去。第二个逆等式只在 $Q$ 上使用。',
              'The image equality supplies $x \\in P$, and the first identity removes $g(f(x))$. This second inverse identity is used only on $Q$.',
            ),
          },
          {
            statement: text(
              '若 $x(e) = 1/3$ 对所有旧边成立，则 $f(x)(\\mathrm{old}\\ e) = f(x)(\\mathrm{new}\\ i) = 1/3$。',
              'If $x(e) = 1/3$ on all old edges, then $f(x)(\\mathrm{old}\\ e) = f(x)(\\mathrm{new}\\ i) = 1/3$.',
            ),
            reason: text(
              '新边 $i$ 复制的是旧边 $e_i$ 的坐标，所以常量向量在全部展开坐标上仍然保持常量。',
              'The new edge $i$ copies the coordinate of $e_i$, so all expanded coordinates retain the same constant value.',
            ),
          },
        ],
        next: text(
          '互逆的线性映射保持线段和凸组合；最后用这两个等式将 $Q$ 内经过 $f(x)$ 的面与 $P$ 内经过 $x$ 的面一一对应。',
          'These inverse linear maps preserve segments and convex combinations. The last step uses the identities to pair faces through $f(x)$ in $Q$ with faces through $x$ in $P$.',
        ),
        evidence: {
          theorems: ['OAI.TriangleFace198.triangle_expansion_face'],
          taskIds: ['triangle_face_goal'],
          checkIds: ['check-eabf122f7f3f7b3fffab'],
          source: { name: 'Submission.lean', line: 1209, endLine: 1227 },
        },
      },
      {
        id: 'transport-minimal-faces',
        title: text('最小面随线性同构一起传递', 'The linear isomorphism transports minimal faces'),
        given: text(
          '$x \\in P$，$Q = f(P)$ 是 $R$ 的面，$g \\circ f = \\mathrm{id}$，$f \\circ g$ 在 $Q$ 上为恒等映射；$\\mathrm{minFace}$ 是所有经过该点的凸面的交。',
          'Let $x \\in P$. The image $Q = f(P)$ is a face of $R$, $g \\circ f = \\mathrm{id}$, and $f \\circ g$ is the identity on $Q$. The minimal face is the intersection of all convex faces through the point.',
        ),
        claim: text(
          '$\\mathrm{minFace}(R, f(x)) = f(\\mathrm{minFace}(P, x))$，完成原题关于匹配多面体、逆映射、三分之一向量和最小面的全部结论。',
          '$\\mathrm{minFace}(R, f(x)) = f(\\mathrm{minFace}(P, x))$, completing the stated conclusions about the polytope image, inverse maps, the one-third vector and minimal faces.',
        ),
        because: text(
          '$Q$ 自身就是 $R$ 中包含 $f(x)$ 的面，所以 $R$ 的最小面落在 $Q$ 内。$Q$ 的面也是 $R$ 的面，反向限制同样成立；另一方面，$f$ 的单射性与逆 $g$ 将开线段关系双向保持，因此 $P$ 的面恰好对应 $Q$ 的面。对所有包含指定点的面取交，在这组互逆对应下得到所需等式。',
          'Since $Q$ is itself a face of $R$ containing $f(x)$, the minimal face in $R$ lies inside $Q$. Faces of $Q$ are faces of $R$, and faces of $R$ contained in $Q$ restrict back to faces of $Q$. Separately, injectivity of $f$ and its inverse $g$ preserve open-segment membership in both directions, so faces of $P$ correspond exactly to faces of $Q$. Intersecting all faces through the chosen point under this inverse correspondence gives the equality.',
        ),
        dependsOn: ['prove-the-face-property', 'recover-the-inverse'],
        derivation: [
          {
            statement: text(
              '$f(x) \\in Q$ 且 $Q$ 是 $R$ 的面，因此 $\\mathrm{minFace}(R, f(x)) \\subseteq Q$。',
              'Since $f(x) \\in Q$ and $Q$ is a face of $R$, $\\mathrm{minFace}(R, f(x)) \\subseteq Q$.',
            ),
            reason: text(
              '最小面是所有经过该点的凸面的交；$Q$ 正是可以参与这个交的一个面。',
              'The minimal face is the intersection of convex faces through the point, and $Q$ is one of those faces.',
            ),
          },
          {
            statement: text(
              '对 $F \\subseteq Q$，$F$ 是 $R$ 的面 $\\iff F$ 是 $Q$ 的面。',
              'For $F \\subseteq Q$, $F$ is a face of $R$ if and only if it is a face of $Q$.',
            ),
            reason: text(
              '一个方向直接限制环境；另一个方向先用 $Q$ 的面性质把线段端点留在 $Q$，再用 $F$ 的面性质。',
              'One direction restricts the ambient set. For the other, the face property of $Q$ first places segment endpoints in $Q$, and the face property of $F$ then applies.',
            ),
          },
          {
            statement: text(
              '对 $S \\subseteq P$，$S$ 是 $P$ 的面 $\\iff f(S)$ 是 $Q$ 的面，且凸性也由 $f$、$g$ 双向保持。',
              'For $S \\subseteq P$, $S$ is a face of $P$ if and only if $f(S)$ is a face of $Q$; $f$ and $g$ also preserve convexity in both directions.',
            ),
            reason: text(
              '把开线段等式在 $f$、$g$ 下传递。$g \\circ f = \\mathrm{id}$ 与 $Q$ 上 $f \\circ g = \\mathrm{id}$ 确保端点和内部点都能还原。',
              'Transport each open-segment identity through $f$ and $g$. Their inverse identities recover both endpoints and interior points, so no face condition is lost.',
            ),
          },
          {
            statement: text(
              '$\\mathrm{minFace}(R, f(x)) = \\mathrm{minFace}(Q, f(x)) = f(\\mathrm{minFace}(P, x))$。',
              '$\\mathrm{minFace}(R, f(x)) = \\mathrm{minFace}(Q, f(x)) = f(\\mathrm{minFace}(P, x))$.',
            ),
            reason: text(
              '第一行把 $R$ 的最小面限制在 $Q$ 内，第二行识别两种环境下的面，第三行把所有经过指定点的面一一对应后取交。',
              'The first line confines the minimal face to $Q$, the second identifies the ambient face conditions, and the third pairs all faces through the chosen point before taking their intersection.',
            ),
          },
        ],
        next: text(
          '将这里的 $R$、$f$、$g$ 分别取为展开图匹配多面体、localExtension、oldRestriction，便是最终 triangle_expansion_face 的最后一项。',
          'Instantiating $R$, $f$ and $g$ with the expanded matching polytope, localExtension and oldRestriction gives the final conjunct of triangle_expansion_face.',
        ),
        evidence: {
          theorems: [
            'OAI.TriangleFace198.minFace_linear_image',
            'OAI.TriangleFace198.minFace_transport_consumer',
            'OAI.TriangleFace198.triangle_expansion_face',
          ],
          taskIds: ['minface_transport', 'triangle_face_goal'],
          checkIds: ['check-eabf122f7f3f7b3fffab'],
          source: { name: 'Submission.lean', line: 804, endLine: 825 },
        },
      },
    ],
  },
  {
    recordId: 'openai_honeycomb_free_energy',
    runId: '42061240-6393-47da-b4bf-a58bef9080ea',
    proofSha256: '1472d78c68ac552b7ec3ff4c3d307035cb30aa08c734c95eae7f66e6b4b3601c',
    title: text(
      '从偶数长度的次可加性推出全部长度的自由能极限',
      'From even-length subadditivity to the full free-energy limit',
    ),
    strategy: text(
      '先把长游走拆为前后两段，在偶数长度上得到对数次可加性和有限下界，再用 Fekete 得到偶子列极限。固定的一步代价把奇数长度夹在相邻偶数长度之间，从而分别完成两类起点的全序列收敛。',
      'Split walks to obtain logarithmic subadditivity and a finite lower bound at even lengths, then apply Fekete. A fixed one-step cost squeezes odd lengths between adjacent even lengths, proving full convergence separately for the two starting classes.',
    ),
    stages: [
      {
        title: text('建立拆分估计', 'Establish the splitting bound'),
        summary: text(
          '证明配分和为正、同类起点的值相同，再将长游走权重拆成乘积；后续的对数与奇偶比较都有了依据。',
          'Prove positivity and translation invariance within each class, then factor split-walk weights to obtain the bounds needed for logarithms and parity comparisons.',
        ),
        stepIds: ['positive-partition', 'translate-within-a-class', 'split-a-walk'],
      },
      {
        title: text('求偶数长度极限', 'Find the even-length limit'),
        summary: text(
          '偶数前缀保持起点类别，给出次可加性；直线游走给出下界，Fekete 因而得到按实际步数归一化的极限 $A/2$。',
          'Even prefixes preserve the starting class and give subadditivity. A spine walk gives a lower bound, so Fekete yields the actual-length-normalized limit $A/2$.',
        ),
        stepIds: ['even-subadditivity', 'bound-even-growth-from-below', 'fekete-even-limit'],
      },
      {
        title: text('覆盖奇数与任意起点', 'Include odd lengths and all starts'),
        summary: text(
          '用相邻偶数长度夹逼奇数长度，再合并两条子列；同类平移将结论传给任意起点，并识别为 freeEnergy。',
          'Squeeze odd lengths using their even neighbours, combine the subsequences, and use translation within each class to identify the limit at every start with freeEnergy.',
        ),
        stepIds: ['squeeze-the-odd-lengths', 'all-lengths-all-starts'],
      },
    ],
    goal: text(
      '对蜂窝图任意起点 $o$、参数 $e \\in \\mathbb{C}$ 与 $s \\in \\mathbb{R}$，证明 $\\log Z_o(n)/n$ 收敛到 $\\mathrm{freeEnergy}(o, e, s)$。最终证明分别处理 up、down 两类起点，并用单步拆分估计把偶数长度的极限延伸到奇数长度。',
      'For every honeycomb vertex $o$ and parameters $e \\in \\mathbb{C}$ and $s \\in \\mathbb{R}$, prove that $\\log Z_o(n)/n$ converges to $\\mathrm{freeEnergy}(o, e, s)$. The final proof handles the up and down starting classes separately and extends the even-length limit to odd lengths using one-step splitting bounds.',
    ),
    notation: text(
      '$Z_o(n) = \\sum_\\gamma \\rho^n \\exp(s \\cdot \\operatorname{Re}(\\overline{e} \\cdot \\Delta\\gamma))$，求和遍历从 $o$ 出发的 $n$ 步自避游走；$\\rho = 1/\\sqrt{2 + \\sqrt{2}} > 0$，$\\Delta\\gamma$ 为终点减起点。$c$ 表示 $\\mathrm{up}(0,0)$ 或 $\\mathrm{down}(0,0)$，$u_p = \\log Z_c(2p)$，$b_n = \\log Z_c(n)/n$。',
      '$Z_o(n) = \\sum_\\gamma \\rho^n \\exp(s \\cdot \\operatorname{Re}(\\overline{e} \\cdot \\Delta\\gamma))$, summed over $n$-step self-avoiding walks from $o$; $\\rho = 1/\\sqrt{2 + \\sqrt{2}} > 0$ and $\\Delta\\gamma$ is endpoint minus start. Let $c$ be $\\mathrm{up}(0,0)$ or $\\mathrm{down}(0,0)$, $u_p = \\log Z_c(2p)$, and $b_n = \\log Z_c(n)/n$.',
    ),
    steps: [
      {
        id: 'positive-partition',
        title: text('先保证每个长度的配分和严格为正', 'First establish positivity at every length'),
        given: text(
          '长度固定时自避游走集合有限；$\\rho > 0$，指数权重 $\\exp(s \\cdot \\operatorname{Re}(\\overline{e} \\cdot \\Delta\\gamma))$ 始终为正。',
          'At fixed length there are finitely many self-avoiding walks; $\\rho > 0$ and every exponential weight $\\exp(s \\cdot \\operatorname{Re}(\\overline{e} \\cdot \\Delta\\gamma))$ is positive.',
        ),
        claim: text(
          '任意 $o$ 和 $n$ 都有 $Z_o(n) > 0$，因此后面可对配分和不等式取对数，并使用 $\\log(ab) = \\log a + \\log b$。',
          'For every $o$ and $n$, $Z_o(n) > 0$. We may therefore take logarithms of partition inequalities and use $\\log(ab) = \\log a + \\log b$.',
        ),
        because: text(
          '沿源码中的 spineStep 每次前进，整数 spineRank 恰好增加一，因而 spine 上的顶点互异。取前 $n$ 步得到一个合法自避游走，它对有限和贡献一个严格正项；其余各项都非负，所以总和严格为正。',
          'Each spineStep in the source raises the integer spineRank by exactly one, so its vertices are distinct. Taking the first $n$ steps gives a self-avoiding walk contributing a strictly positive summand. All other summands are nonnegative, so the total is strictly positive.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: text(
              '$\\mathrm{rank}(\\gamma_j) = \\mathrm{rank}(o) + j$，因此 $j \\ne k$ 时 $\\gamma_j \\ne \\gamma_k$。',
              '$\\mathrm{rank}(\\gamma_j) = \\mathrm{rank}(o) + j$, so $\\gamma_j \\ne \\gamma_k$ whenever $j \\ne k$.',
            ),
            reason: text(
              '取 spine 的前 $n$ 步；每走一步 spineRank 增加一，所以不可能重复经过某个顶点。',
              'Take the first $n$ spine steps. Each increases spineRank by one, preventing any repeated vertex.',
            ),
          },
          {
            statement: text(
              '这条 $\\gamma$ 的权重为 $\\rho^n \\exp(s \\cdot \\operatorname{Re}(\\overline{e} \\cdot \\Delta\\gamma)) > 0$。',
              'The weight of this $\\gamma$ is $\\rho^n \\exp(s \\cdot \\operatorname{Re}(\\overline{e} \\cdot \\Delta\\gamma)) > 0$.',
            ),
            reason: text(
              '$\\rho$ 是正数，任意实数的指数也严格为正；$n = 0$ 时同样得到一项权重为一的空游走。',
              'The factor $\\rho$ is positive and a real exponential is strictly positive. At $n = 0$ the empty walk contributes weight one.',
            ),
          },
          {
            statement: text(
              '$Z_o(n) \\ge \\mathrm{weight}(\\gamma) > 0$，后面所有 $\\log Z_o(n)$ 都有正的真数。',
              '$Z_o(n) \\ge \\mathrm{weight}(\\gamma) > 0$, so every later $\\log Z_o(n)$ has a positive argument.',
            ),
            reason: text(
              '$\\gamma$ 属于有限求和集合，且其它权重非负，保留这一项就得到严格正下界。',
              'The walk $\\gamma$ belongs to the finite summation set and all other weights are nonnegative, so retaining this term gives strict positivity.',
            ),
          },
        ],
        next: text(
          '这个正性将用于偶数长度的对数次可加性，以及奇数长度夹逼时的两次取对数。',
          'This positivity will justify the logarithms in even-length subadditivity and both logarithmic bounds used to squeeze odd lengths.',
        ),
        evidence: {
          theorems: [
            'OAI.HoneycombForce.spine_nat_injective',
            'OAI.HoneycombForce.exists_mem_saws',
            'OAI.HoneycombForce.partition_pos',
          ],
          taskIds: ['partition_pos'],
          checkIds: ['check-7e61943f66e58b3bf32d'],
          source: { name: 'Submission.lean', line: 168, endLine: 186 },
        },
      },
      {
        id: 'translate-within-a-class',
        title: text('同类起点的配分和完全相同', 'Starting points in the same class have identical partition sums'),
        given: text(
          "两个起点 $o$、$o'$ 的 up 标记相同，则它们相差一个整格平移。",
          "If $o$ and $o'$ have the same up flag, an integer lattice translation takes one to the other.",
        ),
        claim: text(
          "对所有 $n$，$Z_o(n) = Z_{o'}(n)$。后续只需保留两个标准起点 $\\mathrm{up}(0,0)$ 和 $\\mathrm{down}(0,0)$。",
          "For every $n$, $Z_o(n) = Z_{o'}(n)$. It is enough to retain the two representatives $\\mathrm{up}(0,0)$ and $\\mathrm{down}(0,0)$.",
        ),
        because: text(
          '整格平移保持邻接和顶点互异，逆平移给出游走之间的双射。虽然每个点的位置都平移，终点减起点的位移 $\\Delta\\gamma$ 不变，所以每条对应游走的权重完全一致；对有限集合重排求和即可得到等式。',
          'Translation preserves adjacency and distinctness, and inverse translation gives a bijection of walks. Both endpoints shift by the same amount, so the displacement $\\Delta\\gamma$ and hence each corresponding weight are unchanged. Reindexing the finite sum gives the equality.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: text(
              "选整格向量 $z$ 使 $T_z(o) = o'$，并对游走逐点作 $T_z$。",
              "Choose an integer lattice vector $z$ with $T_z(o) = o'$ and translate each vertex of a walk by $T_z$.",
            ),
            reason: text(
              '同类起点具有相同的 up 标记，位置之差恰由整格平移实现；平移保持每条邻接边。',
              'The equal up flags make the displacement an integer lattice translation, which preserves every adjacency.',
            ),
          },
          {
            statement: text(
              '$T_{-z} \\circ T_z = \\mathrm{id}$，且 $\\Delta(T_z\\gamma) = (\\mathrm{endpoint} + z) - (\\mathrm{start} + z) = \\Delta\\gamma$。',
              '$T_{-z} \\circ T_z = \\mathrm{id}$ and $\\Delta(T_z\\gamma) = (\\mathrm{endpoint} + z) - (\\mathrm{start} + z) = \\Delta\\gamma$.',
            ),
            reason: text(
              '逆平移同时还原顶点互异性与整条路径；起终点增加的 $z$ 在位移中抵消。',
              'Inverse translation recovers the whole path and preserves distinctness. The added $z$ cancels from the endpoint-minus-start displacement.',
            ),
          },
          {
            statement: text(
              "$\\mathrm{weight}(T_z\\gamma) = \\mathrm{weight}(\\gamma)$，故 $\\sum_\\gamma \\mathrm{weight}(T_z\\gamma) = Z_o(n) = Z_{o'}(n)$。",
              "$\\mathrm{weight}(T_z\\gamma) = \\mathrm{weight}(\\gamma)$, hence reindexing the sum gives $Z_o(n) = Z_{o'}(n)$.",
            ),
            reason: text(
              '长度和位移都没有改变，配分和的两个参数也相同，因此双射下每个求和项逐一相等。',
              'Length, displacement and parameters remain unchanged, so corresponding terms are equal under the bijection of walk sets.',
            ),
          },
        ],
        next: text(
          '拆分长游走后，后缀起点会改变；这个等式把它的配分和归到 up、down 两个标准值，得到下一步的统一上界。',
          'A split walk has a suffix starting at a new vertex. This equality reduces its partition sum to one of two standard values, yielding the uniform bound in the next step.',
        ),
        evidence: {
          theorems: ['OAI.HoneycombForce.pT_partition', 'OAI.HoneycombForce.partition_eq_of_up_eq'],
          taskIds: ['partition_translation'],
          checkIds: ['check-7e61943f66e58b3bf32d'],
          source: { name: 'Submission.lean', line: 335, endLine: 353 },
        },
      },
      {
        id: 'split-a-walk',
        title: text('拆分游走，把长配分和压到乘积下面', 'Split a walk to bound a long partition sum by a product'),
        given: text(
          '把 $m + n$ 步自避游走 $\\gamma$ 拆成前 $m$ 步 $\\alpha$ 与从其中间顶点出发的后 $n$ 步 $\\beta$。',
          'Split an $(m+n)$-step self-avoiding walk $\\gamma$ into an $m$-step prefix $\\alpha$ and an $n$-step suffix $\\beta$ starting at the intermediate vertex.',
        ),
        claim: text(
          '$Z_o(m+n) \\le Z_o(m) \\cdot \\max\\{Z_{\\mathrm{up}}(n), Z_{\\mathrm{down}}(n)\\}$。',
          '$Z_o(m+n) \\le Z_o(m) \\cdot \\max\\{Z_{\\mathrm{up}}(n), Z_{\\mathrm{down}}(n)\\}$.',
        ),
        because: text(
          '前后两段各自仍然自避，且 $\\alpha$ 与 $\\beta$ 可唯一拼回 $\\gamma$，所以拆分映射单射。位移相加、$\\rho$ 的幂相乘，指数满足 $\\exp(a+b) = \\exp(a)\\exp(b)$，因此长游走权重等于两段权重之积。把求和范围扩到所有前后段组合只会增加非负和；再按后缀起点的两种类别，用上一阶段的平移等式及较大值控制每个后缀配分和。',
          'Both pieces remain self-avoiding and determine $\\gamma$ uniquely, so splitting is injective. Displacements add, powers of $\\rho$ multiply, and $\\exp(a+b) = \\exp(a)\\exp(b)$, so the original weight is the product of the two weights. Enlarging the sum to all prefix–suffix pairs only adds nonnegative terms. Translation invariance then reduces each suffix sum to its starting class and bounds it by the larger of the two standard values.',
        ),
        dependsOn: ['positive-partition', 'translate-within-a-class'],
        derivation: [
          {
            statement: text(
              '$\\gamma \\mapsto (\\alpha, \\beta)$ 是单射，$\\Delta\\gamma = \\Delta\\alpha + \\Delta\\beta$。',
              'The split $\\gamma \\mapsto (\\alpha, \\beta)$ is injective, with $\\Delta\\gamma = \\Delta\\alpha + \\Delta\\beta$.',
            ),
            reason: text(
              '保留前 $m$ 步和后 $n$ 步就能恢复全部顶点；中间顶点在两段的位移相加时抵消。',
              'The prefix and suffix determine all vertices of $\\gamma$, and the intermediate vertex cancels when their displacements are added.',
            ),
          },
          {
            statement: text(
              '$\\rho^{m+n}\\exp(s \\cdot \\mathrm{proj}(\\Delta\\alpha + \\Delta\\beta)) = \\mathrm{weight}(\\alpha) \\cdot \\mathrm{weight}(\\beta)$。',
              '$\\rho^{m+n}\\exp(s \\cdot \\mathrm{proj}(\\Delta\\alpha + \\Delta\\beta)) = \\mathrm{weight}(\\alpha) \\cdot \\mathrm{weight}(\\beta)$.',
            ),
            reason: text(
              '投影对位移可加，再用 $\\rho^{m+n} = \\rho^m\\rho^n$ 和 $\\exp(a+b) = \\exp(a)\\exp(b)$ 分开权重。',
              'The projection is additive; powers and the exponential of a sum then factor the weight into the two segment weights.',
            ),
          },
          {
            statement: text(
              '$Z_o(m+n) \\le \\sum_\\alpha \\mathrm{weight}(\\alpha) \\cdot Z_{\\mathrm{endpoint}(\\alpha)}(n)$。',
              '$Z_o(m+n) \\le \\sum_\\alpha \\mathrm{weight}(\\alpha) \\cdot Z_{\\mathrm{endpoint}(\\alpha)}(n)$.',
            ),
            reason: text(
              '把后缀扩展到所有从中点出发的自避游走，会加入一些与前缀相交的组合。新增项非负，因此给出上界。',
              'Allow every self-avoiding suffix from the intermediate vertex, including suffixes meeting the prefix. The added terms are nonnegative, so this enlarges the sum.',
            ),
          },
          {
            statement: text(
              '$Z_{\\mathrm{endpoint}(\\alpha)}(n) \\le M_n = \\max\\{Z_{\\mathrm{up}}(n), Z_{\\mathrm{down}}(n)\\}$，故 $Z_o(m+n) \\le Z_o(m) M_n$。',
              '$Z_{\\mathrm{endpoint}(\\alpha)}(n) \\le M_n = \\max\\{Z_{\\mathrm{up}}(n), Z_{\\mathrm{down}}(n)\\}$, giving $Z_o(m+n) \\le Z_o(m) M_n$.',
            ),
            reason: text(
              '每个中点属于两类之一，同类平移把其配分和换成相应标准值；公共上界 $M_n$ 可以提出前缀求和。',
              'Each intermediate vertex belongs to one of the two classes. Translation replaces its sum by the representative value, and the common bound $M_n$ factors out of the prefix sum.',
            ),
          },
        ],
        next: text(
          '当 $m$ 为偶数时，中间顶点与起点同类，可把 $\\max$ 改为原类配分和；当 $n = 1$ 时，保留 $\\max$ 将给出奇偶长度之间的双向比较。',
          'When $m$ is even, the intermediate vertex has the original class and the maximum can be replaced by that class value. When $n = 1$, retaining the maximum will provide the two comparisons connecting odd and even lengths.',
        ),
        evidence: {
          theorems: ['OAI.HoneycombForce.splitP_displacement', 'OAI.HoneycombForce.partition_split_le'],
          taskIds: ['partition_split_le'],
          checkIds: ['check-7e61943f66e58b3bf32d'],
          source: { name: 'Submission.lean', line: 655, endLine: 676 },
        },
      },
      {
        id: 'even-subadditivity',
        title: text(
          '偶数步回到同类，得到真正的次可加性',
          'Even prefixes return to the same class and give subadditivity',
        ),
        given: text(
          '蜂窝图每走一条边都会翻转 up 标记，因此任意 $2p$ 步前缀的终点与 $c$ 同类。',
          'Every honeycomb edge flips the up flag, so the endpoint of a $2p$-step prefix has the same class as $c$.',
        ),
        claim: text(
          '$Z_c(2(p+q)) \\le Z_c(2p) Z_c(2q)$，故 $u_{p+q} \\le u_p + u_q$，其中 $u_p = \\log Z_c(2p)$。up、down 两类分别满足这个结论。',
          '$Z_c(2(p+q)) \\le Z_c(2p) Z_c(2q)$, hence $u_{p+q} \\le u_p + u_q$ for $u_p = \\log Z_c(2p)$. This holds separately for both up and down classes.',
        ),
        because: text(
          '在前一步的拆分求和中，所有后缀起点现在都与 $c$ 同类，平移等式把每个后缀配分和都精确换为 $Z_c(2q)$，无需取两类的最大值。提出这个公共因子后得到乘积上界；所有配分和为正，取对数并展开乘积就得到次可加性。',
          'In the split sum, every suffix now starts in the class of $c$. Translation invariance replaces its sum exactly by $Z_c(2q)$, so no maximum over classes is needed. Factoring out this common quantity gives the product bound. Positivity permits taking logarithms and expanding the product, yielding subadditivity.',
        ),
        dependsOn: ['positive-partition', 'translate-within-a-class', 'split-a-walk'],
        derivation: [
          {
            statement: text(
              '$\\mathrm{up}(\\mathrm{endpoint}(\\alpha)) = \\mathrm{up}(c)$，只要 $\\alpha$ 的长度是 $2p$。',
              '$\\mathrm{up}(\\mathrm{endpoint}(\\alpha)) = \\mathrm{up}(c)$ whenever $\\alpha$ has length $2p$.',
            ),
            reason: text(
              '每条蜂窝图边翻转一次标记，偶数次翻转回到原标记，与前缀的具体形状无关。',
              'Each edge flips the flag once, so an even number of flips restores it regardless of the prefix shape.',
            ),
          },
          {
            statement: text(
              '$Z_{\\mathrm{endpoint}(\\alpha)}(2q) = Z_c(2q)$，故 $Z_c(2p+2q) \\le Z_c(2p) Z_c(2q)$。',
              '$Z_{\\mathrm{endpoint}(\\alpha)}(2q) = Z_c(2q)$, hence $Z_c(2p+2q) \\le Z_c(2p) Z_c(2q)$.',
            ),
            reason: text(
              '前一步的拆分和中，每个后缀因子现在都等于同一个标准值，因此直接提出该值，不再需要最大值。',
              'Every suffix factor in the split sum now equals the same representative value, so it can be factored out without taking a maximum.',
            ),
          },
          {
            statement: text(
              '$u_{p+q} = \\log Z_c(2(p+q)) \\le \\log Z_c(2p) + \\log Z_c(2q) = u_p + u_q$。',
              '$u_{p+q} = \\log Z_c(2(p+q)) \\le \\log Z_c(2p) + \\log Z_c(2q) = u_p + u_q$.',
            ),
            reason: text(
              '两因子严格为正，允许用 $\\log$ 的单调性及乘积公式；对 up 和 down 分别应用同一计算。',
              'Both factors are positive, so monotonicity of $\\log$ and its product formula apply. Perform this calculation separately for up and down.',
            ),
          },
        ],
        next: text(
          'Fekete 引理还要求 $u_p/p$ 有下界；下一步用一条明确的自避游走给出与 $p$ 无关的实数下界。',
          'To apply the finite-limit form of Fekete, we also need a lower bound on $u_p/p$. The next step obtains one from an explicit self-avoiding walk.',
        ),
        evidence: {
          theorems: [
            'OAI.HoneycombForce.partition_split_le_same',
            'OAI.HoneycombForce.even_log_subadditive_up',
            'OAI.HoneycombForce.even_log_subadditive_down',
          ],
          taskIds: ['even_log_subadditive_up', 'even_log_subadditive_down'],
          checkIds: ['check-7e61943f66e58b3bf32d'],
          source: { name: 'Submission.lean', line: 839, endLine: 860 },
        },
      },
      {
        id: 'bound-even-growth-from-below',
        title: text(
          '一条直线游走阻止对数增长率掉到负无穷',
          'One explicit walk prevents the logarithmic rate from falling to minus infinity',
        ),
        given: text(
          '从任一标准起点 $c$ 沿 spine 走 $2p$ 步，终点相对起点的位移是实数 $p$；该游走没有重复顶点。',
          'The spine walk of length $2p$ from either representative $c$ has displacement $p$ along the real axis and has no repeated vertices.',
        ),
        claim: text(
          '$Z_c(2p) \\ge \\rho^{2p} \\exp(-|s| p |\\operatorname{Re} e|)$，所以对 $p \\ge 1$ 有 $u_p/p \\ge 2\\log\\rho - |s||\\operatorname{Re} e|$。',
          '$Z_c(2p) \\ge \\rho^{2p} \\exp(-|s| p |\\operatorname{Re} e|)$, so for $p \\ge 1$, $u_p/p \\ge 2\\log\\rho - |s||\\operatorname{Re} e|$.',
        ),
        because: text(
          '保留配分和中这一个正项即可下估整个和。它的投影为 $p \\cdot \\operatorname{Re} e$，而 $s \\cdot p \\cdot \\operatorname{Re} e \\ge -|s| p |\\operatorname{Re} e|$，指数函数单调便给出权重下界。取对数后得到 $2p\\log\\rho - |s| p |\\operatorname{Re} e|$，除以正数 $p$ 即得固定下界；源码另外把 $p = 0$ 的值 $0$ 与该下界取最小值。',
          'Keeping this one positive summand bounds the full sum from below. Its projection is $p \\cdot \\operatorname{Re} e$, and $s \\cdot p \\cdot \\operatorname{Re} e \\ge -|s| p |\\operatorname{Re} e|$, so monotonicity of the exponential gives the weight bound. Taking logarithms gives $2p\\log\\rho - |s| p |\\operatorname{Re} e|$; dividing by positive $p$ gives a constant lower bound. The code also includes the $p = 0$ value of zero by taking the minimum with zero.',
        ),
        dependsOn: ['positive-partition'],
        derivation: [
          {
            statement: text(
              '选 $2p$ 步 spine 游走 $\\gamma$，则 $\\Delta\\gamma = p$，投影为 $p \\cdot \\operatorname{Re} e$。',
              'Choose the $2p$-step spine walk $\\gamma$. Then $\\Delta\\gamma = p$ and its projection is $p \\cdot \\operatorname{Re} e$.',
            ),
            reason: text(
              '源码分别计算了 up、down 起点的偶数步终点；两种情形减去各自起点后都得到实位移 $p$。',
              'The source computes the even-step endpoint for each starting class. Subtracting its respective starting position gives real displacement $p$ in both cases.',
            ),
          },
          {
            statement: text(
              '$s \\cdot p \\cdot \\operatorname{Re} e \\ge -|s \\cdot p \\cdot \\operatorname{Re} e| = -|s| p |\\operatorname{Re} e|$。',
              '$s \\cdot p \\cdot \\operatorname{Re} e \\ge -|s \\cdot p \\cdot \\operatorname{Re} e| = -|s| p |\\operatorname{Re} e|$.',
            ),
            reason: text(
              '使用实数总不小于其绝对值的相反数，再用 $p \\ge 0$ 去掉 $|p|$。这对任意正负参数 $s$ 都成立。',
              'Every real number is at least minus its absolute value. Since $p \\ge 0$, $|p| = p$; the inequality allows either sign of $s$.',
            ),
          },
          {
            statement: text(
              '$Z_c(2p) \\ge \\mathrm{weight}(\\gamma) \\ge \\rho^{2p} \\exp(-|s| p |\\operatorname{Re} e|)$。',
              '$Z_c(2p) \\ge \\mathrm{weight}(\\gamma) \\ge \\rho^{2p} \\exp(-|s| p |\\operatorname{Re} e|)$.',
            ),
            reason: text(
              '先用单个求和项下估配分和，再用指数函数的单调性把上一行代入权重。',
              'Bound the sum below by one term, then use monotonicity of the exponential to apply the preceding inequality to its weight.',
            ),
          },
          {
            statement: text(
              '$p \\ge 1$ 时 $u_p/p \\ge 2\\log\\rho - |s||\\operatorname{Re} e|$；加入 $p = 0$ 后可统一用 $\\min\\{0, 2\\log\\rho - |s||\\operatorname{Re} e|\\}$。',
              'For $p \\ge 1$, $u_p/p \\ge 2\\log\\rho - |s||\\operatorname{Re} e|$; including $p = 0$ gives the common lower bound $\\min\\{0, 2\\log\\rho - |s||\\operatorname{Re} e|\\}$.',
            ),
            reason: text(
              '对严格正的下界取对数，把 $\\log(\\rho^{2p})$ 化成 $2p\\log\\rho$，再除以 $p$。源码在 $p = 0$ 时的商为零，所以用 $\\min$ 把该项一并纳入。',
              'Take logarithms of the positive bound, expand $\\log(\\rho^{2p}) = 2p\\log\\rho$ and divide by $p$. The formal quotient at $p = 0$ is zero, so taking the minimum includes that term too.',
            ),
          },
        ],
        next: text(
          '将这个实数下界与 $u$ 的次可加性一起交给 Fekete，即可得到有限极限 $A$；归一化为实际步数时再除以二。',
          'Together with subadditivity this real lower bound gives a finite Fekete limit $A$. Dividing by the actual walk length will contribute one further factor of one half.',
        ),
        evidence: {
          theorems: [
            'OAI.HoneycombForce.partition_up_even_ge',
            'OAI.HoneycombForce.partition_down_even_ge',
            'OAI.HoneycombForce.even_log_bddBelow_up',
            'OAI.HoneycombForce.even_log_bddBelow_down',
          ],
          taskIds: ['even_log_bddBelow_up', 'even_log_bddBelow_down'],
          checkIds: ['check-7e61943f66e58b3bf32d'],
          source: { name: 'Submission.lean', line: 437, endLine: 458 },
        },
      },
      {
        id: 'fekete-even-limit',
        title: text('Fekete 给出偶子列的有限极限', 'Fekete yields a finite limit for the even subsequence'),
        given: text(
          '$u_p = \\log Z_c(2p)$ 次可加，且 $u_p/p$ 在实数中有下界。',
          'The sequence $u_p = \\log Z_c(2p)$ is subadditive and $u_p/p$ is bounded below in $\\mathbb{R}$.',
        ),
        claim: text(
          '存在有限 $A \\in \\mathbb{R}$ 使 $u_p/p \\to A$，因此 $b_{2p} = \\log Z_c(2p)/(2p) \\to A/2$。',
          'There is a finite $A \\in \\mathbb{R}$ with $u_p/p \\to A$, and therefore $b_{2p} = \\log Z_c(2p)/(2p) \\to A/2$.',
        ),
        because: text(
          '对次可加序列应用源码的 Subadditive.tendsto_lim，上一阶段的下界排除了负无穷的情形。注意 Fekete 的指标是 $p$，而游走长度是 $2p$；对所有 $p \\ge 1$，$b_{2p} = (u_p/p)/2$，所以极限也必须除以二。',
          'The source applies Subadditive.tendsto_lim. The lower bound from the preceding step rules out minus infinity. Fekete normalizes by the index $p$, whereas the walk length is $2p$. For $p \\ge 1$, $b_{2p} = (u_p/p)/2$, so the limit must also be divided by two.',
        ),
        dependsOn: ['even-subadditivity', 'bound-even-growth-from-below'],
        derivation: [
          {
            statement: text(
              '$u_{p+q} \\le u_p + u_q$，且 $\\{u_p/p : p \\in \\mathbb{N}\\}$ 在 $\\mathbb{R}$ 中有下界。',
              '$u_{p+q} \\le u_p + u_q$ and $\\{u_p/p : p \\in \\mathbb{N}\\}$ is bounded below in $\\mathbb{R}$.',
            ),
            reason: text(
              '把偶数长度的乘积上界与 spine 的对数下界并在一起，恰好得到源码 Fekete 引理需要的两个假设。',
              'The even-length product bound and the spine logarithmic bound supply exactly the two hypotheses of the Fekete lemma used in the source.',
            ),
          },
          {
            statement: text(
              '由此存在 $A \\in \\mathbb{R}$，使 $u_p/p \\to A$。',
              'Consequently there is $A \\in \\mathbb{R}$ such that $u_p/p \\to A$.',
            ),
            reason: text(
              '次可加性给出归一化极限，下界排除向负无穷发散；$u_1$ 本身有限又提供有限上界。',
              'Subadditivity gives the normalized limit. The lower bound rules out divergence to minus infinity, while the finite value $u_1$ supplies a finite upper bound.',
            ),
          },
          {
            statement: text(
              '$p \\ge 1$ 时 $b_{2p} = \\log Z_c(2p)/(2p) = (u_p/p)/2$，因此 $b_{2p} \\to A/2$。',
              'For $p \\ge 1$, $b_{2p} = \\log Z_c(2p)/(2p) = (u_p/p)/2$, so $b_{2p} \\to A/2$.',
            ),
            reason: text(
              'Fekete 除的是指标 $p$，题目除的是实际步数 $2p$；这一个二倍尺度必须保留到极限中。',
              'Fekete divides by the index $p$, whereas the target divides by the actual length $2p$. The factor of two must therefore remain in the limit.',
            ),
          },
        ],
        next: text(
          '现在只知道偶数长度收敛。下一步用相邻的两个偶数长度 $2p$、$2p+2$，把中间的奇数长度 $2p+1$ 夹在同一个极限两边。',
          'Only the even lengths have converged so far. Next we use the neighbouring even lengths $2p$ and $2p+2$ to squeeze the intermediate odd length $2p+1$ toward the same limit.',
        ),
        evidence: {
          theorems: ['OAI.HoneycombForce.glue_logPartition_converges'],
          taskIds: ['glue_logPartition_converges'],
          checkIds: ['check-7e61943f66e58b3bf32d'],
          source: { name: 'Submission.lean', line: 1018, endLine: 1038 },
        },
      },
      {
        id: 'squeeze-the-odd-lengths',
        title: text('用单步代价夹住每个奇数长度', 'Squeeze odd lengths using a fixed one-step cost'),
        given: text(
          '取 $M = \\max\\{Z_{\\mathrm{up}}(1), Z_{\\mathrm{down}}(1)\\} > 0$，$C = \\log M$。拆分不等式给出 $Z_c(2p+1) \\le Z_c(2p) M$ 及 $Z_c(2p+2) \\le Z_c(2p+1) M$。',
          'Set $M = \\max\\{Z_{\\mathrm{up}}(1), Z_{\\mathrm{down}}(1)\\} > 0$ and $C = \\log M$. Splitting gives $Z_c(2p+1) \\le Z_c(2p) M$ and $Z_c(2p+2) \\le Z_c(2p+1) M$.',
        ),
        claim: text(
          '$b_{2p+2} \\cdot \\frac{2p+2}{2p+1} - \\frac{C}{2p+1} \\le b_{2p+1} \\le b_{2p} \\cdot \\frac{2p}{2p+1} + \\frac{C}{2p+1}$，从而 $b_{2p+1} \\to A/2$。',
          '$b_{2p+2} \\cdot \\frac{2p+2}{2p+1} - \\frac{C}{2p+1} \\le b_{2p+1} \\le b_{2p} \\cdot \\frac{2p}{2p+1} + \\frac{C}{2p+1}$, hence $b_{2p+1} \\to A/2$.',
        ),
        because: text(
          '第一条拆分式取对数、除以 $2p+1$ 给出上界；第二条移项后给出下界。两边的偶子列及其一次平移都趋于 $A/2$，系数 $2p/(2p+1)$ 与 $(2p+2)/(2p+1)$ 都趋于一，而固定的 $C$ 除以 $2p+1$ 趋于零。因此上下界趋于同一个值，夹逼得到奇子列极限。',
          'Taking logarithms of the first split bound and dividing by $2p+1$ gives the upper bound; rearranging the second gives the lower bound. The even subsequence and its shift both tend to $A/2$, the two ratios tend to one, and the fixed $C$ divided by $2p+1$ tends to zero. Both bounds therefore tend to the same value, so the squeeze theorem gives the odd limit.',
        ),
        dependsOn: ['positive-partition', 'split-a-walk', 'fekete-even-limit'],
        derivation: [
          {
            statement: text(
              '$Z_c(2p+1) \\le Z_c(2p) M$，且 $Z_c(2p+2) \\le Z_c(2p+1) M$。',
              '$Z_c(2p+1) \\le Z_c(2p) M$ and $Z_c(2p+2) \\le Z_c(2p+1) M$.',
            ),
            reason: text(
              '在拆分上界中把后段长度固定为一；分别从偶数长度和奇数长度拆出这一步。$M > 0$ 是两类一步配分和的最大值。',
              'Fix suffix length one in the split bound, once after an even prefix and once after an odd prefix. The positive $M$ is the maximum of the two one-step partition sums.',
            ),
          },
          {
            statement: text(
              '$\\log Z_c(2p+2) - C \\le \\log Z_c(2p+1) \\le \\log Z_c(2p) + C$，其中 $C = \\log M$。',
              '$\\log Z_c(2p+2) - C \\le \\log Z_c(2p+1) \\le \\log Z_c(2p) + C$, with $C = \\log M$.',
            ),
            reason: text(
              '各配分和为正，可以取对数。左界来自第二条不等式移项；$C$ 无须假设非负。',
              'Positivity permits taking logarithms. Rearranging the second inequality gives the lower bound; $C$ need not be nonnegative.',
            ),
          },
          {
            statement: text(
              '除以 $2p+1$：$b_{2p+2} \\cdot \\frac{2p+2}{2p+1} - \\frac{C}{2p+1} \\le b_{2p+1} \\le b_{2p} \\cdot \\frac{2p}{2p+1} + \\frac{C}{2p+1}$。',
              'Divide by $2p+1$: $b_{2p+2} \\cdot \\frac{2p+2}{2p+1} - \\frac{C}{2p+1} \\le b_{2p+1} \\le b_{2p} \\cdot \\frac{2p}{2p+1} + \\frac{C}{2p+1}$.',
            ),
            reason: text(
              '分母严格为正，不等号方向保持；把两侧的对数分别改写成偶数长度的归一化值。',
              'The denominator is positive, preserving both inequalities. Rewrite the two outer logarithms as their normalized even-length values.',
            ),
          },
          {
            statement: text(
              '两侧都趋于 $A/2$，因为两个比值 $\\to 1$、$C/(2p+1) \\to 0$；故 $b_{2p+1} \\to A/2$。',
              'Both outer expressions tend to $A/2$: the ratios tend to $1$ and $C/(2p+1)$ tends to $0$. Hence $b_{2p+1} \\to A/2$.',
            ),
            reason: text(
              '$b_{2p}$ 与其移位 $b_{2p+2}$ 具有相同极限。将上下界夹到一起，就补上了偶数子列没有覆盖的全部奇数长度。',
              'The even subsequence and its one-index shift have the same limit. The squeeze theorem therefore supplies all the odd lengths missing from the even subsequence.',
            ),
          },
        ],
        next: text(
          '偶、奇子列现在收敛到相同值，下一步合并为全序列，再把标准起点的结论移回任意 $o$。',
          'Both parity subsequences now have the same limit. The next step combines them into the full sequence and transfers the result from the representative to arbitrary $o$.',
        ),
        evidence: {
          theorems: ['OAI.HoneycombForce.glue_logPartition_converges'],
          taskIds: ['glue_logPartition_converges'],
          checkIds: ['check-7e61943f66e58b3bf32d'],
          source: { name: 'Submission.lean', line: 1139, endLine: 1159 },
        },
      },
      {
        id: 'all-lengths-all-starts',
        title: text('合并奇偶，再回到任意起点', 'Combine parities and return to any starting point'),
        given: text(
          '对每个标准起点 $c$，$b_{2p}$ 与 $b_{2p+1}$ 都趋于其对应的 $A/2$；任意 $o$ 与其中一个 $c$ 同类。',
          'For each representative $c$, both $b_{2p}$ and $b_{2p+1}$ tend to its corresponding $A/2$. Every $o$ belongs to one of the two classes.',
        ),
        claim: text(
          '$\\log Z_o(n)/n$ 在全部自然数长度上收敛，并且极限就是定义中的 $\\mathrm{freeEnergy}(o, e, s)$。',
          'The full sequence $\\log Z_o(n)/n$ converges, and its limit is exactly the defined $\\mathrm{freeEnergy}(o, e, s)$.',
        ),
        because: text(
          '给定一个极限邻域，分别取偶、奇子列进入邻域的指标上界，再取两者最大值的两倍；此后的每个 $n$ 不论奇偶都落入邻域。平移等式使任意 $o$ 的序列逐项等于其标准起点的序列，因而也收敛；freeEnergy 定义为该序列的 limUnder，既已证明存在极限，就可用 tendsto_nhds_limUnder 得到目标。两类起点各自完成这一步，无需先证明它们的极限相等。',
          'For a neighbourhood of the limit, choose entry thresholds for the even and odd subsequences and take twice their maximum. Every later $n$ then lies in the neighbourhood, regardless of parity. Translation makes the sequence from $o$ termwise equal to that from its class representative. Since freeEnergy is defined as limUnder of this sequence and a limit exists, tendsto_nhds_limUnder gives the target. The argument is completed separately for each class; it does not require identifying their two limits.',
        ),
        dependsOn: ['translate-within-a-class', 'fekete-even-limit', 'squeeze-the-odd-lengths'],
        derivation: [
          {
            statement: text(
              '给定 $\\varepsilon > 0$，分别取 $P_0$、$P_1$，使 $p \\ge P_0$ 时 $|b_{2p} - A/2| < \\varepsilon$，$p \\ge P_1$ 时 $|b_{2p+1} - A/2| < \\varepsilon$。',
              'Given $\\varepsilon > 0$, choose $P_0$ and $P_1$ so the even error is below $\\varepsilon$ for $p \\ge P_0$ and the odd error is below $\\varepsilon$ for $p \\ge P_1$.',
            ),
            reason: text(
              '这是两条子列收敛的定义；它们进入同一个极限 $A/2$ 的邻域，但可以有不同的进入时间。',
              'This is convergence of the two subsequences. They approach the same $A/2$ neighbourhood, possibly after different thresholds.',
            ),
          },
          {
            statement: text(
              '令 $P = \\max\\{P_0, P_1\\}$。$n \\ge 2P$ 时写成 $n = 2p$ 或 $n = 2p+1$，均有 $p \\ge P$。',
              'Set $P = \\max\\{P_0, P_1\\}$. For $n \\ge 2P$, write $n = 2p$ or $n = 2p+1$; in either case $p \\ge P$.',
            ),
            reason: text(
              '自然数的奇偶分解覆盖全部 $n$，因此两条子列的共同尾部控制整个序列的尾部。',
              'The parity decomposition covers every natural number, so their common tails control the entire sequence tail.',
            ),
          },
          {
            statement: text(
              '若 $o$ 与标准起点 $c$ 同类，则 $\\log Z_o(n)/n = \\log Z_c(n)/n \\to A_c/2$。',
              'If $o$ and representative $c$ have the same class, $\\log Z_o(n)/n = \\log Z_c(n)/n \\to A_c/2$.',
            ),
            reason: text(
              '同类平移给出逐项相等，所以收敛直接传回 $o$。$A_c$ 可以依赖起点类别，这里不需要比较两类极限。',
              'Translation gives termwise equality and transfers convergence to $o$. The value $A_c$ may depend on the starting class; no comparison of the two class limits is required.',
            ),
          },
          {
            statement: text(
              '该序列既然趋于实数极限，其 limUnder 就等于这个极限，即 $\\mathrm{freeEnergy}(o, e, s)$。',
              'Since the sequence has a real limit, its limUnder equals that limit, namely $\\mathrm{freeEnergy}(o, e, s)$.',
            ),
            reason: text(
              '最后才使用 freeEnergy 的定义识别极限值；没有在收敛证明之前假定 limUnder 自动具有极限性质。',
              'Only after proving convergence do we identify the limit using the definition of freeEnergy; the definition of limUnder alone was not used as a convergence claim.',
            ),
          },
        ],
        next: text(
          '这正是 logPartition_tendsto 的结论：归一化对数配分和收敛到 freeEnergy，覆盖任意 $e$、$s$ 与起点 $o$。',
          'This is precisely logPartition_tendsto: the normalized logarithmic partition sum converges to freeEnergy for every $e$, $s$ and starting vertex $o$.',
        ),
        evidence: {
          theorems: ['OAI.HoneycombForce.glue_even_odd', 'OAI.HoneycombForce.logPartition_tendsto'],
          taskIds: ['glue_even_odd', 'initial_goal_1'],
          checkIds: ['check-7e61943f66e58b3bf32d'],
          source: { name: 'Submission.lean', line: 990, endLine: 1010 },
        },
      },
    ],
  },
  {
    recordId: 'openai_three_state_supercritical',
    runId: '76087917-e598-4ed8-be9e-06de27f4e5d0',
    proofSha256: '7ed9c39ce9036a21f69e05178619450e822ab5c5cee99524f08c202a78894d48',
    title: text(
      '用叶节点的信号与二阶矩证明超临界重构',
      'Proving supercritical reconstruction from leaf signal and second moments',
    ),
    strategy: text(
      '用中心化叶计数保留根状态的均值信号，分别控制正则树与 Poisson 树的二阶矩。均值差与二阶矩给出不随深度消失的总变差下界，再由信息单调性得到正的重构优势极限。',
      'Retain the root signal in a centred leaf count and bound second moments separately for regular and Poisson trees. The mean gap and moment bounds give a uniform TV lower bound; information monotonicity then yields a positive reconstruction limit.',
    ),
    stages: [
      {
        title: text('提取根状态信号', 'Extract the root signal'),
        summary: text(
          '验证 $K\\varphi = \\lambda\\varphi$，构造实际叶数中心化的统计量，并精确算出两种根状态的均值差 $(a\\lambda)^n$。',
          'Verify $K\\varphi = \\lambda\\varphi$, centre by the actual leaf count, and compute the exact conditional mean gap $(a\\lambda)^n$ between two root states.',
        ),
        stepIds: ['channel-and-signal', 'leaf-statistic', 'mean-separation'],
      },
      {
        title: text('分别控制两类树', 'Bound the two tree models'),
        summary: text(
          '正则分支与 Poisson 分支各自建立二阶矩递推，分别得到 $Qs^n$、$Cs^n$ 上界；两条支线随后使用同一分布距离估计。',
          'Derive separate second-moment recurrences with bounds $Qs^n$ and $Cs^n$. Both branches then feed the same estimate for the distance between observation laws.',
        ),
        stepIds: ['regular-second-moment', 'poisson-second-moment'],
      },
      {
        title: text('得到正的重构极限', 'Obtain a positive reconstruction limit'),
        summary: text(
          '先推出 $\\mathrm{TV} \\ge 1/(4D)$，再转为优势 $A_n \\ge 1/(12D)$；优势单调不增，因此收敛且极限仍严格为正。',
          'Obtain $\\mathrm{TV} \\ge 1/(4D)$, then $A_n \\ge 1/(12D)$. Since the advantage is nonincreasing, it converges and its limit remains strictly positive.',
        ),
        stepIds: ['separate-observation-laws', 'posterior-advantage-bound', 'positive-limit'],
      },
    ],
    goal: text(
      '三状态对称信道满足 $-1/2 \\le \\lambda \\le 1$。证明在 $b \\ge 2$ 的正则树上，$b\\lambda^2 > 1$ 蕴含重构优势趋于正极限；在均值 $d > 1$ 的 Poisson 分支树上，$d\\lambda^2 > 1$ 也蕴含同样结论。',
      'For the symmetric three-state channel with $-1/2 \\le \\lambda \\le 1$, prove that the reconstruction advantage tends to a positive limit when $b\\lambda^2 > 1$ on a $b$-regular tree with $b \\ge 2$, and when $d\\lambda^2 > 1$ on a Poisson branching tree with mean $d > 1$.',
    ),
    notation: text(
      '$K(i,j)$ 对角为 $(1+2\\lambda)/3$，非对角为 $(1-\\lambda)/3$。令 $\\varphi(i) = 1_{\\{i=1\\}} - 1/3$；$N_n$ 是第 $n$ 层状态 $1$ 的叶数，$T_n$ 是该层总叶数，$S_n = N_n - T_n/3$。$\\mathbb{E}_i$ 表示根状态固定为 $i$ 的期望，$P_i^n$ 表示相应观测分布。',
      '$K(i,j) = (1+2\\lambda)/3$ on the diagonal and $(1-\\lambda)/3$ off it. Put $\\varphi(i) = 1_{\\{i=1\\}} - 1/3$. Let $N_n$ count state-1 leaves, $T_n$ count all leaves, and $S_n = N_n - T_n/3$. $\\mathbb{E}_i$ is expectation with root state $i$, and $P_i^n$ is the resulting observation law.',
    ),
    steps: [
      {
        id: 'channel-and-signal',
        title: text('把信道的衰减率落实到一个中心化函数', 'Identify the channel decay on a centred state function'),
        given: text(
          '$-1/2 \\le \\lambda \\le 1$，$\\varphi(1) = 2/3$、$\\varphi(0) = \\varphi(2) = -1/3$，因此 $\\sum_i \\varphi(i) = 0$。',
          'Assume $-1/2 \\le \\lambda \\le 1$. Then $\\varphi(1) = 2/3$ and $\\varphi(0) = \\varphi(2) = -1/3$, so $\\sum_i \\varphi(i) = 0$.',
        ),
        claim: text(
          '$K(i,j) \\ge 0$、$\\sum_j K(i,j) = 1$，且 $\\sum_j K(i,j)\\varphi(j) = \\lambda\\varphi(i)$。另外 $\\varphi(1) - \\varphi(0) = 1$、$\\varphi(i)^2 \\le 4/9$。',
          '$K(i,j) \\ge 0$ and $\\sum_j K(i,j) = 1$, while $\\sum_j K(i,j)\\varphi(j) = \\lambda\\varphi(i)$. Also $\\varphi(1) - \\varphi(0) = 1$ and $\\varphi(i)^2 \\le 4/9$.',
        ),
        because: text(
          '参数下界使对角项非负，上界使非对角项非负；一行包含一个对角项与两个非对角项，和恰为一。写 $K(i,j) = (1-\\lambda)/3 + \\lambda \\cdot 1_{\\{i=j\\}}$，乘 $\\varphi(j)$ 求和时常量部分因 $\\sum\\varphi = 0$ 消失，只剩 $\\lambda\\varphi(i)$。函数的三个具体值同时给出状态间差与平方上界。',
          'The lower parameter bound makes the diagonal nonnegative and the upper bound does the same off the diagonal. One diagonal and two off-diagonal entries sum to one. Write $K(i,j) = (1-\\lambda)/3 + \\lambda \\cdot 1_{\\{i=j\\}}$; after multiplication by $\\varphi(j)$, the constant part vanishes because $\\sum\\varphi = 0$, leaving $\\lambda\\varphi(i)$. The three explicit function values give both the state separation and the square bound.',
        ),
        dependsOn: [],
        derivation: [
          {
            statement: text(
              '$-1/2 \\le \\lambda \\le 1 \\implies (1+2\\lambda)/3 \\ge 0$、$(1-\\lambda)/3 \\ge 0$。',
              '$-1/2 \\le \\lambda \\le 1$ implies $(1+2\\lambda)/3 \\ge 0$ and $(1-\\lambda)/3 \\ge 0$.',
            ),
            reason: text(
              '第一项对应同状态转移，第二项对应两个不同状态转移；参数区间使三者都能作为概率。',
              'The first expression is the diagonal transition and the second is each off-diagonal transition. The parameter range makes every entry nonnegative.',
            ),
          },
          {
            statement: text(
              '$\\sum_j K(i,j) = [(1+2\\lambda) + 2(1-\\lambda)]/3 = 1$。',
              '$\\sum_j K(i,j) = [(1+2\\lambda) + 2(1-\\lambda)]/3 = 1$.',
            ),
            reason: text(
              '一行恰有一个对角元和两个非对角元，$\\lambda$ 的两组项在求和时抵消。',
              'Each row has one diagonal and two off-diagonal entries; the $\\lambda$ contributions cancel in the sum.',
            ),
          },
          {
            statement: text(
              '$\\sum_j K(i,j)\\varphi(j) = \\frac{1-\\lambda}{3}\\sum_j \\varphi(j) + \\lambda\\varphi(i) = \\lambda\\varphi(i)$。',
              '$\\sum_j K(i,j)\\varphi(j) = \\frac{1-\\lambda}{3}\\sum_j \\varphi(j) + \\lambda\\varphi(i) = \\lambda\\varphi(i)$.',
            ),
            reason: text(
              '把 $K$ 写成常量矩阵加 $\\lambda$ 倍单位矩阵，再使用 $\\varphi(0) + \\varphi(1) + \\varphi(2) = 0$。',
              'Write $K$ as a constant matrix plus $\\lambda$ times the identity, then use $\\varphi(0) + \\varphi(1) + \\varphi(2) = 0$.',
            ),
          },
          {
            statement: text(
              '$\\varphi(1) - \\varphi(0) = 2/3 - (-1/3) = 1$；$\\max_i \\varphi(i)^2 = 4/9$。',
              '$\\varphi(1) - \\varphi(0) = 2/3 - (-1/3) = 1$, and $\\max_i \\varphi(i)^2 = 4/9$.',
            ),
            reason: text(
              '前一个数将给出根状态的精确均值差，后一个数将给出二阶矩递推中的统一误差上界。',
              'The first value supplies the exact conditional mean gap, and the second supplies a uniform bound in the second-moment recurrence.',
            ),
          },
        ],
        next: text(
          '$K\\varphi = \\lambda\\varphi$ 决定每代平均信号乘以 $\\lambda$；$\\varphi^2 \\le 4/9$ 则会控制二阶矩递推中的额外项。',
          'The identity $K\\varphi = \\lambda\\varphi$ supplies a factor $\\lambda$ in the mean signal at each generation. The bound $\\varphi^2 \\le 4/9$ will control the extra terms in the second-moment recurrences.',
        ),
        evidence: {
          theorems: [
            'OAI.ThreeState.channel_nonneg',
            'OAI.ThreeState.channel_sum',
            'OAI.ThreeState.channel_eigen',
            'OAI.ThreeState.channel_mul_eSpin',
          ],
          taskIds: ['initial_goal_1', 'initial_goal_2', 'channel_eigen'],
          checkIds: ['check-76a9e8c07ca038884cc3'],
          source: { name: 'Submission.lean', line: 150, endLine: 168 },
        },
      },
      {
        id: 'leaf-statistic',
        title: text('用可观察的叶计数构造信号', 'Construct an observable signal from leaf counts'),
        given: text(
          '深度零观测就是根状态；下一层观测是各子树观测构成的多重集。leafSum 在叶上取 $\\varphi$，并对所有子树递归求和。',
          'At depth zero the observation is the root state; a deeper observation is a multiset of subtree observations. The statistic leafSum evaluates $\\varphi$ at leaves and recursively sums over subtrees.',
        ),
        claim: text(
          '$\\mathrm{leafSum}(\\varphi, n) = S_n = N_n - T_n/3$。正则树中 $T_n = b^n$ 是确定值，所以 $S_n = N_n - b^n/3$；Poisson 树中必须保留随机的 $T_n$。',
          '$\\mathrm{leafSum}(\\varphi, n) = S_n = N_n - T_n/3$. On the regular tree $T_n = b^n$ deterministically, so $S_n = N_n - b^n/3$. On the Poisson tree $T_n$ remains random.',
        ),
        because: text(
          '零层时 $\\varphi(i) = 1_{\\{i=1\\}} - 1/3$，正是一次状态 $1$ 计数减去总数的三分之一。后继层中，$N$、$T$ 与 leafSum 都按子树相加，因而等式由归纳保持。对于正则分支，每个顶点始终产生 $b$ 个子节点，总叶数是 $b^n$；随机分支则不能把实际叶数替换为它的均值 $d^n$。',
          'At depth zero, $\\varphi(i) = 1_{\\{i=1\\}} - 1/3$ is the state-1 count minus one third of the total. At a successor level $N$, $T$ and leafSum all add over the same subtrees, so induction preserves the identity. Deterministic branching gives exactly $b^n$ leaves. Under random branching, the actual leaf count cannot be replaced by its mean $d^n$.',
        ),
        dependsOn: ['channel-and-signal'],
        derivation: [
          {
            statement: text(
              '$S_0(i) = 1_{\\{i=1\\}} - 1/3 = \\varphi(i)$。',
              '$S_0(i) = 1_{\\{i=1\\}} - 1/3 = \\varphi(i)$.',
            ),
            reason: text(
              '深度零只有根这一个叶节点，所以总数为一，状态一计数由根状态决定。',
              'At depth zero the root is the only leaf, so the total is one and its state determines the state-1 count.',
            ),
          },
          {
            statement: text(
              '$S_{n+1} = \\sum_{\\mathrm{children}}(N_n - T_n/3) = \\sum_{\\mathrm{children}} S_n$。',
              '$S_{n+1} = \\sum_{\\mathrm{children}}(N_n - T_n/3) = \\sum_{\\mathrm{children}} S_n$.',
            ),
            reason: text(
              '$N$、$T$ 都对各子树相加，把减法分配进同一个子树和后，得到 leafSum 的递归式。',
              'Both $N$ and $T$ add over subtrees. Distributing the subtraction through their common sum gives precisely the leafSum recursion.',
            ),
          },
          {
            statement: text(
              '正则树用 $T_n = b^n$；Poisson 树保留 $S_n = N_n - T_n/3$，逐个观测计算实际 $T_n$。',
              'Use $T_n = b^n$ on the regular tree; on the Poisson tree retain $S_n = N_n - T_n/3$ with the actual $T_n$ in each observation.',
            ),
            reason: text(
              '随机树的总叶数会随观测改变。把它提前换成期望 $d^n$ 会改变统计量，也会改变随后展开的二阶矩。',
              'The total leaf count varies with a random-tree observation. Replacing it by its expectation $d^n$ would change both the statistic and the subsequent second-moment expansion.',
            ),
          },
        ],
        next: text(
          '下一步分别计算 $N_n$ 和 $T_n$ 的条件均值，相减得到 $S_n$ 的精确均值；二阶矩也将按这个实际中心化方式展开。',
          'Next compute the conditional means of $N_n$ and $T_n$ and subtract to obtain the exact mean of $S_n$. The second moment will use this same actual centring.',
        ),
        evidence: {
          theorems: ['OAI.ThreeState.leafSum', 'OAI.ThreeState.leafSum_eSpin_eq'],
          taskIds: ['leaf_sum_def', 'leaf_sum_succ'],
          checkIds: ['check-76a9e8c07ca038884cc3'],
          source: { name: 'Submission.lean', line: 821, endLine: 842 },
        },
      },
      {
        id: 'mean-separation',
        title: text('根状态留下的均值差可以精确计算', 'Compute the exact separation between conditional means'),
        given: text(
          '每个孩子的状态按 $K(i, \\cdot)$ 生成，各子树条件独立；孩子数固定为 $b$ 或服从均值 $d$ 的 Poisson 分布。',
          'Child states follow $K(i, \\cdot)$, and subtrees are conditionally independent. The child count is either $b$ or Poisson with mean $d$.',
        ),
        claim: text(
          '正则树 $\\mathbb{E}_i N_n = b^n(1/3 + \\lambda^n\\varphi(i))$，因此 $\\mathbb{E}_i S_n = (b\\lambda)^n\\varphi(i)$。Poisson 树 $\\mathbb{E}_i N_n = d^n(1/3 + \\lambda^n\\varphi(i))$、$\\mathbb{E}_i T_n = d^n$，所以 $\\mathbb{E}_i S_n = (d\\lambda)^n\\varphi(i)$。',
          'On the regular tree, $\\mathbb{E}_i N_n = b^n(1/3 + \\lambda^n\\varphi(i))$, so $\\mathbb{E}_i S_n = (b\\lambda)^n\\varphi(i)$. On the Poisson tree, $\\mathbb{E}_i N_n = d^n(1/3 + \\lambda^n\\varphi(i))$ and $\\mathbb{E}_i T_n = d^n$, so $\\mathbb{E}_i S_n = (d\\lambda)^n\\varphi(i)$.',
        ),
        because: text(
          '后继层的一阶矩等于孩子数均值乘上 $\\sum_j K(i,j)\\mathbb{E}_j S_n$。若第 $n$ 层为 $(a\\lambda)^n\\varphi(j)$，则利用 $K\\varphi = \\lambda\\varphi$ 得到 $a(a\\lambda)^n\\lambda\\varphi(i) = (a\\lambda)^{n+1}\\varphi(i)$，其中 $a$ 为 $b$ 或 $d$。总叶数的均值每代乘以 $a$；状态 $1$ 计数中的均匀部分 $a^n/3$ 与 $T_n/3$ 的均值相消。',
          'The next mean is the expected child count times $\\sum_j K(i,j)\\mathbb{E}_j S_n$. If the $n$th mean is $(a\\lambda)^n\\varphi(j)$, then $K\\varphi = \\lambda\\varphi$ gives $a(a\\lambda)^n\\lambda\\varphi(i) = (a\\lambda)^{n+1}\\varphi(i)$, where $a$ is $b$ or $d$. The mean total leaf count multiplies by $a$ at each generation. Subtracting its third cancels the uniform part $a^n/3$ of the state-1 count.',
        ),
        dependsOn: ['channel-and-signal', 'leaf-statistic'],
        derivation: [
          {
            statement: text(
              '记 $a = b$ 或 $d$、$\\mu_n(i) = \\mathbb{E}_i S_n$。条件期望给出 $\\mu_{n+1}(i) = a\\sum_j K(i,j)\\mu_n(j)$。',
              'Let $a = b$ or $d$ and $\\mu_n(i) = \\mathbb{E}_i S_n$. Conditional expectation gives $\\mu_{n+1}(i) = a\\sum_j K(i,j)\\mu_n(j)$.',
            ),
            reason: text(
              '先固定孩子状态，再对 $K$ 的一行求平均，最后对孩子数取期望。固定分支和 Poisson 分支在这一步分别贡献 $b$ 与 $d$。',
              'Average first over the child state using $K$, then over the number of children. Fixed and Poisson branching contribute $b$ and $d$ respectively.',
            ),
          },
          {
            statement: text(
              '$\\mu_0(i) = \\varphi(i)$，且 $a\\sum_j K(i,j)(a\\lambda)^n\\varphi(j) = (a\\lambda)^{n+1}\\varphi(i)$。',
              '$\\mu_0(i) = \\varphi(i)$, and $a\\sum_j K(i,j)(a\\lambda)^n\\varphi(j) = (a\\lambda)^{n+1}\\varphi(i)$.',
            ),
            reason: text(
              '把归纳假设的公共因子 $(a\\lambda)^n$ 提出，再用 $K\\varphi = \\lambda\\varphi$，便完成一阶矩归纳。',
              'Factor out $(a\\lambda)^n$ from the induction hypothesis and apply $K\\varphi = \\lambda\\varphi$ to complete the first-moment induction.',
            ),
          },
          {
            statement: text(
              '$\\mathbb{E}_i T_n = a^n$，$\\mathbb{E}_i N_n = a^n/3 + (a\\lambda)^n\\varphi(i)$，相减得 $\\mathbb{E}_i S_n = (a\\lambda)^n\\varphi(i)$。',
              '$\\mathbb{E}_i T_n = a^n$ and $\\mathbb{E}_i N_n = a^n/3 + (a\\lambda)^n\\varphi(i)$, whose difference gives $\\mathbb{E}_i S_n = (a\\lambda)^n\\varphi(i)$.',
            ),
            reason: text(
              '总叶数均值每代乘 $a$，而状态一计数的均匀部分正好是它的三分之一。中心化将这一部分完全抵消。',
              'The expected total leaf count multiplies by $a$ each generation. Its third is exactly the uniform part of the state-1 count, which centring cancels.',
            ),
          },
          {
            statement: text(
              '$\\mu_n(1) - \\mu_n(0) = (a\\lambda)^n$；平方后为 $[(a\\lambda)^2]^n = s^n$。',
              '$\\mu_n(1) - \\mu_n(0) = (a\\lambda)^n$, whose square is $[(a\\lambda)^2]^n = s^n$.',
            ),
            reason: text(
              '使用 $\\varphi(1) - \\varphi(0) = 1$。$\\lambda$ 可以为负，均值差此时保留符号；转入二阶矩比较时才取平方。',
              'Use $\\varphi(1) - \\varphi(0) = 1$. The mean gap retains its sign when $\\lambda$ is negative; only the second-moment comparison squares it.',
            ),
          },
        ],
        next: text(
          '$\\varphi(1) - \\varphi(0) = 1$ 使两种根状态的均值差恰为 $(a\\lambda)^n$。要把这个差转换为分布的可区分性，还需证明噪声二阶矩至多与其平方同阶。',
          'Because $\\varphi(1) - \\varphi(0) = 1$, the two root states have mean difference exactly $(a\\lambda)^n$. To convert this separation into distinguishability of laws, we must bound the second moment by the scale of its square.',
        ),
        evidence: {
          theorems: [
            'OAI.ThreeState.regM_formula',
            'OAI.ThreeState.poisM_formula',
            'OAI.ThreeState.poisT_formula',
            'OAI.ThreeState.poissonLeaf_mean',
          ],
          taskIds: ['poissonLeaf_first_moment'],
          checkIds: ['check-76a9e8c07ca038884cc3'],
          source: { name: 'Submission.lean', line: 845, endLine: 863 },
        },
      },
      {
        id: 'regular-second-moment',
        title: text(
          '正则分支的二阶矩受超临界参数控制',
          'Control the regular-tree second moment using supercriticality',
        ),
        given: text(
          '令 $W_n(i) = \\mathbb{E}_i[(N_n - b^n/3)^2]$，$r = b\\lambda^2 > 1$、$s = (b\\lambda)^2$、$Q = 4r/[9(r-1)] > 0$。',
          'Put $W_n(i) = \\mathbb{E}_i[(N_n - b^n/3)^2]$, $r = b\\lambda^2 > 1$, $s = (b\\lambda)^2$ and $Q = 4r/[9(r-1)] > 0$.',
        ),
        claim: text(
          '$W_{n+1}(i) = b\\sum_j K(i,j)W_n(j) + b(b-1)[b^n\\lambda^{n+1}\\varphi(i)]^2$，并且对所有 $n$、$i$ 有 $W_n(i) \\le Qs^n$。',
          '$W_{n+1}(i) = b\\sum_j K(i,j)W_n(j) + b(b-1)[b^n\\lambda^{n+1}\\varphi(i)]^2$, and $W_n(i) \\le Qs^n$ for every $n$ and $i$.',
        ),
        because: text(
          '展开子树信号和的平方：$b$ 个同子树项给出第一项，$b(b-1)$ 个不同子树项由条件独立变成条件均值之积。若 $W_n \\le Qs^n$，利用信道行和为一及 $\\varphi^2 \\le 4/9$，下一层至多为 $[bQ + b(b-1)\\lambda^2 \\cdot 4/9]s^n$。$r > 1$ 使 $Q$ 有限且正，并保证方括号 $\\le Qs$；初值 $W_0 = \\varphi^2 \\le 4/9 \\le Q$，归纳得到结论。',
          'Expanding the squared sum gives $b$ same-subtree terms and $b(b-1)$ ordered distinct-subtree terms. Conditional independence turns the latter into products of conditional means. Assuming $W_n \\le Qs^n$, the row sum of $K$ and $\\varphi^2 \\le 4/9$ bound the next value by $[bQ + b(b-1)\\lambda^2 \\cdot 4/9]s^n$. Since $r > 1$, $Q$ is finite and positive and the bracket is at most $Qs$. The initial bound $W_0 = \\varphi^2 \\le 4/9 \\le Q$ starts the induction.',
        ),
        dependsOn: ['channel-and-signal', 'mean-separation'],
        derivation: [
          {
            statement: text(
              '$\\mathbb{E}[(\\sum_{l=1}^b X_l)^2] = b\\mathbb{E}[X_1^2] + b(b-1)(\\mathbb{E}[X_1])^2$。',
              '$\\mathbb{E}[(\\sum_{l=1}^b X_l)^2] = b\\mathbb{E}[X_1^2] + b(b-1)(\\mathbb{E}[X_1])^2$.',
            ),
            reason: text(
              '给定根状态后，各孩子子树独立同分布。平方展开中有 $b$ 个对角项、$b(b-1)$ 个有序非对角项。',
              'Conditioned on the root, child subtrees are independent and identically distributed. The square has $b$ diagonal terms and $b(b-1)$ ordered off-diagonal terms.',
            ),
          },
          {
            statement: text(
              '$\\mathbb{E}_i X_1 = b^n\\lambda^{n+1}\\varphi(i)$，故 $W_{n+1}(i) = b\\sum_j K(i,j)W_n(j) + b(b-1)[b^n\\lambda^{n+1}\\varphi(i)]^2$。',
              '$\\mathbb{E}_i X_1 = b^n\\lambda^{n+1}\\varphi(i)$, giving $W_{n+1}(i) = b\\sum_j K(i,j)W_n(j) + b(b-1)[b^n\\lambda^{n+1}\\varphi(i)]^2$.',
            ),
            reason: text(
              '先把上一层均值通过 $K$ 再传播一次，多产生 $\\lambda$；同子树的二阶矩则按 $K$ 的一行加权。',
              'Propagating the previous conditional mean through $K$ adds one factor $\\lambda$; the same-subtree second moment is averaged over a row of $K$.',
            ),
          },
          {
            statement: text(
              '设 $W_n(j) \\le Qs^n$，则 $W_{n+1}(i) \\le [bQ + (4/9)b(b-1)\\lambda^2]s^n$。',
              'If $W_n(j) \\le Qs^n$, then $W_{n+1}(i) \\le [bQ + (4/9)b(b-1)\\lambda^2]s^n$.',
            ),
            reason: text(
              '$K$ 非负且行和为一控制第一项；把 $[b^n\\lambda^{n+1}]^2$ 写成 $s^n\\lambda^2$，再用 $\\varphi(i)^2 \\le 4/9$ 控制第二项。',
              'Nonnegativity and the unit row sum of $K$ bound the first term. Write $[b^n\\lambda^{n+1}]^2 = s^n\\lambda^2$ and bound $\\varphi(i)^2$ by $4/9$ in the second.',
            ),
          },
          {
            statement: text(
              '$Q - 4/9 = 4/[9(r-1)] > 0$，且 $Qs - [bQ + (4/9)b(b-1)\\lambda^2] = (4/9)b\\lambda^2 \\ge 0$。',
              '$Q - 4/9 = 4/[9(r-1)] > 0$ and $Qs - [bQ + (4/9)b(b-1)\\lambda^2] = (4/9)b\\lambda^2 \\ge 0$.',
            ),
            reason: text(
              '代入 $r = b\\lambda^2$、$s = br$、$Q = 4r/[9(r-1)]$。第一式覆盖初值 $W_0 = \\varphi^2$，第二式把归纳上界收回 $Qs^{n+1}$。',
              'Substitute $r = b\\lambda^2$, $s = br$ and $Q = 4r/[9(r-1)]$. The first identity handles $W_0 = \\varphi^2$ and the second closes the induction at $Qs^{n+1}$.',
            ),
          },
        ],
        next: text(
          '正则树已有二阶矩 $\\le Q(b\\lambda)^{2n}$；下一步为随机分支建立对应常数 $C$，然后两条路线一起转成总变差下界。',
          'We have the regular bound $Q(b\\lambda)^{2n}$. Next obtain the analogous constant $C$ for random branching, after which both routes yield a total-variation lower bound.',
        ),
        evidence: {
          theorems: ['OAI.ThreeState.regW_rec', 'OAI.ThreeState.regW_bound'],
          taskIds: ['initial_goal_3'],
          checkIds: ['check-76a9e8c07ca038884cc3'],
          source: { name: 'Submission.lean', line: 441, endLine: 461 },
        },
      },
      {
        id: 'poisson-second-moment',
        title: text(
          'Poisson 分支要同时追踪叶数的三个二阶项',
          'For Poisson branching, track three second-order count terms',
        ),
        given: text(
          'Poisson 孩子数 $B$ 满足 $\\mathbb{E}[B] = d$、$\\mathbb{E}[B(B-1)] = d^2$。令 $V_n(i) = \\mathbb{E}_i S_n^2$、$s = (d\\lambda)^2$、$C = (4/9)/(1 - 1/(d\\lambda^2))$，并假设 $d\\lambda^2 > 1$。',
          'For a Poisson child count $B$, $\\mathbb{E}[B] = d$ and $\\mathbb{E}[B(B-1)] = d^2$. Put $V_n(i) = \\mathbb{E}_i S_n^2$, $s = (d\\lambda)^2$ and $C = (4/9)/(1 - 1/(d\\lambda^2))$, assuming $d\\lambda^2 > 1$.',
        ),
        claim: text(
          '$V_n = \\mathbb{E}_i N_n^2 - (2/3)\\mathbb{E}_i(N_n T_n) + (1/9)\\mathbb{E}_i T_n^2$，且 $V_{n+1}(i) = d\\sum_j K(i,j)V_n(j) + s^{n+1}\\varphi(i)^2$；因此 $V_n(i) \\le Cs^n$。',
          '$V_n = \\mathbb{E}_i N_n^2 - (2/3)\\mathbb{E}_i(N_n T_n) + (1/9)\\mathbb{E}_i T_n^2$, and $V_{n+1}(i) = d\\sum_j K(i,j)V_n(j) + s^{n+1}\\varphi(i)^2$. Consequently $V_n(i) \\le Cs^n$.',
        ),
        because: text(
          '先对 $N^2$、$NT$、$T^2$ 分别展开子树和：同子树项系数是 $\\mathbb{E}[B] = d$，不同子树项系数是 $\\mathbb{E}[B(B-1)] = d^2$。按 $1$、$-2/3$、$1/9$ 合并时均匀部分相消，交叉项恰剩 $(d\\lambda)^{2n+2}\\varphi(i)^2$。若 $V_n \\le Cs^n$，则下一层 $\\le [dC + (4/9)s]s^n$；所选 $C$ 满足 $dC + (4/9)s = Cs$，初值 $\\varphi^2 \\le 4/9 \\le C$，故可归纳。源码先证明这些非负矩有限，确保转为实数与求和展开有效。',
          'Expand $N^2$, $NT$ and $T^2$ separately over subtrees. Same-subtree terms have coefficient $\\mathbb{E}[B] = d$ and distinct-subtree terms $\\mathbb{E}[B(B-1)] = d^2$. Combining them with coefficients $1$, $-2/3$ and $1/9$ cancels the uniform parts and leaves cross term $(d\\lambda)^{2n+2}\\varphi(i)^2$. If $V_n \\le Cs^n$, the next value is at most $[dC + (4/9)s]s^n$. The chosen $C$ satisfies $dC + (4/9)s = Cs$, and $\\varphi^2 \\le 4/9 \\le C$ starts induction. The code first establishes finiteness of the nonnegative moments so conversion to real values and the sum expansions are valid.',
        ),
        dependsOn: ['channel-and-signal', 'leaf-statistic', 'mean-separation'],
        derivation: [
          {
            statement: text(
              '$\\mathbb{E}[B] = d$，$\\mathbb{E}[B(B-1)] = d^2$。',
              '$\\mathbb{E}[B] = d$ and $\\mathbb{E}[B(B-1)] = d^2$.',
            ),
            reason: text(
              '固定孩子数 $B$ 展开子树和的平方：有 $B$ 个同子树项、$B(B-1)$ 个有序的不同子树项。对 $B$ 取期望，两个系数分别成为 $d$ 和 $d^2$；交叉项用的是阶乘矩，不是 $\\mathbb{E}[B^2]$。',
              'For fixed $B$, expand the square of the subtree sum. There are $B$ same-subtree terms and $B(B-1)$ ordered distinct-subtree terms. Averaging over $B$ gives coefficients $d$ and $d^2$; the cross terms use the factorial moment, not $\\mathbb{E}[B^2]$.',
            ),
          },
          {
            statement: text(
              '$S_n^2 = (N_n - T_n/3)^2$\n$= N_n^2 - (2/3)N_n T_n + (1/9)T_n^2$。',
              '$S_n^2 = (N_n - T_n/3)^2$\n$= N_n^2 - (2/3)N_n T_n + (1/9)T_n^2$.',
            ),
            reason: text(
              '$T_n$ 是同一观测中的随机总叶数。按平方公式展开后，$N_n^2$、$N_n T_n$、$T_n^2$ 三个矩都要保留，随后按 $1$、$-2/3$、$1/9$ 合并各自的递推。',
              '$T_n$ is the random total count in the same observation. The square expansion retains $N_n^2$, $N_n T_n$ and $T_n^2$; their recurrences will be combined with coefficients $1$, $-2/3$ and $1/9$.',
            ),
          },
          {
            statement: text(
              '记 $u = d^n(1/3 + \\lambda^{n+1}\\varphi(i))$，\n$v = d^n$。',
              'Put $u = d^n(1/3 + \\lambda^{n+1}\\varphi(i))$,\n$v = d^n$.',
            ),
            reason: text(
              '$u$ 是根状态 $i$ 下一个孩子子树的状态一叶数均值，$v$ 是其总叶数均值。孩子状态已通过 $K$ 平均，所以状态信号比第 $n$ 层多出一个 $\\lambda$。',
              'Here $u$ is the state-one leaf-count mean in one child subtree, conditional on root state $i$; $v$ is its total leaf-count mean. Averaging the child state through $K$ introduces one extra factor $\\lambda$ into the depth-$n$ signal.',
            ),
          },
          {
            statement: text(
              '$u - v/3$\n$= d^n(1/3 + \\lambda^{n+1}\\varphi(i)) - d^n/3$\n$= d^n\\lambda^{n+1}\\varphi(i)$。',
              '$u - v/3$\n$= d^n(1/3 + \\lambda^{n+1}\\varphi(i)) - d^n/3$\n$= d^n\\lambda^{n+1}\\varphi(i)$.',
            ),
            reason: text(
              '把 $u$、$v$ 的定义代入；两项中的 $d^n/3$ 完全抵消，留下根状态的中心化信号。这里消掉的是均值里的均匀部分，并没有把随机 $T_n$ 替换成期望。',
              'Substitute the definitions of $u$ and $v$. Their $d^n/3$ terms cancel exactly, leaving the centered root-state signal. This cancels a uniform part of the means; it does not replace the random $T_n$ by its expectation.',
            ),
          },
          {
            statement: text(
              '$d^2[u^2 - (2/3)uv + (1/9)v^2]$\n$= d^2(u - v/3)^2$。',
              '$d^2[u^2 - (2/3)uv + (1/9)v^2]$\n$= d^2(u - v/3)^2$.',
            ),
            reason: text(
              '不同孩子子树独立，三个矩递推中的交叉项分别为 $d^2 u^2$、$d^2 uv$、$d^2 v^2$。按前面的系数组合，括号内恰好配成一个完全平方。',
              'Distinct child subtrees are independent, giving cross terms $d^2 u^2$, $d^2 uv$ and $d^2 v^2$ in the three moment recurrences. Combining them with the earlier coefficients completes the square.',
            ),
          },
          {
            statement: text(
              '$d^2(u - v/3)^2$\n$= d^2(d^n\\lambda^{n+1}\\varphi(i))^2$\n$= d^{2n+2}\\lambda^{2n+2}\\varphi(i)^2$\n$= [(d\\lambda)^2]^{n+1}\\varphi(i)^2$\n$= s^{n+1}\\varphi(i)^2$。',
              '$d^2(u - v/3)^2$\n$= d^2(d^n\\lambda^{n+1}\\varphi(i))^2$\n$= d^{2n+2}\\lambda^{2n+2}\\varphi(i)^2$\n$= [(d\\lambda)^2]^{n+1}\\varphi(i)^2$\n$= s^{n+1}\\varphi(i)^2$.',
            ),
            reason: text(
              '先代入刚得到的 $u - v/3$，再把 $d^2$ 与平方中的 $d^{2n}$ 合并。$d$ 与 $\\lambda$ 的指数同为 $2n+2$，因而可合并为 $((d\\lambda)^2)^{n+1}$，最后换成 $s = (d\\lambda)^2$。偶数次幂也保留了 $\\lambda < 0$ 时的等式。',
              'Substitute the value of $u - v/3$ and combine $d^2$ with $d^{2n}$ from the square. Both $d$ and $\\lambda$ have exponent $2n+2$, giving $((d\\lambda)^2)^{n+1}$. Finally use $s = (d\\lambda)^2$. The even powers keep the equality valid when $\\lambda < 0$.',
            ),
          },
          {
            statement: text(
              '$V_{n+1}(i)$\n$= d\\sum_j K(i,j)V_n(j) + s^{n+1}\\varphi(i)^2$\n$\\le dCs^n + (4/9)s^{n+1}$\n$= [dC + (4/9)s]s^n$。',
              '$V_{n+1}(i)$\n$= d\\sum_j K(i,j)V_n(j) + s^{n+1}\\varphi(i)^2$\n$\\le dCs^n + (4/9)s^{n+1}$\n$= [dC + (4/9)s]s^n$.',
            ),
            reason: text(
              '同子树的三个矩按同样系数合并为 $V_n$，交叉项使用上一行。若 $V_n(j) \\le Cs^n$，$K$ 非负且行和为一就把加权和控制在 $Cs^n$；再用 $\\varphi(i)^2 \\le 4/9$。源码先证明各矩有限，才进行这些求和。',
              'The same-subtree moments combine into $V_n$, and the preceding line supplies the cross term. Under $V_n(j) \\le Cs^n$, nonnegativity and unit row sums of $K$ bound its weighted average by $Cs^n$. Then use $\\varphi(i)^2 \\le 4/9$. The source establishes finiteness before combining the sums.',
            ),
          },
          {
            statement: text(
              '$r = d\\lambda^2 > 1$，$s = dr$，\n$C = 4r/[9(r-1)]$。\n$C(s - d) = C \\cdot d(r-1)$\n$= (4/9)dr = (4/9)s$。',
              'Let $r = d\\lambda^2 > 1$ and $s = dr$,\n$C = 4r/[9(r-1)]$.\n$C(s - d) = C \\cdot d(r-1)$\n$= (4/9)dr = (4/9)s$.',
            ),
            reason: text(
              '$s = (d\\lambda)^2 = d(d\\lambda^2) = dr$，所以 $s - d = d(r-1)$。代入 $C$ 后，分母中的 $r-1$ 与这个因子约去；$r > 1$ 保证约去的因子非零。',
              'Since $s = (d\\lambda)^2 = d(d\\lambda^2) = dr$, we have $s - d = d(r-1)$. Substitute $C$ and cancel $r-1$ from its denominator against this factor; $r > 1$ makes the cancellation valid.',
            ),
          },
          {
            statement: text(
              '$dC + (4/9)s$\n$= dC + C(s - d) = Cs$。\n因此 $V_{n+1}(i) \\le Cs^{n+1}$。',
              '$dC + (4/9)s$\n$= dC + C(s - d) = Cs$.\nTherefore $V_{n+1}(i) \\le Cs^{n+1}$.',
            ),
            reason: text(
              '将上一行的 $(4/9)s$ 改写为 $C(s - d)$，$dC$ 与 $-Cd$ 抵消。于是递推上界中的系数恰好成为 $Cs$，完成从第 $n$ 层到第 $n+1$ 层的归纳。',
              'Replace $(4/9)s$ by $C(s - d)$ from the preceding line; $dC$ cancels $-Cd$. The recurrence coefficient becomes exactly $Cs$, closing the induction from depth $n$ to $n+1$.',
            ),
          },
          {
            statement: text(
              '$C - 4/9 = 4/[9(r-1)] > 0$。\n$V_0(i) = \\varphi(i)^2 \\le 4/9 \\le C$，\n故对所有 $n$，$V_n(i) \\le Cs^n$。',
              '$C - 4/9 = 4/[9(r-1)] > 0$.\n$V_0(i) = \\varphi(i)^2 \\le 4/9 \\le C$.\nHence $V_n(i) \\le Cs^n$ for every $n$.',
            ),
            reason: text(
              '$r > 1$ 也保证初值所需的 $C \\ge 4/9$。深度零的统计量就是 $\\varphi(i)$，因此 $V_0 = \\varphi(i)^2$；把这个初值与刚完成的归纳步骤接起来，得到下一阶段可直接使用的统一二阶矩界。',
              'The condition $r > 1$ also gives $C \\ge 4/9$ for the base case. At depth zero the statistic is $\\varphi(i)$, so $V_0 = \\varphi(i)^2$. This base case and the preceding induction step give the uniform second-moment bound needed next.',
            ),
          },
        ],
        next: text(
          '两类树现在都有“均值差的平方 $= s^n$”和“两个条件二阶矩之和 $\\le 2Ds^n$”，其中 $D$ 为 $Q$ 或 $C$；它们将直接代入下一步的总变差不等式。',
          'Both trees now have squared mean separation $s^n$ and sum of the two conditional second moments at most $2Ds^n$, with $D = Q$ or $C$. These are the exact inputs to the total-variation inequality next.',
        ),
        evidence: {
          theorems: [
            'OAI.ThreeState.poisson_descFactorial',
            'OAI.ThreeState.poisV_rec',
            'OAI.ThreeState.poisV_bound',
            'OAI.ThreeState.poissonLeaf_second_moment',
          ],
          taskIds: ['poissonLeaf_second_moment', 'poissonLeaf_moments'],
          checkIds: ['check-76a9e8c07ca038884cc3'],
          source: { name: 'Submission.lean', line: 1432, endLine: 1448 },
        },
      },
      {
        id: 'separate-observation-laws',
        title: text(
          '均值差与二阶矩迫使观测分布保持距离',
          'Mean separation and second moments keep the observation laws apart',
        ),
        given: text(
          '取 $p = P_1^n$、$q = P_0^n$。正则情形使用 $N_n$ 并以 $b^n/3$ 为共同中心；Poisson 情形使用 $S_n$ 并以零为中心。两者都有均值差平方 $s^n > 0$，中心化二阶矩之和 $\\le 2Ds^n$。',
          'Take $p = P_1^n$ and $q = P_0^n$. Use $N_n$ with common centre $b^n/3$ for the regular tree, and $S_n$ with centre zero for Poisson. In both cases the squared mean gap is $s^n > 0$ and the sum of centred second moments is at most $2Ds^n$.',
        ),
        claim: text(
          '$\\mathrm{TV}(P_1^n, P_0^n) \\ge 1/(4D)$，对每个深度 $n$ 都成立。这里正则树 $D = Q$，Poisson 树 $D = C$。',
          '$\\mathrm{TV}(P_1^n, P_0^n) \\ge 1/(4D)$ for every depth $n$, with $D = Q$ on the regular tree and $D = C$ on the Poisson tree.',
        ),
        because: text(
          '对任意共同中心 $c$，源码使用 $(\\mathbb{E}_p X - \\mathbb{E}_q X)^2 \\le 2\\mathrm{TV}(p, q) \\cdot [\\mathbb{E}_p(X - c)^2 + \\mathbb{E}_q(X - c)^2]$。它来自将均值差写为 $\\sum (p - q)(X - c)$，再用 Cauchy–Schwarz 和 $|p - q| \\le p + q$。代入前面两个精确尺度得到 $s^n \\le 4D \\cdot \\mathrm{TV}(p, q) \\cdot s^n$；超临界条件保证 $s > 0$，可以约去 $s^n$，留下与 $n$ 无关的下界。',
          'For a common centre $c$, the source uses $(\\mathbb{E}_p X - \\mathbb{E}_q X)^2 \\le 2\\mathrm{TV}(p, q) \\cdot [\\mathbb{E}_p(X - c)^2 + \\mathbb{E}_q(X - c)^2]$. This follows by writing the mean difference as $\\sum (p - q)(X - c)$, then applying Cauchy–Schwarz and $|p - q| \\le p + q$. Substituting the preceding scales gives $s^n \\le 4D \\cdot \\mathrm{TV}(p, q) \\cdot s^n$. Supercriticality makes $s > 0$, so cancelling $s^n$ leaves a lower bound independent of $n$.',
        ),
        dependsOn: ['mean-separation', 'regular-second-moment', 'poisson-second-moment'],
        derivation: [
          {
            statement: text(
              '$\\mathbb{E}_p X - \\mathbb{E}_q X = \\sum_y [p(y) - q(y)](X(y) - c)$。',
              '$\\mathbb{E}_p X - \\mathbb{E}_q X = \\sum_y [p(y) - q(y)](X(y) - c)$.',
            ),
            reason: text(
              '两个概率分布的总质量都是一，减去同一个中心 $c$ 不改变均值差；已证的二阶矩保证所需求和有效。',
              'Both probability laws have total mass one, so a common centre $c$ cancels from the mean difference. The established second moments justify the required sums.',
            ),
          },
          {
            statement: text(
              '$(\\mathbb{E}_p X - \\mathbb{E}_q X)^2 \\le [\\sum_y |p - q|] \\cdot [\\sum_y |p - q|(X - c)^2] \\le 2\\mathrm{TV}(p, q) \\cdot [\\mathbb{E}_p(X - c)^2 + \\mathbb{E}_q(X - c)^2]$。',
              '$(\\mathbb{E}_p X - \\mathbb{E}_q X)^2 \\le [\\sum_y |p - q|] \\cdot [\\sum_y |p - q|(X - c)^2] \\le 2\\mathrm{TV}(p, q) \\cdot [\\mathbb{E}_p(X - c)^2 + \\mathbb{E}_q(X - c)^2]$.',
            ),
            reason: text(
              '先用带权 Cauchy–Schwarz，再用 $\\sum |p - q| = 2\\mathrm{TV}$ 和逐点不等式 $|p - q| \\le p + q$。',
              'Apply weighted Cauchy–Schwarz, then use $\\sum |p - q| = 2\\mathrm{TV}$ and the pointwise bound $|p - q| \\le p + q$.',
            ),
          },
          {
            statement: text(
              '代入均值差与二阶矩：$s^n \\le 2\\mathrm{TV}(p, q) \\cdot 2Ds^n = 4D \\cdot \\mathrm{TV}(p, q) \\cdot s^n$。',
              'Substitute the mean gap and moment bounds: $s^n \\le 2\\mathrm{TV}(p, q) \\cdot 2Ds^n = 4D \\cdot \\mathrm{TV}(p, q) \\cdot s^n$.',
            ),
            reason: text(
              '正则树取 $X = N_n$、$c = b^n/3$、$D = Q$；Poisson 树取 $X = S_n$、$c = 0$、$D = C$。每个根状态的二阶矩至多为 $Ds^n$。',
              'For regular branching use $X = N_n$, $c = b^n/3$ and $D = Q$; for Poisson use $X = S_n$, $c = 0$ and $D = C$. Each root-conditioned second moment is at most $Ds^n$.',
            ),
          },
          {
            statement: text(
              '$s > 0$、$D > 0$，所以约去 $s^n$，再除以 $4D$，得到 $\\mathrm{TV}(P_1^n, P_0^n) \\ge 1/(4D)$。',
              'Since $s > 0$ and $D > 0$, cancel $s^n$ and divide by $4D$ to obtain $\\mathrm{TV}(P_1^n, P_0^n) \\ge 1/(4D)$.',
            ),
            reason: text(
              '超临界条件 $a\\lambda^2 > 1$ 保证 $\\lambda \\ne 0$，因此即使 $\\lambda$ 为负，平方尺度 $s = (a\\lambda)^2$ 也严格为正。下界不依赖深度 $n$。',
              'Supercriticality $a\\lambda^2 > 1$ implies $\\lambda \\ne 0$, making $s = (a\\lambda)^2$ strictly positive even when $\\lambda$ is negative. The resulting lower bound is independent of depth.',
            ),
          },
        ],
        next: text(
          'TV 下界只比较根为一和根为零的两种观测分布；下一步把它换成题目定义的三状态平均后验优势下界。',
          'This bound compares two conditional observation laws. Next convert it into a lower bound for the three-state average posterior advantage used in the problem.',
        ),
        evidence: {
          theorems: [
            'OAI.ThreeState.regular_supercritical',
            'OAI.ThreeState.poisson_reconstructs_of_leaf_moments',
            'TheoremOS.Probability.sq_sub_le_pmfTV_mul_centred',
          ],
          taskIds: ['initial_goal_3', 'poisson_reconstructs_of_leaf_moments'],
          checkIds: ['check-76a9e8c07ca038884cc3'],
          source: { name: 'Submission.lean', line: 1733, endLine: 1754 },
        },
      },
      {
        id: 'posterior-advantage-bound',
        title: text(
          '两种根状态的可区分性给出三状态优势',
          'Two distinguishable root states give three-state posterior advantage',
        ),
        given: text(
          '根先验在三个状态上均匀，$\\bar{P} = (P_0^n + P_1^n + P_2^n)/3$。题目的 advantage 是后验分布与均匀先验之总变差的观测平均。',
          'The root prior is uniform on three states, with $\\bar{P} = (P_0^n + P_1^n + P_2^n)/3$. The stated advantage averages the total variation between the posterior and the uniform prior over observations.',
        ),
        claim: text(
          '$A_n = \\frac{1}{3}\\sum_i \\mathrm{TV}(P_i^n, \\bar{P})$，且 $\\mathrm{TV}(P_1^n, P_0^n) \\le 3A_n$。因此 $A_n \\ge 1/(12D) > 0$，对所有 $n$ 成立。',
          '$A_n = \\frac{1}{3}\\sum_i \\mathrm{TV}(P_i^n, \\bar{P})$, and $\\mathrm{TV}(P_1^n, P_0^n) \\le 3A_n$. Thus $A_n \\ge 1/(12D) > 0$ for every $n$.',
        ),
        because: text(
          '将后验 $P_i^n(y)/(3\\bar{P}(y))$ 代入 advantage，乘上观测概率 $\\bar{P}(y)$ 后约去分母，再交换三个状态的有限和与观测求和，就得到平均 TV 公式；$\\bar{P}(y) = 0$ 的项本来贡献零。TV 的三角不等式给出 $\\mathrm{TV}(P_1^n, P_0^n) \\le \\mathrm{TV}(P_1^n, \\bar{P}) + \\mathrm{TV}(P_0^n, \\bar{P})$，这两项不超过三项非负和 $3A_n$。结合上一步的 $1/(4D)$ 下界后再除以三。',
          'Substituting the posterior $P_i^n(y)/(3\\bar{P}(y))$ into advantage cancels $\\bar{P}(y)$ after weighting by the observation probability. Exchanging the finite state sum with the observation sum yields the average-TV formula; observations of zero mixture mass contribute zero. The TV triangle inequality bounds $\\mathrm{TV}(P_1^n, P_0^n)$ by the two distances through $\\bar{P}$, which are at most the sum of all three nonnegative distances, $3A_n$. Combine this with $1/(4D)$ and divide by three.',
        ),
        dependsOn: ['separate-observation-laws'],
        derivation: [
          {
            statement: text(
              '$\\bar{P}(y) > 0$ 时，后验为 $\\pi_i(y) = P_i^n(y)/(3\\bar{P}(y))$。',
              'When $\\bar{P}(y) > 0$, the posterior is $\\pi_i(y) = P_i^n(y)/(3\\bar{P}(y))$.',
            ),
            reason: text(
              '把均匀先验 $1/3$ 代入 Bayes 公式；若 $\\bar{P}(y) = 0$，三个非负的条件概率也都为零，这个观测没有贡献。',
              'Bayes’ formula uses the uniform prior $1/3$. If $\\bar{P}(y) = 0$, all three nonnegative conditional masses are zero and the observation contributes nothing.',
            ),
          },
          {
            statement: text(
              '$\\bar{P}(y) \\cdot \\frac{1}{2}\\sum_i |\\pi_i(y) - 1/3| = \\frac{1}{6}\\sum_i |P_i^n(y) - \\bar{P}(y)|$。',
              '$\\bar{P}(y) \\cdot \\frac{1}{2}\\sum_i |\\pi_i(y) - 1/3| = \\frac{1}{6}\\sum_i |P_i^n(y) - \\bar{P}(y)|$.',
            ),
            reason: text(
              '先把差通分，再用 $\\bar{P}(y) > 0$ 将它移出绝对值并与分母约去。',
              'Put the posterior difference over a common denominator, then use positivity of $\\bar{P}(y)$ to cancel it outside the absolute value.',
            ),
          },
          {
            statement: text(
              '对 $y$ 求和后，$A_n = \\frac{1}{3}\\sum_i \\mathrm{TV}(P_i^n, \\bar{P})$。',
              'Summing over $y$ gives $A_n = \\frac{1}{3}\\sum_i \\mathrm{TV}(P_i^n, \\bar{P})$.',
            ),
            reason: text(
              '右边每个状态的 $\\frac{1}{2}\\sum_y |P_i^n(y) - \\bar{P}(y)|$ 正是 TV；三个状态的有限和可以与观测求和交换。',
              'For each state the half-sum of absolute differences is exactly TV. The finite sum over three states can be exchanged with the observation sum.',
            ),
          },
          {
            statement: text(
              '$1/(4D) \\le \\mathrm{TV}(P_1^n, P_0^n) \\le \\mathrm{TV}(P_1^n, \\bar{P}) + \\mathrm{TV}(P_0^n, \\bar{P}) \\le 3A_n$，故 $A_n \\ge 1/(12D)$。',
              '$1/(4D) \\le \\mathrm{TV}(P_1^n, P_0^n) \\le \\mathrm{TV}(P_1^n, \\bar{P}) + \\mathrm{TV}(P_0^n, \\bar{P}) \\le 3A_n$, hence $A_n \\ge 1/(12D)$.',
            ),
            reason: text(
              '三角不等式经由共同的混合分布 $\\bar{P}$ 连接两种根状态；补上第三项只会增加非负和，最后除以三。',
              'Use the TV triangle inequality through the common mixture $\\bar{P}$. Adding the third nonnegative distance only enlarges the sum; then divide by three.',
            ),
          },
        ],
        next: text(
          '已得到每层都适用的正下界；还需证明优势确实收敛，而不只是始终非零。最后一步用广播过程的信息单调性完成这一点。',
          'We have a positive bound at every level. To establish reconstruction we still need convergence, rather than positivity alone. The last step uses information monotonicity of the broadcast.',
        ),
        evidence: {
          theorems: [
            'OAI.ThreeState.advantage_eq_reconAdvantage',
            'OAI.ThreeState.regular_supercritical',
            'TheoremOS.Probability.pmfTV_le_card_mul_reconAdvantage',
          ],
          taskIds: ['advantage_eq_reconAdvantage', 'initial_goal_3', 'poisson_reconstructs_of_leaf_moments'],
          checkIds: ['check-76a9e8c07ca038884cc3'],
          source: { name: 'Submission.lean', line: 1762, endLine: 1780 },
        },
      },
      {
        id: 'positive-limit',
        title: text(
          '信息逐层衰减，但极限被挡在零上方',
          'Information decreases with depth but its limit stays above zero',
        ),
        given: text(
          'observedLaw 满足广播递归，叶节点嵌入与多重集组装都是单射，$A_n \\ge 1/(12D) > 0$。',
          'The laws observedLaw satisfy the broadcast recursion, leaf embedding and multiset assembly are injective, and $A_n \\ge 1/(12D) > 0$.',
        ),
        claim: text(
          '$A_n$ 单调不增且收敛到 $L = \\inf_n A_n \\ge 1/(12D) > 0$，因此正则树与 Poisson 树均满足 Reconstructs。',
          '$A_n$ is nonincreasing and converges to $L = \\inf_n A_n \\ge 1/(12D) > 0$. Both regular and Poisson trees therefore satisfy Reconstructs.',
        ),
        because: text(
          '从第 $n$ 层观测出发，可以对其叶状态继续独立广播一次，生成第 $n+1$ 层；这个随机变换与根状态无关，因此不能增加分布的 TV 可区分性，平均优势也不能增加。非负单调序列趋于其下确界，而统一正下界使该下确界严格为正。源码通过 IsBroadcastLaw.exists_pos_tendsto_iff 使用这个结论，再用 advantage 的等式换回题目中的两种优势序列。',
          'Starting from a depth-$n$ observation, independently broadcast its leaves once more to generate depth $n+1$. This random transformation does not depend on the root state, so it cannot increase TV distinguishability or the average advantage. A nonnegative nonincreasing sequence converges to its infimum, and the uniform positive bound keeps that infimum strictly above zero. The code invokes this through IsBroadcastLaw.exists_pos_tendsto_iff and then uses the advantage identity to recover the two sequences in the statement.',
        ),
        dependsOn: ['leaf-statistic', 'posterior-advantage-bound'],
        derivation: [
          {
            statement: text(
              '存在与根状态 $i$ 无关的随机变换 $T_n$，使 $P_i^{n+1} = P_i^n T_n$，且 $\\bar{P}^{n+1} = \\bar{P}^n T_n$。',
              'There is a root-independent random transformation $T_n$ with $P_i^{n+1} = P_i^n T_n$ and $\\bar{P}^{n+1} = \\bar{P}^n T_n$.',
            ),
            reason: text(
              '从已有观测的叶状态继续广播一层，按同一孩子数分布和同一信道生成下一层；这一步不需要知道原根状态。',
              'Broadcast each observed leaf one more generation using the same offspring law and channel. This transformation does not need to know the original root state.',
            ),
          },
          {
            statement: text(
              '$\\mathrm{TV}(P_i^n T_n, \\bar{P}^n T_n) \\le \\mathrm{TV}(P_i^n, \\bar{P}^n)$，对三个 $i$ 平均得 $A_{n+1} \\le A_n$。',
              '$\\mathrm{TV}(P_i^n T_n, \\bar{P}^n T_n) \\le \\mathrm{TV}(P_i^n, \\bar{P}^n)$; averaging over $i$ gives $A_{n+1} \\le A_n$.',
            ),
            reason: text(
              '对两种输入施加同一随机变换不会增加总变差；再使用刚得到的平均 TV 表达式。',
              'Applying the same random transformation to both inputs cannot increase TV. Use the preceding average-TV formula to transfer this contraction to $A_n$.',
            ),
          },
          {
            statement: text(
              '令 $\\varepsilon = 1/(12D) > 0$。所有 $n$ 都有 $\\varepsilon \\le A_n$，因此 $L = \\inf_n A_n \\ge \\varepsilon$。',
              'Set $\\varepsilon = 1/(12D) > 0$. Since $\\varepsilon \\le A_n$ for every $n$, $L = \\inf_n A_n \\ge \\varepsilon$.',
            ),
            reason: text(
              '统一正下界把所有层的优势同时挡在零上方，因此它们的下确界也不可能为零。',
              'The same positive lower bound holds at every depth, so the infimum cannot be zero.',
            ),
          },
          {
            statement: text(
              '$A_n$ 单调不增且有下界，故 $A_n \\to L$；由 $L \\ge \\varepsilon > 0$，得到 Reconstructs。',
              'The nonincreasing bounded-below sequence $A_n$ converges to $L$. Since $L \\ge \\varepsilon > 0$, Reconstructs follows.',
            ),
            reason: text(
              '这一步同时提供收敛和极限严格为正，正好对应题目定义中的存在 $L > 0$ 且 $A_n \\to L$。',
              'This supplies both convergence and strict positivity of the limit, exactly matching the definition requiring some $L > 0$ with $A_n \\to L$.',
            ),
          },
        ],
        next: text(
          '正则情形取 $D = Q$，Poisson 情形取 $D = C$；最终 poisson_supercritical 直接合并一阶矩、二阶矩与上述正极限判据。',
          'Use $D = Q$ for regular branching and $D = C$ for Poisson branching. The final poisson_supercritical combines the first moment, second moment and this positive-limit criterion directly.',
        ),
        evidence: {
          theorems: [
            'OAI.ThreeState.isBroadcastLaw_observedLaw',
            'OAI.ThreeState.regular_supercritical',
            'OAI.ThreeState.poisson_supercritical',
            'TheoremOS.Probability.IsBroadcastLaw.exists_pos_tendsto_iff',
          ],
          taskIds: ['observedLaw_isBroadcastLaw', 'initial_goal_3', 'initial_goal_4'],
          checkIds: ['check-76a9e8c07ca038884cc3'],
          source: { name: 'Submission.lean', line: 1778, endLine: 1799 },
        },
      },
    ],
  },
];
