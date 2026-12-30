async fn tailscale_bind_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let result: RouteResult<Value> = async {
        let body = request_body_object(&body);
        let (runtime, user, _) = credential_current_user(&state, &headers).await?;
        require_credential_step_up(&state, user.profile.id, &body)?;
        let identity = trusted_tailscale_identity(&state, &headers).ok_or_else(credential_error)?;
        auth_credentials::bind_tailscale_identity(
            runtime.pool(),
            credential_user_id(user.profile.id)?,
            &identity,
        )
        .await
        .map_err(credential_db_error)?;
        Ok(json!(true))
    }
    .await;
    credential_result(result)
}
async fn tailscale_unbind_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let result: RouteResult<Value> = async {
        let body = request_body_object(&body);
        let (runtime, user, _) = credential_current_user(&state, &headers).await?;
        require_credential_step_up(&state, user.profile.id, &body)?;
        Ok(json!(auth_credentials::unbind_tailscale_identity(
            runtime.pool(),
            credential_user_id(user.profile.id)?
        )
        .await
        .map_err(credential_db_error)?))
    }
    .await;
    credential_result(result)
}
async fn tailscale_login_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    let result: RouteResult<AuthLoginUserRow> = async {
        let identity = trusted_tailscale_identity(&state, &headers).ok_or_else(credential_error)?;
        let runtime = open_postgres_runtime(&state)?;
        let id = auth_credentials::tailscale_identity_user(runtime.pool(), &identity)
            .await
            .map_err(credential_db_error)?
            .ok_or_else(credential_error)?;
        let user_id = UserId::new(u64::try_from(id).map_err(|_| credential_error())?)
            .map_err(|_| credential_error())?;
        let user = get_postgres_login_user_by_id(runtime.pool(), user_id)
            .await
            .map_err(credential_db_error)?
            .ok_or_else(credential_error)?;
        if !user.is_active || login_lock_is_active(&user.locked_until) {
            return Err(credential_error());
        }
        Ok(user)
    }
    .await;
    let user = match result {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if user.two_factor_enabled {
        return match issue_action_token(&user, "pending_2fa", 1, &state) {
            Ok(token) => success_result(StatusCode::OK, json!({"token":token,"need2FA":true})),
            Err(error) => *error,
        };
    }
    complete_verified_login(
        &state,
        &user,
        &header_value(&headers, header::USER_AGENT.as_str()),
        "tailscale",
    )
    .await
}
