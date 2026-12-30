async fn preset_review_handler(State(state): State<HttpAppState>, headers: HeaderMap) -> Response {
    let user = match user_id_from_headers(&headers, &state.config) { Ok(v) => v, Err(r) => return *r };
    let runtime = match open_postgres_runtime(&state, "preset review") { Ok(v) => v, Err(r) => return *r };
    match bill_analyser_db::taxonomy::postgres_reads::review_postgres_legacy_presets(runtime.pool(), db_user_id(user)).await {
        Ok(rows) => success_result(StatusCode::OK, json!(rows)),
        Err(_) => category_db_error_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
struct PresetRepairRequest { id: i64, expected_version: i64, hide: bool }

async fn preset_repair_handler(State(state): State<HttpAppState>, headers: HeaderMap, Json(body): Json<PresetRepairRequest>) -> Response {
    let user = match user_id_from_headers(&headers, &state.config) { Ok(v) => v, Err(r) => return *r };
    let runtime = match open_postgres_runtime(&state, "preset repair") { Ok(v) => v, Err(r) => return *r };
    if body.id <= 0 || body.expected_version <= 0 {
        return (StatusCode::BAD_REQUEST, Json(json!({"success":false,"message":"positive id and expectedVersion required"}))).into_response();
    }
    match bill_analyser_db::taxonomy::postgres_reads::repair_postgres_legacy_preset(runtime.pool(), db_user_id(user), body.id, body.expected_version, body.hide).await {
        Ok(true) => success_result(StatusCode::OK, json!(true)),
        Ok(false) => (StatusCode::CONFLICT, Json(json!({"success":false,"message":"Category changed or is referenced. Refresh before retrying."}))).into_response(),
        Err(_) => category_db_error_response(),
    }
}
