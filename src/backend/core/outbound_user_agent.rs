//! 中文导读：Bill Analyser 后端出站 HTTP 请求的统一 User-Agent 标识。
//!
//! 维护重点：新增出站 reqwest client 时统一调用 [`outbound_user_agent`]，不要各自硬编码；
//! 运维可用环境变量覆盖标识，但覆盖值必须先通过 header 安全校验。
//!
//! 不变式：返回值恒为非空、仅含 ASCII 可见字符与空格，可直接放入 HTTP 头；非法覆盖值静默回退默认值。

use std::env;

/// 覆盖默认出站 User-Agent 的环境变量名。
pub const OUTBOUND_USER_AGENT_ENV: &str = "BILL_ANALYSER_OUTBOUND_USER_AGENT";

/// 默认出站标识：`bill-analyser/<crate 版本>`。
pub fn default_outbound_user_agent() -> String {
    format!("bill-analyser/{}", env!("CARGO_PKG_VERSION"))
}

/// 当前出站标识：优先使用环境变量覆盖，非法或空白值回退默认值。
pub fn outbound_user_agent() -> String {
    outbound_user_agent_from(env::var(OUTBOUND_USER_AGENT_ENV).ok().as_deref())
}

/// 纯函数形式：把候选值规范化成可安全放入 HTTP 头的标识，非法输入回退默认值。
pub fn outbound_user_agent_from(candidate: Option<&str>) -> String {
    candidate
        .and_then(sanitize_outbound_user_agent)
        .unwrap_or_else(default_outbound_user_agent)
}

fn sanitize_outbound_user_agent(raw: &str) -> Option<String> {
    let trimmed = raw.trim();

    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|character| character.is_ascii_graphic() || character == ' ')
    {
        return None;
    }

    Some(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static USER_AGENT_ENV_LOCK: Mutex<()> = Mutex::new(());

    struct UserAgentEnvRestore(Option<String>);

    impl UserAgentEnvRestore {
        fn capture() -> Self {
            Self(env::var(OUTBOUND_USER_AGENT_ENV).ok())
        }
    }

    impl Drop for UserAgentEnvRestore {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => env::set_var(OUTBOUND_USER_AGENT_ENV, value),
                None => env::remove_var(OUTBOUND_USER_AGENT_ENV),
            }
        }
    }

    #[test]
    fn default_user_agent_identifies_the_runtime() {
        assert_eq!(
            default_outbound_user_agent(),
            format!("bill-analyser/{}", env!("CARGO_PKG_VERSION"))
        );
        assert!(default_outbound_user_agent().starts_with("bill-analyser/"));
    }

    #[test]
    fn candidate_values_are_accepted_only_when_header_safe() {
        assert_eq!(
            outbound_user_agent_from(Some("acme-bridge/2.0 (+https://example.test)")),
            "acme-bridge/2.0 (+https://example.test)"
        );
        assert_eq!(
            outbound_user_agent_from(Some("  spaced-agent/1.0  ")),
            "spaced-agent/1.0"
        );
        assert_eq!(
            outbound_user_agent_from(Some("")),
            default_outbound_user_agent()
        );
        assert_eq!(
            outbound_user_agent_from(Some("   ")),
            default_outbound_user_agent()
        );
        assert_eq!(
            outbound_user_agent_from(None),
            default_outbound_user_agent()
        );
        // 头部注入与超范围字符必须回退默认值。
        assert_eq!(
            outbound_user_agent_from(Some("agent/1.0\r\nX-Injected: 1")),
            default_outbound_user_agent()
        );
        assert_eq!(
            outbound_user_agent_from(Some("代理/1.0")),
            default_outbound_user_agent()
        );
    }

    #[test]
    fn environment_override_wins_and_restores_after_drop() {
        let _guard = USER_AGENT_ENV_LOCK.lock().expect("env lock");
        let restore = UserAgentEnvRestore::capture();

        env::remove_var(OUTBOUND_USER_AGENT_ENV);
        assert_eq!(outbound_user_agent(), default_outbound_user_agent());

        env::set_var(OUTBOUND_USER_AGENT_ENV, "team-gateway/9.9");
        assert_eq!(outbound_user_agent(), "team-gateway/9.9");

        env::set_var(OUTBOUND_USER_AGENT_ENV, "  ");
        assert_eq!(outbound_user_agent(), default_outbound_user_agent());

        drop(restore);
    }
}
