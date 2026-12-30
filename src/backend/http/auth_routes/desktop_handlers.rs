use bill_analyser_db::auth_desktop;

fn desktop_invalid() -> Response {
    auth_rest_error_response(AuthRestError::invalid_request(
        "Invalid desktop authorization request",
    ))
}

fn desktop_unavailable() -> Response {
    auth_rest_error_response(AuthRestError::new(
        409,
        "Authorization unavailable",
        "Authorization is pending, expired, declined or already used",
    ))
}

fn desktop_id(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn desktop_proof(body: &Map<String, Value>) -> Option<(&str, String)> {
    let id = body.get("requestId")?.as_str()?;
    let verifier = body.get("verifier")?.as_str()?;
    (desktop_id(id) && desktop_id(verifier)).then(|| {
        (
            id,
            general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
        )
    })
}

async fn desktop_start_handler(
    State(state): State<HttpAppState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    body: Bytes,
) -> Response {
    let body = request_body_object(&body);
    let challenge = body
        .get("challenge")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !desktop_id(challenge) {
        return desktop_invalid();
    }
    let runtime = match open_postgres_runtime(&state) {
        Ok(r) => r,
        Err(e) => return *e,
    };
    let mut random = [0_u8; 38];
    if SystemRandom::new().fill(&mut random).is_err() {
        return db_error_response();
    }
    let id = general_purpose::URL_SAFE_NO_PAD.encode(&random[..32]);
    let code = random[32..]
        .iter()
        .map(|v| format!("{v:02X}"))
        .collect::<String>();
    // Never trust arbitrary forwarding headers to bypass admission limits.
    let source = connect_info
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_else(|| "proxy".into());
    match auth_desktop::create_desktop_login(
        runtime.pool(),
        &id,
        challenge,
        &code,
        "Bill Analyser Desktop",
        &sha256_hex(&source),
    )
    .await
    {
        Ok(()) => success_result(
            StatusCode::OK,
            json!({"requestId":id,"userCode":code,"expiresIn":300,"interval":3}),
        ),
        Err(DbError::InvalidOperation(_)) => auth_rest_error_response(AuthRestError::new(
            429,
            "Too Many Requests",
            "Too many pending desktop authorizations",
        )),
        Err(_) => db_error_response(),
    }
}

async fn desktop_request_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Err(e) = authenticated_user(&headers, &state) {
        return *e;
    }
    let id = query
        .get("requestId")
        .map(String::as_str)
        .unwrap_or_default();
    if !desktop_id(id) {
        return desktop_invalid();
    }
    let runtime = match open_postgres_runtime(&state) {
        Ok(r) => r,
        Err(e) => return *e,
    };
    match auth_desktop::read_desktop_login(runtime.pool(), id).await {
        Ok(Some(name)) => success_result(StatusCode::OK, json!({"clientName":name})),
        Ok(None) => desktop_unavailable(),
        Err(_) => db_error_response(),
    }
}

async fn desktop_approve_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let auth = match authenticated_user(&headers, &state) {
        Ok(a) => a,
        Err(e) => return *e,
    };
    let token = match parse_logout_bearer_token(&headers) {
        Ok(t) => t,
        Err(e) => return auth_rest_error_response(e),
    };
    let body = request_body_object(&body);
    let id = body
        .get("requestId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let code = body
        .get("userCode")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(approve) = body.get("approve").and_then(Value::as_bool) else {
        return desktop_invalid();
    };
    if !desktop_id(id) || code.len() != 12 || !code.bytes().all(|c| c.is_ascii_hexdigit()) {
        return desktop_invalid();
    }
    let Ok(user_id) = i64::try_from(auth.user_id.get()) else {
        return desktop_invalid();
    };
    let runtime = match open_postgres_runtime(&state) {
        Ok(r) => r,
        Err(e) => return *e,
    };
    match auth_desktop::approve_desktop_login(
        runtime.pool(),
        id,
        &code.to_ascii_uppercase(),
        user_id,
        &sha256_hex(&token),
        approve,
    )
    .await
    {
        Ok(true) => success_result(StatusCode::OK, json!(true)),
        Ok(false) => desktop_unavailable(),
        Err(_) => db_error_response(),
    }
}

async fn desktop_status_handler(State(state): State<HttpAppState>, body: Bytes) -> Response {
    let body = request_body_object(&body);
    let Some((id, challenge)) = desktop_proof(&body) else {
        return desktop_invalid();
    };
    let runtime = match open_postgres_runtime(&state) {
        Ok(r) => r,
        Err(e) => return *e,
    };
    match auth_desktop::desktop_login_status(runtime.pool(), id, &challenge).await {
        Ok(Some(approved)) => success_result(StatusCode::OK, json!({"approved":approved})),
        Ok(None) => desktop_unavailable(),
        Err(_) => db_error_response(),
    }
}

async fn desktop_exchange_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let body = request_body_object(&body);
    let Some((id, challenge)) = desktop_proof(&body) else {
        return desktop_invalid();
    };
    let runtime = match open_postgres_runtime(&state) {
        Ok(r) => r,
        Err(e) => return *e,
    };
    let user_id = match auth_desktop::consume_desktop_login(runtime.pool(), id, &challenge).await {
        Ok(Some(id)) => id,
        Ok(None) => return desktop_unavailable(),
        Err(_) => return db_error_response(),
    };
    let Ok(user_id) = u64::try_from(user_id)
        .ok()
        .and_then(|id| UserId::new(id).ok())
        .ok_or(())
    else {
        return desktop_invalid();
    };
    let user = match get_postgres_login_user_by_id(runtime.pool(), user_id).await {
        Ok(Some(user)) => user,
        Ok(None) => return desktop_unavailable(),
        Err(_) => return db_error_response(),
    };
    // The approving access session was issued only after password/2FA completion.
    complete_verified_login(
        &state,
        &user,
        &header_value(&headers, header::USER_AGENT.as_str()),
        "desktop-handoff",
    )
    .await
}
