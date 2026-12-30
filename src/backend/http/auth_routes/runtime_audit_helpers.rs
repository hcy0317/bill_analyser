// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

include!("runtime_audit_helpers/postgres_helpers.rs");
include!("runtime_audit_helpers/payloads.rs");
include!("runtime_audit_helpers/response_helpers.rs");
// 该文件内容整体是 #[cfg(test)] 模块，必须同样按 test 配置门控：否则即使只构建 release
// 二进制，rustc 也要在编译期读到 tests/ 下的文件，镜像构建就被迫把测试源码一起 COPY 进去。
#[cfg(test)]
include!("../../../../tests/backend/http/internal/auth_runtime_audit_helpers.rs");
