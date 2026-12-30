---
name: bill-analyser-ui-style-reference
description: 用于 Bill Analyser 的 Vue 页面布局、表单弹窗、表格、按钮和主题一致性检查。调整桌面 Vuetify 或移动 Framework7 界面、收支颜色、窄屏交互与深浅主题时启用，提供源码定位和回归验收步骤。不用于后端金额计算、接口契约变更或其他项目的通用设计咨询。
short-summary: 核对桌面与移动界面的布局、弹窗层级、金额配色和响应式表现。
---

# Bill Analyser 界面样式参考

## 触发与非触发边界

- 新增或调整 `src/web/src` 页面、组件、工具栏、卡片及操作区时使用。
- 收支颜色不跟随用户预设、弹窗窄屏溢出、深色主题失去对比度时使用。
- 若问题是账单金额本身不对，先追踪 API 与转换逻辑，不用颜色掩盖数值错误。
- 框架 API 细节查对应版本文档；这里仅约定项目内的组合与取舍。

## 执行步骤

1. 确认受影响端、页面、入口及操作状态，找到同端最接近的既有组件。
2. 按源码地图判断差异来自主题、共享样式、组件族还是页面局部。
3. 按语义选择颜色，再按端选择布局与控件，避免把桌面弹窗移植到移动端。
4. 检查主题、尺寸和交互状态，执行相关回归并说明实际覆盖范围。

### 源码地图

以下路径从仓库根开始。发生冲突时先对照主题入口、组件默认值和现有渲染结果。

- Desktop theme and default props: `src/web/src/desktop-main.ts`
- Mobile theme and app shell: `src/web/src/MobileApp.vue`
- Desktop global utilities: `src/web/src/styles/desktop/global.scss`
- Mobile global utilities: `src/web/src/styles/mobile/global.scss`
- Desktop amount colors: `src/web/src/styles/desktop/amount-color.scss`
- Mobile amount colors: `src/web/src/styles/mobile/amount-color.scss`
- Amount color presets: `src/web/src/core/color.ts`
- Brand-color follow-up touchpoints: `src/web/src/index.html`, `src/web/src/components/common/PinCodeInput.vue`
- Desktop button overrides: `src/web/src/styles/desktop/template/vuetify/components/_button.scss`
- Desktop field overrides: `src/web/src/styles/desktop/template/vuetify/components/_field.scss`
- Desktop table overrides: `src/web/src/styles/desktop/template/vuetify/components/_table.scss`
- Desktop dialog overrides: `src/web/src/styles/desktop/template/vuetify/components/_dialog.scss`
- Desktop shell example: `src/web/src/views/desktop/MainLayout.vue`
- Desktop confirm dialog example: `src/web/src/components/desktop/ConfirmDialog.vue`

### 颜色与作用域

- 品牌主色锚定 `#c67e48`。主操作读取主题色，不在页面派生十六进制变体。
- 改品牌时联查两个主题入口、两端 `global.scss`、`index.html` 与 `PinCodeInput.vue`。
- 优先使用 `var(--v-theme-*)`、`--default-icon-color` 和 Framework7 CSS 变量。
- `success` / `error` 表示状态，例如保存成功或请求失败。
- `.text-income` / `.text-expense` 表示收支文本，背景用 `.bg-income` / `.bg-expense`。
- 收支预设在 `core/color.ts`，两端通过各自的 `amount-color.scss` 落地。
- 例如：成功保存一笔支出，提示用 `success`，金额仍用 `.text-expense`。

### 桌面端：Vuetify

以 `MainLayout.vue` 为壳层参照，保留导航与内容区各自的滚动行为。

- 主操作紧邻标题，复用 `.title-and-toolbar`，避免在多个卡片上重复同一主按钮。
- 内容区优先使用 `v-card`、`v-card-text` 和 `v-divider`，不要堆叠无层级的裸块。
- 间距先用框架工具类与共享类，不为单页发明一套间距常量。

#### 按钮与表单

- `desktop-main.ts` 和 `_button.scss` 决定按钮默认行为。
- 常规操作用 `variant="outlined"`，工具栏和图标操作优先 `variant="text"`。
- 需强调的非破坏操作用 `variant="tonal"`；破坏操作用 `color="error"`。
- 表单优先 `variant="outlined"` 与 `density="comfortable"`。
- 参照 `_field.scss` 统一高度、悬停与聚焦状态，检查错误提示展开后的布局。

#### 表格与弹窗

- 表头、斑马纹与悬停沿用 `_table.scss` 和桌面全局样式，不给单表另设外观。
- 普通对话框采用 `v-dialog > v-card > v-toolbar + v-card-text + v-card-actions`。
- 确认框参照 `ConfirmDialog.vue` 区分主次动作，新增和编辑表单另按以下约定。

桌面新增/编辑弹窗以新增账户和编辑账户的视觉层级为准：

- For desktop add/edit forms, use centered `text-h4` title slots instead of compact toolbars.
- 宽度随视口变化，卡片使用 `pa-2 pa-sm-4 pa-md-8` 或等效分级内边距。
- 字段与内容间距对齐编辑账户流程，底部主次操作居中。
- 打开、校验失败和关闭时分别核对焦点；长内容滚动后仍能触达操作区。

### 移动端：Framework7

- 页面用 `f7-page` 与 `f7-navbar`；默认单列，保留页面容器滚动。
- 主操作使用带填充语义的 `f7-button`，次操作用 `f7-link` 或 `f7-list-button`。
- 操作紧邻对应列表或区块，不复制桌面密集工具栏。
- 选择和编辑优先使用 `sheet`、`popup` 或列表流程，而非桌面弹窗卡片。
- 对照 `MobileApp.vue` 核实安全区、暗色模式和 `theme-color` 元信息。
- 复用移动全局工具类，不把既有内联样式当作新增样式的模板。

### 样式落点

1. 全局默认值和主题令牌归对应端主题入口；不要把一端默认值强加给另一端。
2. 跨页面复用的视觉类放对应端 `global.scss`，金额语义仍归专用样式。
3. Vuetify 组件族覆盖放 `src/web/src/styles/desktop/template/vuetify/components/_*.scss`。
4. 单页特例保持局部；重复出现再提炼，已有共享类可表达时不新增内联样式。

### 回归矩阵

- 浅色与深色：逐一检查文字、边框、焦点、状态提示和两种收支预设。
- 常规与窄屏：加入长国际化标签、大金额和空列表，检查遮挡、折行与滚动。
- 交互：覆盖悬停、键盘聚焦、禁用、错误和破坏性操作的可辨识度。
- 双端共用组件：分别核对桌面和移动端，不能以浏览器缩窄替代另一套框架。

涉及桌面规则弹窗时，在 `src/web` 执行布局契约：

```sh
npx jest --runInBand ../../tests/web/views/desktop/pairingcenter/ruleDialogLayout.test.ts
```

前端代码交付在仓库根执行：

```sh
npm --prefix src/web run lint
npm --prefix src/web run test:coverage
npm --prefix src/web run build
```

## 硬安全与护栏

- 使用合成账户和交易核验界面，不展示个人账单、口令或真实账户截图。
- 只改变表现层；不借样式调整改变金额单位、保存条件、删除确认或请求契约。
- 如需清理或破坏性操作，先展示目标并获用户明确确认。

## 完成条件

1. 每项差异可定位到源码地图中的负责层，无重复主题常量或金额状态混用。
2. 交代实测端、主题、视口和控件状态，缺少的视觉验证单独列出。
3. 报告布局回归、lint、覆盖率及构建结果；前端全局 ≥91%，改动业务行 >90%。
