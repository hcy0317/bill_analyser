#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OccurrenceQuery { status: Option<String>, limit: Option<i64>, offset: Option<i64> }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DiscoverOccurrencesRequest { #[serde(default)] after_template_id: i64 }

fn occurrence_response<T: serde::Serialize>(result: bill_analyser_db::DbResult<T>) -> Response {
    match result {
        Ok(result) => success_result(StatusCode::OK, json!(result)),
        Err(bill_analyser_db::DbError::InvalidOperation(message)) if message == "OCCURRENCE_VERSION_CONFLICT" => error_response(StatusCode::CONFLICT, "Occurrence changed; reload before retrying"),
        Err(bill_analyser_db::DbError::InvalidOperation(message)) => bad_request(message),
        Err(_) => error_response(StatusCode::INTERNAL_SERVER_ERROR,"Unable to read or save scheduled occurrences"),
    }
}

async fn list_occurrences_handler(State(state): State<HttpAppState>, headers: HeaderMap, query: Result<Query<OccurrenceQuery>,axum::extract::rejection::QueryRejection>) -> Response {
    let user = match user_id_from_headers(&headers,&state.config) { Ok(user)=>db_user_id(user),Err(error)=>return *error };
    let Query(query)=match query { Ok(query)=>query,Err(_)=>return bad_request("Invalid occurrence query") };
    let runtime=match open_postgres_runtime(&state,"scheduled occurrences") { Ok(runtime)=>runtime,Err(error)=>return *error };
    occurrence_response(bill_analyser_db::schedule_occurrences::list_occurrences(runtime.pool(),user,query.status.as_deref(),query.limit.unwrap_or(50),query.offset.unwrap_or(0)).await)
}

async fn discover_occurrences_handler(State(state):State<HttpAppState>,headers:HeaderMap,body:Bytes)->Response {
    let user=match user_id_from_headers(&headers,&state.config) { Ok(user)=>db_user_id(user),Err(error)=>return *error };
    let request:DiscoverOccurrencesRequest=match serde_json::from_slice(&body) { Ok(value)=>value,Err(_)=>return bad_request("Invalid occurrence discovery request") };
    let runtime=match open_postgres_runtime(&state,"scheduled occurrences") { Ok(runtime)=>runtime,Err(error)=>return *error };
    occurrence_response(bill_analyser_db::schedule_occurrences::discover_occurrences_page(runtime.pool(),user,Utc::now(),request.after_template_id).await)
}

async fn update_occurrence_handler(State(state):State<HttpAppState>,headers:HeaderMap,Path(id):Path<i64>,body:Bytes)->Response {
    let user=match user_id_from_headers(&headers,&state.config) { Ok(user)=>db_user_id(user),Err(error)=>return *error };
    let value=match parse_json_body(body) { Ok(value)=>value,Err(error)=>return *error };
    if value.get("expectedVersion").is_none() { return error_response(StatusCode::PRECONDITION_REQUIRED,"Occurrence version is required"); }
    let change=match serde_json::from_value::<bill_analyser_db::schedule_occurrences::OccurrenceChange>(value) { Ok(value)=>value,Err(_)=>return bad_request("Invalid occurrence change") };
    let runtime=match open_postgres_runtime(&state,"scheduled occurrences") { Ok(runtime)=>runtime,Err(error)=>return *error };
    match bill_analyser_db::schedule_occurrences::update_occurrence(runtime.pool(),user,id,&change).await {
        Ok(None)=>not_found("Occurrence not found"),
        result=>occurrence_response(result),
    }
}
