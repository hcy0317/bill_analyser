# 本地开发与容器部署

本地开发只在容器中运行依赖，前后端分别直跑。生产部署由根目录 `compose.yml` 管理四项服务。两套环境不要共用个人账本。

## 本地开发

准备 Rust 工具链、Node.js 22+、npm、Docker Compose 和 PowerShell 7。Windows 原生构建依赖见[登录部署](server-login-deployment.md)。以下命令都从仓库根执行。

终端一：启动 PostgreSQL 和 Weaviate，等待服务就绪，再以开发配置运行 Rust。

```powershell
docker compose -f docker-compose.postgres.yml up -d postgres weaviate
$env:BILL_ANALYSER_RUNTIME_PROFILE = "dev"
cargo run -p bill-analyser-http --bin bill_http_server
```

本地默认端口为 PostgreSQL 5432、Weaviate 8088、HTTP 5000。使用自定义实例时显式配置 `BILL_ANALYSER_POSTGRES_URL`、`BILL_ANALYSER_WEAVIATE_ENDPOINT`。`BILL_ANALYSER_HTTP_BIND` 使用 IP 或 localhost 加非零端口。

终端二：先检查依赖状态，首次安装或锁文件变化后运行 `npm ci`。

```powershell
Invoke-RestMethod http://127.0.0.1:5000/api/health
npm --prefix src/web ci
npm --prefix src/web run dev
```

打开 `http://127.0.0.1:8081`。Vite 代理 `/api` 到 Rust。遇到 503 时检查[依赖就绪状态](../architecture/runtime-and-database.md)。停止时在各自终端按 Ctrl+C，再按需运行 `docker compose -f docker-compose.postgres.yml stop postgres weaviate`。

## 生产容器

默认验收脚本检查四项容器健康、环境密钥隔离、内置 OCR、汇率 DNS 与本机入口；需要额外验证公网站点、自定义 LLM allowlist 域名或 Tailscale Serve 时按需传入对应参数。

```powershell
.\scripts\prepare_docker_runtime.ps1
docker compose up -d --build
.\scripts\verify_docker_deployment.ps1
# 如需同时校验公网域名与 LLM allowlist 源，按需追加参数：
# .\scripts\verify_docker_deployment.ps1 -PublicUrl https://bill.example.com -RequiredLlmOrigin https://llm.example.com
```

准备脚本优先复用现有身份和密钥，在 `.runtime/docker/` 分开生成数据库与应用环境文件。前者只提供数据库身份，后者包含内部连接及应用密钥。禁止提交或复制到镜像。

前端发布在 `http://127.0.0.1:18082`，Nginx 同源转发 `/api`。PostgreSQL 与 Weaviate 不向宿主发布端口。配置外部访问时核对身份域、代理信任和[容灾边界](disaster-recovery.md)。内置识别依赖见[OCR 声明](../../deploy/ocr/NOTICE.md)。
