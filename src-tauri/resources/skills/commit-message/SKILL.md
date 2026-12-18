---
name: commit-message
description: 根据当前改动生成规范的 Git 提交信息（标题 + 要点），用户要求写 commit message、整理提交说明时使用。
---

# 提交信息

1. 查看 `git status` 与 `git diff --staged`（没有暂存就看 `git diff`），弄清改了哪些文件、为什么改。
2. 生成提交信息：
   - 第一行：`<type>: <简明标题>`，type 用 feat / fix / refactor / docs / test / chore，标题不超过 50 字，不加句号。
   - 空一行后列 1~4 条要点，说明改了什么、影响范围；不要复述代码细节。
   - 不写「由 AI 生成」之类的字样。
3. 只输出提交信息文本，方便用户直接复制；用户要求时再执行提交命令。
4. 不要提交未确认的密钥、令牌或本地临时文件；发现这类文件先提醒用户。
