# 前端模块与传输边界

Vue 3 与 TypeScript 共用业务模型。桌面入口 `desktop.html` 用 Vuetify，移动入口 `mobile.html` 用 Framework7；页面负责交互，Pinia 管理跨页面状态，服务层负责 REST。

## 页面与状态

- 两端路由用动态 `import()` 懒加载视图。未知路径回到受守卫保护的首页；未登录转 `/login`，未解锁转 `/unlock`。
- `echarts_lazy.ts` 与异步组件按需加载图表。独立请求并行发出；普通刷新不触发全账户余额重算。
- 交易列表、月度列表和趋势图只接受最近一代请求。完整刷新一次替换快照，分页追加保留展开状态；重置或登出使在途结果失效。
- 导入预览共享选择、信号与确认逻辑；两端布局不同，不另行推断选择总数。确认后失效相关交易、账户和统计缓存。

## 请求与回执

[共享服务](../../src/web/src/lib/services.ts)统一配置 Axios 地址、Bearer、响应封装、401 刷新与排队。视图不以独立 `fetch` 绕过拦截器。修改接口时同步检查 DTO、服务、store 和页面调用方。

浏览器与 Rust 在构建时读取同一份[写入回执路径](../../src/contracts/write-receipt-paths.json)。先排除字面前缀 `/api/bills/import`，其余只匹配完整根路径或以 `/` 分隔的子路径。导入使用[独立确认协议](import-pipeline.md)。

普通 JSON 写入在真正发送时才登记操作键。重启后通过 `/api/system/write-operations/:key` 核对未决结果；行动中心合并本地和服务端记录。网络中断不代表写入失败，不盲目重试。

## Windows 客户端

[Electron 薄客户端](../../src/desktop/README.md)连接已部署服务，复用 Web 业务界面，不打包第二套数据库或 HTTP 服务。浏览器登录与本地解锁见[认证边界](../architecture/auth-and-security.md)。
