---
id: "0014"
title: 完整求解系统可在首次模型请求前尝试固定 Lean 策略
status: accepted
date: "2026-12-03"
decided_by: 用户
related:
  - research/PROTOCOL.md
  - research/decisions/0013-solver-comparison.md
---

# 0014 — 完整求解系统可在首次模型请求前尝试固定 Lean 策略

用户选择比较完整求解系统，允许 TheoremOS 在首次模型请求前尝试固定、与题目无关的 Lean 策略。候选须经同一独立裁判确认，在完整系统通过数中单列零模型请求通过的题。未命中时由原模型流程继续，两阶段共用每题时限。此前仅包含模型求解流程的评测保留其原有口径。
