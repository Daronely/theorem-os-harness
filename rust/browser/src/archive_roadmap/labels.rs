use crate::archive_markup::text;

type Label = (&'static str, &'static str);

pub(super) fn label(id: &str, theorem: Option<&str>, objective: &str, english: bool) -> String {
    let theorem = theorem.and_then(|name| name.rsplit('.').find(|part| !part.is_empty()));
    if let Some((zh, en)) = theorem
        .and_then(theorem_label)
        .or_else(|| research_label(id))
    {
        return text(english, zh, en).to_owned();
    }
    if id.starts_with("capacity_") {
        let (zh, en) = if objective.contains("Capacity exploration (decomposition)") {
            (
                "探索原题的分解路线",
                "Explore a decomposition of the original goal",
            )
        } else if objective.contains("Capacity exploration (construction)") {
            (
                "探索原题的构造与见证",
                "Explore a construction or witness for the original goal",
            )
        } else {
            ("探索另一条证明路线", "Explore another proof route")
        };
        return text(english, zh, en).to_owned();
    }
    if id.starts_with("initial_research_") {
        let (zh, en) = if objective.contains("central construction or quantitative estimate") {
            (
                "研究关键构造与定量估计",
                "Investigate the key construction and estimates",
            )
        } else if objective.contains("library connections: the exact existing lemmas") {
            (
                "核对已有引理与库接口",
                "Check existing lemmas and library interfaces",
            )
        } else {
            (
                "研究证明路线与可用引理",
                "Investigate proof routes and available lemmas",
            )
        };
        return text(english, zh, en).to_owned();
    }
    if let Some(theorem) = theorem {
        let name = readable_name(theorem);
        return if name.is_empty() {
            text(english, "数学任务", "Mathematical task").to_owned()
        } else {
            name
        };
    }
    if let Some(number) = id.strip_prefix("initial_goal_")
        && !number.is_empty()
        && number.bytes().all(|part| part.is_ascii_digit())
    {
        return format!("{} {number}", text(english, "原题目标", "Original target"));
    }
    let name = id
        .rsplit_once(['_', '-'])
        .filter(|(_, suffix)| {
            suffix.len() >= 16
                && suffix
                    .bytes()
                    .all(|part| matches!(part, b'0'..=b'9' | b'a'..=b'f'))
        })
        .map_or(id, |(name, _)| name);
    let fallback = text(english, "研究任务", "Research task");
    if uuid(name) {
        return fallback.to_owned();
    }
    let name = readable_name(name);
    if name.is_empty() {
        fallback.to_owned()
    } else {
        name
    }
}

fn uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, part)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *part == b'-'
            } else {
                part.is_ascii_hexdigit()
            }
        })
}

fn readable_name(name: &str) -> String {
    let mut chars = name.chars().peekable();
    let mut previous = ' ';
    let mut separator = false;
    let mut out = String::with_capacity(name.len());
    while let Some(part) = chars.next() {
        if matches!(part, '_' | '-' | '\u{feff}') || (part.is_whitespace() && part != '\u{85}') {
            separator = true;
        } else {
            let word_boundary = part.is_ascii_uppercase()
                && (previous.is_ascii_lowercase()
                    || previous.is_ascii_digit()
                    || (previous.is_ascii_uppercase()
                        && chars.peek().is_some_and(char::is_ascii_lowercase)));
            if !out.is_empty() && (separator || word_boundary) {
                out.push(' ');
            }
            separator = false;
            out.push(part);
        }
        previous = part;
    }
    out
}

// These labels name the recorded obligations. The roadmap supplies proof and check status separately.

fn theorem_label(id: &str) -> Option<Label> {
    Some(match id {
        "lintegral_norm_sub_unit_top" => (
            "单位圆边界的二阶奇点发散",
            "Boundary inverse-square divergence",
        ),
        "koebe_schlicht" => ("Koebe 映射的单叶性", "Univalence of the Koebe map"),
        "areaMoment_neg_two_top" => (
            "Koebe 导数的 −2 阶矩发散",
            "Divergence of the −2 derivative moment",
        ),
        "areaMoment_two_thirds_top" => (
            "Koebe 导数的 2/3 阶矩发散",
            "Divergence of the 2/3 derivative moment",
        ),
        "deriv_koebeInverse" => ("Koebe 逆映射及其导数", "Koebe inverse and its derivative"),
        "inv_deriv_four_not_integrable" => (
            "逆映射导数的 4 阶不可积性",
            "Nonintegrability of the inverse derivative, p = 4",
        ),
        "inv_deriv_four_thirds_not_integrable" => (
            "逆映射导数的 4/3 阶不可积性",
            "Nonintegrability of the inverse derivative, p = 4/3",
        ),
        "sharp_endpoints" => (
            "Koebe 映射的锐端点结论",
            "Sharp endpoint statement for the Koebe map",
        ),
        "inv4_cov_lintegral" => (
            "逆映射四阶积分的换元",
            "Change of variables for the inverse fourth moment",
        ),
        "isCompact_closedChartFieldRetraction_cone" => (
            "闭坐标图回缩族的紧致性",
            "Compactness of closed-chart retractions",
        ),
        "rowRatio_cubeFiber_sum_zero" => (
            "立方纤维上的行比值消去",
            "Row-ratio cancellation on a cube fiber",
        ),
        "certificate_correct" => ("Snaky 证书的正确性", "Correctness of the Snaky certificate"),
        "snaky_winning_strategy_with_legal_states" => (
            "Snaky 合法局面的获胜策略",
            "A winning Snaky strategy with legal states",
        ),
        "candidate_ring_properties" => (
            "候选环的维数、完备性与正规性",
            "Candidate ring: dimension, completeness and normality",
        ),
        "companion_zero_case" => (
            "欧拉函数伴随定理的零值情形",
            "The zero case of the totient companion theorem",
        ),
        "finite_execution_not_optimal" => (
            "有限终止但非最优的反例",
            "A terminating finite execution that is not optimal",
        ),
        "graph_criterion" => (
            "同余格的彩色图刻画",
            "A colored-graph characterization of congruence lattices",
        ),
        "PolyCompatible" => (
            "与同余相容的一元映射",
            "Unary maps compatible with congruences",
        ),
        "polyCompatible_sanity" => (
            "相容映射的恒等与复合",
            "Identity and composition of compatible maps",
        ),
        "Principal" => (
            "由点对生成的主同余",
            "The principal congruence generated by a pair",
        ),
        "principal_rel_iff" => (
            "主同余的关系刻画",
            "Characterizing the principal congruence relation",
        ),
        "poly_generated_eqvGen" => (
            "多项式生成同余的等价闭包",
            "Polynomial-generated congruence closure",
        ),
        "witness_representable" => (
            "从图见证构造同余格表示",
            "From a graph witness to a congruence representation",
        ),
        "principal_isGraphWitness" => (
            "以主同余构造图见证",
            "A graph witness from principal congruences",
        ),
        "representable_witness" => (
            "从同余格表示构造图见证",
            "From a congruence representation to a graph witness",
        ),
        "graph_criterion_from_directions" => (
            "合并图刻画的两个方向",
            "Combining both directions of the graph criterion",
        ),
        "principal_bot_iff" => (
            "主同余为底与两点相等",
            "Principal congruence: bottom iff equal generators",
        ),
        "numericalClosure_geometry" => {
            ("数值域闭包的几何性质", "Geometry of the numerical closure")
        }
        "exists_finite_compression" => (
            "有限维压缩的存在性",
            "Existence of a finite-dimensional compression",
        ),
        "rational_denominator_isUnit" => (
            "有理演算分母的可逆性",
            "Invertibility of the rational-calculus denominator",
        ),
        "zeroConclusion" => ("平凡空间情形", "The trivial-space case"),
        "numericalClosure_isCompact" => {
            ("数值域闭包的紧致性", "Compactness of the numerical closure")
        }
        "spectrum_subset_numericalClosure" => (
            "谱包含于数值域闭包",
            "Spectrum containment in the numerical closure",
        ),
        "numericalRange_convex_fin2" => (
            "二维复数值域的凸性",
            "Convexity of the 2D complex numerical range",
        ),
        "numericalRange_convex" => (
            "一般 Hilbert 空间数值域的凸性",
            "Numerical-range convexity on a Hilbert space",
        ),
        "tensorOp_tmul" => (
            "张量算子在简单张量上的作用",
            "Tensor-operator action on simple tensors",
        ),
        "tensorInclusion_coe" => ("张量嵌入与完备化", "Tensor inclusion and completion"),
        "numericalRange_eq_empty_of_subsingleton" => (
            "平凡空间的数值域为空",
            "The numerical range of a trivial space is empty",
        ),
        "normSup_empty" => ("空集上的范数上确界", "The norm supremum over an empty set"),
        "subsingleton_amplification" => (
            "平凡空间的放大仍为平凡空间",
            "Amplification preserves a trivial space",
        ),
        "realLinear_image_sphere_convex" => (
            "球面实线性像的凸性",
            "Convexity of a real-linear image of the sphere",
        ),
        "realLinear_exists_unit_norm_add_kernel" => (
            "沿给定方向补足单位范数",
            "Reaching unit norm along a given direction",
        ),
        "realLinear_image_sphere_eq_image_closedBall" => (
            "球面与闭球的实线性像相等",
            "Equality of the sphere and closed-ball images",
        ),
        "polynomial_aeval_isUnit_of_forall_eval_ne_zero" => (
            "谱上无零点与多项式演算可逆性",
            "Invertibility from a polynomial with no spectral zeros",
        ),
        "numericalRange_fin2_param" => (
            "二维数值域的 Bloch 球面参数化",
            "The 2D numerical range via the Bloch sphere",
        ),
        "logPartition_tendsto" => ("蜂窝格自由能极限", "The honeycomb free-energy limit"),
        "mem_walkLists_iff" => (
            "自避游走列表的成员刻画",
            "Self-avoiding walk-list membership",
        ),
        "partition_nonneg" => ("配分和的非负性", "Nonnegativity of the partition sum"),
        "partition_eq_of_up_eq" => (
            "保留顶点类别的平移不变性",
            "Translation invariance within an origin class",
        ),
        "partition_split_le" => (
            "分割游走的配分和上界",
            "A partition-sum bound from splitting a walk",
        ),
        "partition_pos" => ("配分和的严格正性", "Strict positivity of the partition sum"),
        "even_log_bddBelow_up" => (
            "上类偶数对数配分和的下界",
            "A lower bound for the even up-origin log partition",
        ),
        "even_log_bddBelow_down" => (
            "下类偶数对数配分和的下界",
            "A lower bound for the even down-origin log partition",
        ),
        "even_log_subadditive_up" => (
            "上类偶数对数配分和的次可加性",
            "Subadditivity of the even up-origin log partition",
        ),
        "even_log_subadditive_down" => (
            "下类偶数对数配分和的次可加性",
            "Subadditivity of the even down-origin log partition",
        ),
        "glue_even_odd" => (
            "合并奇数与偶数子列的极限",
            "Combining the odd and even subsequence limits",
        ),
        "glue_logPartition_converges" => (
            "合并配分和估计得到收敛",
            "Combining partition estimates for convergence",
        ),
        "variationalValue_real_of_continuous" => (
            "连续函数下变分值的有限性",
            "Finite variational values for continuous functions",
        ),
        "gaussianTransform_abs_le" => (
            "高斯变换的绝对值上界",
            "An absolute bound for the Gaussian transform",
        ),
        "uniformPattern_abs_le" => (
            "有限均匀模式的绝对值上界",
            "An absolute bound for finite uniform patterns",
        ),
        "isingEntropy_nonneg" => ("Ising 熵的非负性", "Nonnegativity of the Ising entropy"),
        "anderson_spectrum_ae" => (
            "Anderson 算子的几乎必然谱",
            "The almost-sure spectrum of the Anderson operator",
        ),
        "ae_bounded" => (
            "随机势的几乎处处有界性",
            "Almost-everywhere boundedness of the random potential",
        ),
        "andersonOperator_unique" => (
            "Anderson 算子的唯一性",
            "Uniqueness of the Anderson operator",
        ),
        "anderson_operator_exists_selfAdjoint" => (
            "有界自伴 Anderson 算子的构造",
            "Constructing a bounded self-adjoint Anderson operator",
        ),
        "constant_potential_spectrum" => (
            "常数势算子的谱区间",
            "The spectral interval for a constant potential",
        ),
        "constant_block_occurrence" => (
            "大尺度近常数方块的出现",
            "Occurrence of large nearly constant blocks",
        ),
        "anderson_spectrum_subset" => (
            "Anderson 谱的上包含关系",
            "The upper inclusion for the Anderson spectrum",
        ),
        "anderson_spectrum_lower" => (
            "Anderson 谱的下包含关系",
            "The lower inclusion for the Anderson spectrum",
        ),
        "anderson_from_components" => (
            "合并有界性与谱的两侧包含",
            "Combining boundedness and both spectral inclusions",
        ),
        "approx_eigenvalue_mem_spectrum" => (
            "近似特征值属于谱",
            "Approximate eigenvalues belong to the spectrum",
        ),
        "finite_box_approx_eigenvector" => (
            "有限方块上的近似特征向量",
            "Approximate eigenvectors on a finite box",
        ),
        "spectrum_lower_of_blocks" => (
            "由近常数方块推出谱下界",
            "A lower spectral inclusion from nearly constant blocks",
        ),
        "ae_blocks_simultaneous" => (
            "可数稠密参数的同时几乎处处结论",
            "Simultaneous almost-everywhere block properties",
        ),
        "anderson_spectrum_ae_sorry_free" => (
            "完整谱结论的无占位证明",
            "A placeholder-free proof of the full spectrum",
        ),
        "triPoint" => ("三角晶格点的定义", "Defining triangular-lattice points"),
        "triPoint_sanity" => (
            "晶格尺度与平方距离",
            "The lattice scale and squared distance",
        ),
        "colorOf" => (
            "模七晶格着色的定义",
            "Defining a lattice coloring modulo seven",
        ),
        "colorOf_sanity" => (
            "同色与模七同余的对应",
            "Relating equal colors to congruence modulo seven",
        ),
        "lattice_norm" => (
            "晶格点间的平方距离公式",
            "The squared-distance formula for lattice points",
        ),
        "covering" => (
            "三角晶格的平面覆盖界",
            "A plane-covering bound for the triangular lattice",
        ),
        "triColor" => (
            "从覆盖晶格构造平面着色",
            "Constructing a plane coloring from the lattice cover",
        ),
        "triColor_sanity" => (
            "平面颜色与邻近晶格代表",
            "Plane colors and their nearby lattice representatives",
        ),
        "sameColor_norm" => (
            "同色晶格点的范数下界",
            "A norm lower bound for equal-colored lattice points",
        ),
        "sameColor_dist_large" => (
            "同色晶格代表的距离下界",
            "Separation of equal-colored lattice representatives",
        ),
        "proper_coloring" => ("单位距离两点异色", "Different colors at unit distance"),
        "properColoring_seven" => ("平面的七色着色", "A seven-coloring of the plane"),
        "channel_nonneg" => (
            "三状态信道的非负性",
            "Nonnegativity of the three-state channel",
        ),
        "channel_sum" => (
            "三状态信道的行和为一",
            "Unit row sums of the three-state channel",
        ),
        "regular_supercritical" => (
            "正则树的超临界重构",
            "Supercritical reconstruction on a regular tree",
        ),
        "poisson_supercritical" => (
            "Poisson 树的超临界重构",
            "Supercritical reconstruction on a Poisson tree",
        ),
        "leafSum" => (
            "叶节点和的递归定义",
            "The recursive definition of the leaf sum",
        ),
        "leafSum_succ" => (
            "叶节点和的递推式",
            "The successor equation for the leaf sum",
        ),
        "toReal_channelPMF" => (
            "信道概率与实数权重的对应",
            "Relating channel probabilities to real weights",
        ),
        "channel_col_sum" => (
            "三状态信道的列和为一",
            "Unit column sums of the three-state channel",
        ),
        "channel_eigen" => (
            "中心化函数的信道特征关系",
            "The channel eigenrelation for centered functions",
        ),
        "observedLaw_isBroadcastLaw" => (
            "观测分布与广播过程的对应",
            "Relating the observation law to a broadcast process",
        ),
        "advantage_eq_reconAdvantage" => (
            "本地优势与库中重构优势相等",
            "Equality of local and library reconstruction advantage",
        ),
        "poissonLeaf_moments" => (
            "Poisson 叶节点和的一、二阶矩",
            "First and second moments of the Poisson leaf sum",
        ),
        "poissonLeaf_first_moment" => (
            "Poisson 叶节点和的一阶矩",
            "The first moment of the Poisson leaf sum",
        ),
        "poissonLeaf_second_moment" => (
            "Poisson 叶节点和的二阶矩界",
            "A second-moment bound for the Poisson leaf sum",
        ),
        "poisson_reconstructs_of_leaf_moments" => (
            "由叶节点矩估计推出重构",
            "Reconstruction from leaf-sum moment estimates",
        ),
        "collapse_reattach" => (
            "塌缩与重新连接的相容性",
            "Compatibility of collapse and reattachment",
        ),
        "existsLocalLabels" => (
            "三条关联边的局部标号",
            "Local labels for the three incident edges",
        ),
        "cutMass_triangleVertices" => (
            "三角展开的割质量分解",
            "Cut-mass decomposition for the triangle expansion",
        ),
        "triangle_expansion_face" => (
            "三角展开下的匹配多面体面对应",
            "Matching-polytope faces under triangle expansion",
        ),
        "minFace_linear_image" => (
            "线性映射下的最小面对应",
            "Minimal-face correspondence under a linear map",
        ),
        "channelWeight_nonneg" => (
            "三态信道权重的非负性",
            "Nonnegativity of the three-state channel weights",
        ),
        "channelWeight_sum" => (
            "三态信道权重的行和为一",
            "Unit row sums of the three-state channel weights",
        ),
        "channelWeight_centred_eigen" => (
            "中心化指示函数的信道特征关系",
            "The channel eigenrelation for the centered indicator",
        ),
        "poissonWeight_nonneg" => (
            "Poisson 后代权重的非负性",
            "Nonnegativity of the Poisson offspring weights",
        ),
        "poissonWeight_mass" => (
            "Poisson 后代权重的总质量为一",
            "The Poisson offspring weights sum to one",
        ),
        "isBroadcastLaw_observationLaw" => (
            "观测分布满足广播律递归结构",
            "The observation law has the broadcast-law recursion",
        ),
        "exists_census_pair" => (
            "存在具多项式界的有限叶计数对",
            "A polynomial-bounded pair of finite leaf counts exists",
        ),
        "census_finite_le" => (
            "叶计数的多项式上界",
            "A polynomial bound on the leaf census",
        ),
        "stateCensus_moment" => ("状态计数的一阶矩", "The first moment of the state census"),
        "totalCensus_moment" => ("总叶数的一阶矩", "The first moment of the total leaf count"),
        "signedCensus_moment_data" => (
            "带号叶计数的一阶矩数据",
            "First-moment data for the signed leaf census",
        ),
        "signedCensus_second_moment_succ" => (
            "带号计数二阶矩的精确递推",
            "The exact recursion for the signed second moment",
        ),
        "signedCensus_second_moment_le" => (
            "Kesten–Stigum 条件下的一致二阶矩上界",
            "A uniform second-moment bound under Kesten–Stigum",
        ),
        "exists_C_of_KS" => (
            "二阶矩上界中的常数存在性",
            "Existence of the constant in the second-moment bound",
        ),
        "pmfTV_observationLaw_lower" => (
            "观测分布全变差的常数下界",
            "A constant lower bound on the observation-law total variation",
        ),
        "advantage_observationLaw_lower" => (
            "重构优势的常数下界",
            "A constant lower bound on reconstruction advantage",
        ),
        "reconstructs_iff_uniform_advantage" => (
            "可重构与一致优势下界的等价",
            "Reconstruction is equivalent to a uniform advantage bound",
        ),
        "regular_advantage_uniform_lower" => (
            "正则树上的一致优势下界",
            "A uniform advantage bound on regular trees",
        ),
        "poisson_advantage_uniform_lower" => (
            "Poisson 树上的一致优势下界",
            "A uniform advantage bound on Poisson trees",
        ),
        "reconstructs_of_uniform_advantage" => (
            "由一致优势下界推出可重构",
            "Reconstruction from a uniform advantage bound",
        ),
        "regular_reconstructs_above_KS" => (
            "正则树在 Kesten–Stigum 条件下的可重构性",
            "Regular trees reconstruct above Kesten–Stigum",
        ),
        "poisson_reconstructs_above_KS" => (
            "Poisson 树在 Kesten–Stigum 条件下的可重构性",
            "Poisson trees reconstruct above Kesten–Stigum",
        ),
        "producedMarkedValues_allSeams" => (
            "粘合图赋值满足全部接缝方程",
            "The glued-map assignment satisfies every seam equation",
        ),
        _ => return None,
    })
}

fn research_label(id: &str) -> Option<Label> {
    Some(match id {
        "research_cov" => (
            "研究全纯换元的库接口",
            "Investigate a holomorphic change-of-variables bridge",
        ),
        "field-recursion-upper" => (
            "研究场递归的有限上界",
            "Investigate a finite field-recursion bound",
        ),
        "limunder-pattern" => (
            "核对极限算子与模式泛函界",
            "Check the limit operator and pattern-functional bounds",
        ),
        "erreal-finite-inf" => (
            "扩展实数下确界的有限性",
            "Finiteness of an extended-real infimum",
        ),
        "zero-path-upper" => (
            "构造零重叠路径的上界见证",
            "Construct a zero-overlap upper-bound witness",
        ),
        "constant-box-bridge" => (
            "连接近常数方块与谱下界",
            "Connect nearly constant boxes to the spectral lower bound",
        ),
        "weyl-fallback" => (
            "研究 Weyl 判据的备用路线",
            "Investigate a fallback route through the Weyl criterion",
        ),
        "research_bridge_estimator" => (
            "连接广播过程与中心化估计量",
            "Connect the broadcast process to a centered estimator",
        ),
        "research_regular_estimator" => (
            "研究正则树的估计量矩界",
            "Investigate estimator moment bounds on regular trees",
        ),
        "research_poisson_estimator" => (
            "研究 Poisson 树的估计量矩界",
            "Investigate estimator moment bounds on Poisson trees",
        ),
        "research_poisson_leaf_moments" => (
            "检索 Poisson 叶节点矩的库引理",
            "Find library lemmas for Poisson leaf-sum moments",
        ),
        "research_poisson_route_audit" => (
            "核对 Poisson 重构路线与边界情形",
            "Audit the Poisson route and boundary cases",
        ),
        "expanded_matching_cut_route" => (
            "研究展开匹配的割质量分类",
            "Investigate cut-mass cases for expanded matchings",
        ),
        "minface_correspondence_route" => (
            "研究最小面的传递路线",
            "Investigate transport of minimal faces",
        ),
        "selfcontained_draft_scaffold" => (
            "整理适合单目标检查的证明草稿",
            "Prepare a draft for checking a single target",
        ),
        "draft_independent_audit" => (
            "独立核对已保存的证明草稿",
            "Independently audit the saved proof draft",
        ),
        _ => return None,
    })
}
