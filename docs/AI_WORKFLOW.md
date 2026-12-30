# 维护者的 AI 协作手册

先从[架构地图](PROJECT_OVERVIEW.md)选定主题，再按[仓库规则](../AGENTS.md)限定可改范围。告诉助手要改变的行为、不能改变的边界和可复现的验收条件。

## 选择项目技能

项目专属技能在 `.agents/skills/`，按所改对象选用。

| 工作 | 技能 | 交付时检查 |
| --- | --- | --- |
| 页面交互 | [界面样式](../.agents/skills/bill-analyser-ui-style-reference/SKILL.md) | 两端布局、主题、窄屏与键盘操作 |
| 已登记来源缺陷 | [解析器维护](../.agents/skills/parser-maintenance/SKILL.md) | 合成复现、相邻来源不误判、标准行字段 |
| Gitea 工作流 | [CI 缓存纪律](../.agents/skills/gitea-ci-cache-discipline/SKILL.md) | 缓存键、预算、裁剪顺序和对应提交的运行证据 |

## 本地验收

1. 提供脱敏输入、实际结果和预期差异。先让助手定位事实来源，说明会影响哪些接口、存储和调用方。
2. 先复现，再用最小样例验证修复。涉及金额时人工核对原始数值、方向和最终展示；界面变更按[浏览器矩阵](testing/browser-test-matrix.md)验证。
3. 分别审阅 `git diff` 与 `git diff --cached`，核对新增文件和无关差异。按[测试门禁](testing/testing-and-ci-gates.md)运行本地检查。
4. 按[文档治理契约](GOVERNANCE.md)更新唯一维护页。交付时区分已通过、未运行和受阻项，附可复跑命令与实际结果。
