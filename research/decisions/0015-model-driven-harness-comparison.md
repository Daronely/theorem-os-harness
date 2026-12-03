---
id: "0015"
title: Harness 主对照由同一模型逐题生成证明
status: accepted
date: "2026-12-03"
decided_by: 用户
related:
  - research/PROTOCOL.md
  - research/decisions/0013-solver-comparison.md
  - research/decisions/0014-pre-model-lean-tactics.md
---

# 0015 — Harness 主对照由同一模型逐题生成证明

比较 TheoremOS 和原生 Codex 的 harness 效果时，两边都将原始题面交给同一模型，由模型生成或修改证明，可以使用各自环境提供的 Lean 检查和反馈。TheoremOS 在此对照中关闭首次模型请求前的自动解题。通过数、用时和 token 沿用决策 0013。允许首次请求前自动解题的实验按决策 0014 解释为完整系统成绩。
