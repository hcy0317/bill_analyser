---
name: parser-maintenance
description: 用于 Bill Analyser 已登记账单解析器的缺陷复现、检测防碰撞与 StandardBill 回归验证。现有银行或钱包账单出现识别串号、表格乱码、PDF 行列错位或交易符号错误时启用。仅处理 R228 冻结范围内的已复现问题，不用于调研新机构、扩展格式、通用列映射或新增接口字段。
short-summary: 维护已登记解析器：合成复现、相邻误识别防护、标准账单与导入链回归。
---

# Bill Analyser 解析器缺陷维护

## 触发与非触发边界

自 R228 起冻结现有 18 个已登记账单解析器。只对已复现缺陷做精准维护与回归加固。
除非用户另行明确解冻授权，禁止主动调研、开发或注册新解析器。

- 应当启用：已支持的导出样式被邻近解析器截获，或标准化后时间、符号、描述不符。
- 应当启用：现有 BIFF8 导出乱码，或同一银行 PDF 的旋转页出现行列错配。
- 不应启用：通用导入列映射、纯预览交互、数据库扩列或与解析无关的 REST 修改。
- 只有“某银行导不进来”而没有支持范围证据时，先索取脱敏结构和期望，不猜测机构格式。

## 执行步骤

1. 确认既有注册项、最相近的解析器、导出格式与首次出错阶段。
2. 构造合成最小样例，写出能够复现偏差的失败断言，记录期望和实得。
3. 依次核实输入解码、检测、行解析和标准化，只改第一个产生偏差的责任层。
4. 检查工厂路由与相邻负例，验证标准账单和导入预览，最后核算覆盖率。

### 1. 确定责任层

从 `AGENTS.md` 和 `docs/PROJECT_OVERVIEW.md` 确定业务边界，再按需查看：

- `src/backend/parsers/lib.rs`：解析器入口、公开类型和分发接口。
- `src/backend/parsers/types.rs`：`RawBill`、`StandardBill` 实际字段与序列化规则。
- 目标解析器及最接近的同类模块：比较表头、交易标记和拒绝条件。
- `tests/backend/parsers/parser_contracts.rs`：工厂路由与标准输出断言。
- `src/backend/http/import_routes/`：上传入口、参数传递和解析优先路径。
- `tests/backend/core/import_pipeline_contracts.rs`：解析后导入链契约。

复现记录至少包含以下信息，不记录客户或文件身份：

- 目标 `PARSER_ID`、相邻 ID、真实文件类型和扩展名。
- 触发缺陷的最小结构差异，以及删除该差异后应恢复的行为。

若问题只在预览编辑或确认后出现，先比较解析输出和后续输入，再决定是否改解析层。

### 2. 合成复现

- 优先复用 `tests/fixtures/import_samples/` 下已核实为合成的稳定夹具。
- 构造最短必要的表头、数据行、结束标记和易混淆行，不复制原账单内容。
- 给关键列使用彼此不同的合成值，便于发现错列、截断和多行合并。
- 断言行数、顺序、交易类型和金额，而非仅判断返回成功。

#### BIFF8 与编码

- 真实 `.xls` 结构用 `src/backend/parsers/spreadsheet/xls_test_support.rs` 的 `SyntheticWorkbook` 在内存生成。
- 模拟实际 CODEPAGE 声明和中文单元格，不以重命名 CSV 代替 BIFF8。
- 逐字节乱码先查 `src/backend/parsers/spreadsheet/xls_codepage.rs` 对声明的处理。
- 对照正常声明与异常声明，验证修复没有二次解码正确文本。
- 不在单个机构模块加入猜测编码的兜底，也不增加真实二进制样本。

#### PDF 与坐标

- 统一由 `src/backend/parsers/pdf.rs` 打开文档并生成逐页文本网格。
- 先应用内容流 CTM 与页面 `/Rotate`，再分行、分列和重建阅读顺序。
- 对比同一合成布局的正常页与旋转页，关注日期、摘要和金额是否仍在同一行。
- 专属解析器只消费逐页网格，不重复打开 PDF 或自行旋转已变换的坐标。
- 打开失败与布局失败分开断言；不可用吞掉错误的方式伪装成空账单。
- `pdf_password` 仅由本次 multipart 上传传入，隐私要求见下方护栏。

### 3. 检测与分发

先收紧 `can_parse()`，再处理确有问题的字段。为目标与最接近的相邻解析器建立双向单测：

| 合成输入 | 目标解析器 | 相邻解析器 |
| --- | --- | --- |
| 目标的原始失败样例 | 接受 | 拒绝 |
| 相邻解析器的已支持样例 | 拒绝 | 接受 |
| 仅保留两者共有列名的无效样例 | 拒绝 | 拒绝 |

- 不能仅靠文件扩展名、通用“日期”或“金额”列认定来源。
- 通过 `parse_dedicated_import_bytes()` 验证工厂最终选择预期 `PARSER_ID`。
- 单个解析器成功不足以证明工厂正确；确认相邻模块不会抢先认领。
- 不靠移动注册顺序遮盖过宽检测。确需改变优先级时给出冲突复现和顺序依据。

### 4. StandardBill 契约

让解析行通过 `post_process_raw_bills()`，不在专属解析器复制公共标准化。

- `date` 统一为 `YYYY-MM-DD HH:MM:SS`，验证日期和时间未被误拆。
- `amount` 使用既有 `Money` 转换；支出负、收入正，避免对带符号金额重复取反。
- 核对外部元值进入内部整数分的边界，人工验证小数与正负号；例如支出 12.34 元对应 -1234 分。
- `type` 映射既有交易族，退款和转账遵循现有规则，不自行发明枚举。
- `description` 保留分类与预览所需信息，不混入页眉、合计或相邻行。
- `source_account_id` 等于目标 `PARSER_ID`，不能使用个人账号代替。

### 5. 集成与回归

1. 检查 `parser → dedup → preview → learning → confirm` 的调用顺序。
2. 对比标准化行与预览行，核对数量、时间、金额、来源及分类输入。
3. 只有证据指向上传路径时才修改 HTTP 传参，不借机改变 API 或数据库。
4. 维护流程变化时核对 `docs/parsers/add-parser-standard-flow.md`；历史名称不代表已解冻。
5. 稳定运行事实变化才更新 `docs/PROJECT_OVERVIEW.md`，不写临时排障日志。

在仓库根执行聚焦回归和完整 Rust 门禁：

```sh
cargo test -p bill-analyser-parsers
cargo test -p bill-analyser-core --test import_pipeline_contracts
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo llvm-cov --workspace --lcov --output-path workspace.lcov --fail-under-lines 35
```

工作区覆盖率命令包含测试。使用 `workspace.lcov` 和业务 diff 核算改动可执行行，要求 >90%。

## 硬安全与护栏

- 严禁读取或提交真实个人账单；失败报告仅描述合成输入形状和断言差异。
- PDF 密码仅用于当次内存解密，绝不记录、提交、落盘或复用，禁止输出请求体和密码值。
- 不为复现创建真实交易或修改用户数据库。清理或破坏性操作须先展示目标并获用户明确确认。
- 不在 `src/parsers/` 建影子实现；不得以维护名义扩大支持范围。
- 保持现有标签契约，不新增 REST、预览字段或 DB 列。文档与测试使用受控标签示例：
  `parser:<parser_id>`、`record_origin:wallet_statement`、`channel:bank_card`、`txn_family:expense`、`institution:icbc`。

## 完成条件

1. 有复现前失败和修复后通过的同一断言，说明根因、目标 ID 与影响边界。
2. 目标正例、相邻负例、工厂路由、标准化和导入预览均有实测证据。
3. 报告聚焦测试、格式、Clippy、全局和改动行覆盖率；未验证项明确标注。
4. 登记集合未扩大，差异不含真实样本、密码或无关接口变更。
