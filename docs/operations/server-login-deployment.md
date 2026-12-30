# 服务器登录方式与部署边界

## Passkey / Windows Hello

将 `BILL_ANALYSER_PUBLIC_BASE_URL` 配置为用户实际访问的稳定 HTTPS 根地址。注册的 Passkey 属于该 RP 域名，不能在切换为任意 IP 或另一个域名后继续使用。服务器主备部署应保持同一个服务域、同一账本、凭据表、challenge 表和 JWT 密钥。HTTP localhost 只用于本机开发。

用户先使用已有密码和二步验证登录，在桌面“用户设置 → 安全”或移动“用户资料”中登记设备。重新验证支持当前密码或已启用的 TOTP；系统调用平台的 WebAuthn 验证界面，Windows 可使用 Windows Hello，也可使用支持用户验证的安全密钥或同步 Passkey。服务器不接触生物特征或设备私钥。

若设备丢失，使用密码及原有二步验证恢复码登录后移除凭据；必要时同时在会话管理中退出已有设备。移除凭据不等于撤销已经签发的会话。不要清理本地应用锁来绕过被锁定账户；新登录流程保留原锁边界。

## Tailscale

此方式默认关闭。只能在以下全部条件满足时启用：

- 公网/普通客户端不能直接访问可信身份注入入口。
- Tailscale Serve 验证访问者，可信网关获取其 `Tailscale-User-Login`。Funnel 和无用户身份的 tagged 设备不能用来模拟个人登录。
- 网关移除请求自带的 `Tailscale-User-*` 和 `X-Bill-Tailscale-Proxy-Secret`，随后仅将 Serve 验证的身份转发，并注入管理员保管的独立随机证明。
- 后端的 `BILL_ANALYSER_TAILSCALE_AUTH_PROXY_SECRET` 与网关注入值一致，至少32字节，保存在受保护的环境文件中；不得发送到前端或写进仓库。
- 后端端口/代理网络受限，其他入口必须丢弃身份和证明头。仅转发 Tailscale 头、不提供可信边界的 Nginx 配置不满足要求。

用户经该入口访问后，先以现有方式登录并重新验证，再显式绑定当前 Tailscale 身份。一个身份只能绑定一个账户；不存在按邮箱自动认领。后续 Tailscale 登录仍要求账户已启用的二步验证码。解除绑定、身份变更和已登录设备撤销分别处理。

本功能不会自行修改 tailnet ACL、Serve、网关或生产网络配置，启用前必须验证上述边界。可在未启用 Tailscale 登录时继续使用密码、Passkey 和系统浏览器授权。

## Tailscale OIDC（tsidp）

如不希望自建注入 `X-Bill-Tailscale-Proxy-Secret` 的可信反代网关，可启用标准 Tailscale OIDC（如 `tailscale/tsidp`），与可信代理头登录、Passkey 和密码登录并行共存（默认关闭）：

- 必须配置稳定的 `BILL_ANALYSER_PUBLIC_BASE_URL`（HTTPS 根地址，本机开发允许 HTTP localhost）；回调地址固定为 `{BILL_ANALYSER_PUBLIC_BASE_URL}/api/auth/tailscale/oidc/callback`，需在 `tsidp` / OIDC 客户端配置中登记该精确 Redirect URI。
- 在受保护的服务环境文件（如 Docker Compose 使用的 `.runtime/docker/backend.env`，不进入仓库或前端）中配置 `BILL_ANALYSER_TAILSCALE_OIDC_ISSUER_URL`（如 `https://idp.<your-tailnet>.ts.net`）与 `BILL_ANALYSER_TAILSCALE_OIDC_CLIENT_ID`；机密客户端另配 `BILL_ANALYSER_TAILSCALE_OIDC_CLIENT_SECRET`。
- 可选配置 `BILL_ANALYSER_TAILSCALE_OIDC_ALLOWED_TAILNET`（例如 `<your-tailnet>.ts.net`）强制校验 ID Token 中的 `tailnet` 声明，及 `BILL_ANALYSER_TAILSCALE_OIDC_SCOPES`（默认 `openid profile email`）。待完成 OIDC 交易按直连来源与全局上限做有界限流（不信任未验证的 `X-Forwarded-For` 请求头），共享反代出口下高并发登录需留意该每来源配额。
- 后端使用 Authorization Code + PKCE (`S256`) + `HttpOnly; SameSite=Lax` Cookie 绑定状态与短期完成票据，使用 JWKS 验证 ID Token 签名；用户须先登录并完成 5 分钟内 step-up 验证后在桌面“用户设置 → 安全”或移动“用户资料”显式绑定（以 `{issuer}#{sub}` 全局唯一绑定，不自动建号也不按邮箱自动认领），后续登录继续保留已启用的二步验证。

## 构建

服务端固定使用 `webauthn-rs 0.5.5`，最低 Rust 1.88；现有 Rust 1.89 容器构建满足要求。验证库依赖的 OpenSSL 通过 `openssl` 的 vendored feature 静态构建，运行端无需另装 OpenSSL DLL。

Windows 构建机需要 MSVC Build Tools 和完整的原生 Windows Perl。Git for Windows 的精简 Perl 不保证满足构建模块要求。可安装完整 Perl，或在当前终端将 `OPENSSL_SRC_PERL` 指向经官方校验的便携版 `perl.exe`；无需修改全局 PATH。Perl 只用于构建，不进入 Electron 薄包。完整工作区覆盖率可以复用同一版本已构建的静态 OpenSSL（`OPENSSL_DIR`、`OPENSSL_STATIC=1`、`OPENSSL_NO_VENDOR=1`），但不能删除或排除 Rust 业务模块。
