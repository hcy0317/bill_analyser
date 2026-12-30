async fn passkey_registration_start_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    credential_result(
        passkey_registration_start(&state, &headers, request_body_object(&body)).await,
    )
}
async fn passkey_registration_start(
    state: &HttpAppState,
    headers: &HeaderMap,
    body: Map<String, Value>,
) -> RouteResult<Value> {
    let (runtime, user, session_hash) = credential_current_user(state, headers).await?;
    require_credential_step_up(state, user.profile.id, &body)?;
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if name.is_empty() || name.len() > 100 || name.chars().any(char::is_control) {
        return Err(Box::new(desktop_invalid()));
    }
    let user_id = credential_user_id(user.profile.id)?;
    let rows = auth_credentials::list_passkeys(runtime.pool(), user_id)
        .await
        .map_err(credential_db_error)?;
    let keys = decode_passkeys(&rows)?;
    let (options, registration) = webauthn_runtime(state)?
        .start_passkey_registration(
            Uuid::from_u128(u128::from(user.profile.id.get())),
            &user.profile.username,
            &user.profile.username,
            Some(keys.iter().map(|key| key.cred_id().clone()).collect()),
        )
        .map_err(|_| credential_error())?;
    let id = new_credential_challenge_id()?;
    auth_credentials::store_auth_challenge(
        runtime.pool(),
        &AuthChallengeDraft {
            id: &id,
            user_id,
            purpose: "register",
            session_hash: &session_hash,
            source_hash: &session_hash,
            state: json!({"state":registration,"name":name}),
        },
    )
    .await
    .map_err(credential_db_error)?;
    Ok(json!({"requestId":id,"options":options}))
}

async fn passkey_registration_finish_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    credential_result(
        passkey_registration_finish(&state, &headers, request_body_object(&body)).await,
    )
}
async fn passkey_registration_finish(
    state: &HttpAppState,
    headers: &HeaderMap,
    body: Map<String, Value>,
) -> RouteResult<Value> {
    let (runtime, user, session_hash) = credential_current_user(state, headers).await?;
    let user_id = credential_user_id(user.profile.id)?;
    let id = body
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|id| desktop_id(id))
        .ok_or_else(credential_error)?;
    let (_, stored) = auth_credentials::consume_auth_challenge(
        runtime.pool(),
        id,
        "register",
        Some(user_id),
        &session_hash,
    )
    .await
    .map_err(credential_db_error)?
    .ok_or_else(credential_error)?;
    let response: RegisterPublicKeyCredential =
        serde_json::from_value(body.get("credential").cloned().unwrap_or(Value::Null))
            .map_err(|_| credential_error())?;
    let registration: PasskeyRegistration =
        serde_json::from_value(stored["state"].clone()).map_err(credential_db_error)?;
    let key = webauthn_runtime(state)?
        .finish_passkey_registration(&response, &registration)
        .map_err(|_| credential_error())?;
    let key_id = general_purpose::URL_SAFE_NO_PAD.encode(key.cred_id().as_ref());
    let name = stored["name"].as_str().ok_or_else(credential_error)?;
    auth_credentials::store_passkey(
        runtime.pool(),
        user_id,
        &key_id,
        name,
        &serde_json::to_value(&key).map_err(credential_db_error)?,
    )
    .await
    .map_err(credential_db_error)?;
    Ok(json!(true))
}

async fn passkey_remove_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let result: RouteResult<Value> = async {
        let body = request_body_object(&body);
        let (runtime, user, _) = credential_current_user(&state, &headers).await?;
        require_credential_step_up(&state, user.profile.id, &body)?;
        let id = body
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 2048)
            .ok_or_else(credential_error)?;
        let removed = auth_credentials::remove_passkey(
            runtime.pool(),
            credential_user_id(user.profile.id)?,
            id,
        )
        .await
        .map_err(credential_db_error)?;
        Ok(json!(removed))
    }
    .await;
    credential_result(result)
}

async fn passkey_authentication_start_handler(
    State(state): State<HttpAppState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    body: Bytes,
) -> Response {
    let result: RouteResult<Value> = async {
        let body = request_body_object(&body);
        let name = body
            .get("loginName")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty() && v.len() <= 256)
            .ok_or_else(credential_error)?;
        let runtime = open_postgres_runtime(&state)?;
        let user = get_postgres_login_user_by_login_name(runtime.pool(), name)
            .await
            .map_err(credential_db_error)?
            .ok_or_else(credential_error)?;
        if !user.is_active || login_lock_is_active(&user.locked_until) {
            return Err(credential_error());
        }
        let user_id = credential_user_id(user.profile.id)?;
        let rows = auth_credentials::list_passkeys(runtime.pool(), user_id)
            .await
            .map_err(credential_db_error)?;
        if rows.is_empty() {
            return Err(credential_error());
        }
        let keys = decode_passkeys(&rows)?;
        let (options, authentication) = webauthn_runtime(&state)?
            .start_passkey_authentication(&keys)
            .map_err(|_| credential_error())?;
        let versions: BTreeMap<_, _> = rows
            .iter()
            .map(|row| (row.credential_id.clone(), row.version))
            .collect();
        let id = new_credential_challenge_id()?;
        let source = connect_info
            .map(|ConnectInfo(peer)| peer.ip().to_string())
            .unwrap_or_else(|| "proxy".into());
        auth_credentials::store_auth_challenge(
            runtime.pool(),
            &AuthChallengeDraft {
                id: &id,
                user_id,
                purpose: "authenticate",
                session_hash: "",
                source_hash: &sha256_hex(&source),
                state: json!({"state":authentication,"versions":versions}),
            },
        )
        .await
        .map_err(credential_db_error)?;
        Ok(json!({"requestId":id,"options":options}))
    }
    .await;
    credential_result(result)
}

async fn passkey_authentication_finish_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match finish_passkey_user(&state, request_body_object(&body)).await {
        Ok(user) => {
            complete_verified_login(
                &state,
                &user,
                &header_value(&headers, header::USER_AGENT.as_str()),
                "passkey",
            )
            .await
        }
        Err(error) => *error,
    }
}
async fn finish_passkey_user(
    state: &HttpAppState,
    body: Map<String, Value>,
) -> RouteResult<AuthLoginUserRow> {
    let runtime = open_postgres_runtime(state)?;
    let id = body
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|id| desktop_id(id))
        .ok_or_else(credential_error)?;
    let (user_id, stored) =
        auth_credentials::consume_auth_challenge(runtime.pool(), id, "authenticate", None, "")
            .await
            .map_err(credential_db_error)?
            .ok_or_else(credential_error)?;
    let response: PublicKeyCredential =
        serde_json::from_value(body.get("credential").cloned().unwrap_or(Value::Null))
            .map_err(|_| credential_error())?;
    let authentication: PasskeyAuthentication =
        serde_json::from_value(stored["state"].clone()).map_err(credential_db_error)?;
    let result = webauthn_runtime(state)?
        .finish_passkey_authentication(&response, &authentication)
        .map_err(|_| credential_error())?;
    let key_id = general_purpose::URL_SAFE_NO_PAD.encode(result.cred_id().as_ref());
    let expected = stored["versions"][&key_id]
        .as_i64()
        .ok_or_else(credential_error)?;
    let row = auth_credentials::list_passkeys(runtime.pool(), user_id)
        .await
        .map_err(credential_db_error)?
        .into_iter()
        .find(|row| row.credential_id == key_id && row.version == expected)
        .ok_or_else(credential_error)?;
    let mut key: Passkey = serde_json::from_value(row.credential).map_err(credential_db_error)?;
    if key.update_credential(&result).is_none() {
        return Err(credential_error());
    }
    if !auth_credentials::update_passkey(
        runtime.pool(),
        user_id,
        &key_id,
        expected,
        &serde_json::to_value(key).map_err(credential_db_error)?,
    )
    .await
    .map_err(credential_db_error)?
    {
        return Err(credential_error());
    }
    let user_id = UserId::new(u64::try_from(user_id).map_err(|_| credential_error())?)
        .map_err(|_| credential_error())?;
    get_postgres_login_user_by_id(runtime.pool(), user_id)
        .await
        .map_err(credential_db_error)?
        .ok_or_else(credential_error)
}
