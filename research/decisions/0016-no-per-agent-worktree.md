---
id: "0016"
title: 新团队不要求每个成员有独立 worktree
status: accepted
date: "2026-12-05"
decided_by: 用户
related:
  - research/PROTOCOL.md
  - research/decisions/0002-persistent-proof-workers.md
  - research/decisions/0010-native-team-runtime-only.md
---

# 0016 — 新团队不要求每个成员有独立 worktree

用户确认团队内的子 Agent 无需各自绑定一个 Git worktree，以降低 TheoremOS 接入 Codex 原生团队的复杂度。本决定替代 0002 对每个成员独立工作区的要求。成员可以继续编写 Lean 和交付成果，Lead 自主分工，宿主独立验收整题。

每个求解运行仍有自己的工作区。Lead 为各个文件安排一名写者，成员直接保存源码、运行本地 Lean 检查并汇报。宿主在整队停写后冻结共享源码，独立验收整题。已有证据仍对应产生该证据的运行方式。
