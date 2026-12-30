#[cfg(test)]
mod server_credentials_helper_tests {
    use super::*;
    fn state(origin: &str) -> HttpAppState {
        HttpAppState::new(
            HttpShellConfig::default()
                .with_auth_jwt_secret("credential-helper-test")
                .with_public_base_url(origin)
                .with_tailscale_auth_proxy_secret("fixture-proxy-secret-at-least-32-bytes"),
        )
        .unwrap()
    }
    use crate::HttpShellConfig;
    #[test]
    fn stable_webauthn_origin_and_trusted_ingress_fail_closed() {
        for origin in [
            "",
            "invalid",
            "http://bill.example",
            "https://bill.example/path",
            "https://user@bill.example",
            "https://bill.example/?x=1",
            "https://bill.example/#x",
        ] {
            assert!(webauthn_runtime(&state(origin)).is_err(), "{origin}");
        }
        assert!(webauthn_runtime(&state("https://bill.example")).is_ok());
        assert!(webauthn_runtime(&state("http://localhost")).is_ok());
        let valid = state("https://bill.example");
        let mut headers = HeaderMap::new();
        headers.insert(
            "tailscale-user-login",
            HeaderValue::from_static("ALICE@example.test"),
        );
        assert!(trusted_tailscale_identity(&valid, &headers).is_none());
        headers.insert(
            "x-bill-tailscale-proxy-secret",
            HeaderValue::from_static("wrong"),
        );
        assert!(trusted_tailscale_identity(&valid, &headers).is_none());
        headers.insert(
            "x-bill-tailscale-proxy-secret",
            HeaderValue::from_static("fixture-proxy-secret-at-least-32-bytes"),
        );
        assert_eq!(
            trusted_tailscale_identity(&valid, &headers).as_deref(),
            Some("alice@example.test")
        );
        headers.insert(
            "tailscale-user-login",
            HeaderValue::from_static("bad identity"),
        );
        assert!(trusted_tailscale_identity(&valid, &headers).is_none());
        headers.insert(
            "x-bill-tailscale-proxy-secret",
            HeaderValue::from_str(&"x".repeat(1025)).unwrap(),
        );
        assert!(trusted_tailscale_identity(&valid, &headers).is_none());
        let no_trust =
            HttpAppState::new(HttpShellConfig::default().with_tailscale_auth_proxy_secret(""))
                .unwrap();
        assert!(trusted_tailscale_identity(&no_trust, &headers).is_none());
        assert!(decode_passkeys(&[StoredPasskey {
            credential_id: "id".into(),
            name: "name".into(),
            credential: Value::Null,
            version: 1
        }])
        .is_err());
    }
    #[test]
    fn credential_management_requires_a_fresh_same_user_step_up() {
        let state = state("https://bill.example");
        let user = UserId::new(1).unwrap();
        let now = Utc::now().timestamp();
        assert!(require_credential_step_up(&state, user, &Map::new()).is_err());
        for (uid, iat, valid) in [
            (1, now, true),
            (2, now, false),
            (1, now - 301, false),
            (1, now + 1, false),
        ] {
            let token = sign_jwt(
                &json!({"user_id":uid,"type":"step_up","iat":iat,"exp":now+3600}),
                &state,
            )
            .unwrap();
            let body = request_body_object(json!({"stepUpToken":token}).to_string().as_bytes());
            assert_eq!(
                require_credential_step_up(&state, user, &body).is_ok(),
                valid
            );
        }
        assert_eq!(credential_user_id(user).unwrap(), 1);
    }
}
