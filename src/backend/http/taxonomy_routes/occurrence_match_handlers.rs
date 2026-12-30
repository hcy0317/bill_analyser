#[derive(Deserialize,Default)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct OccurrenceMatchPageQuery { #[serde(default)] offset:i64 }

#[derive(Deserialize,Default)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct OccurrenceActualBillQuery { #[serde(default)] offset:i64, bill_id:Option<i64> }

#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct OccurrenceMatchVersion { expected_version:i64 }

fn optional_occurrence_response<T:serde::Serialize>(result:bill_analyser_db::DbResult<Option<T>>)->Response {
    match result { Ok(None)=>not_found("Occurrence or actual bill not found"), result=>occurrence_response(result) }
}

async fn occurrence_matches_handler(State(state):State<HttpAppState>,headers:HeaderMap,Path(id):Path<i64>,query:Result<Query<OccurrenceMatchPageQuery>,axum::extract::rejection::QueryRejection>)->Response {
    let user=match user_id_from_headers(&headers,&state.config) {Ok(user)=>db_user_id(user),Err(error)=>return *error};
    let Query(query)=match query {Ok(query)=>query,Err(_)=>return bad_request("Invalid occurrence history query")};
    let runtime=match open_postgres_runtime(&state,"occurrence matches") {Ok(runtime)=>runtime,Err(error)=>return *error};
    optional_occurrence_response(bill_analyser_db::schedule_occurrences::matches::occurrence_match_report_page(runtime.pool(),user,id,query.offset).await)
}

async fn occurrence_actual_bills_handler(State(state):State<HttpAppState>,headers:HeaderMap,Path(id):Path<i64>,query:Result<Query<OccurrenceActualBillQuery>,axum::extract::rejection::QueryRejection>)->Response {
    let user=match user_id_from_headers(&headers,&state.config) {Ok(user)=>db_user_id(user),Err(error)=>return *error};
    let Query(query)=match query {Ok(query)=>query,Err(_)=>return bad_request("Invalid actual bill query")};
    let runtime=match open_postgres_runtime(&state,"occurrence matches") {Ok(runtime)=>runtime,Err(error)=>return *error};
    optional_occurrence_response(bill_analyser_db::schedule_occurrences::matches::occurrence_bill_candidates(runtime.pool(),user,id,query.bill_id,query.offset).await)
}

async fn link_occurrence_bill_handler(State(state):State<HttpAppState>,headers:HeaderMap,Path(id):Path<i64>,body:Bytes)->Response {
    let user=match user_id_from_headers(&headers,&state.config) {Ok(user)=>db_user_id(user),Err(error)=>return *error};
    let value=match parse_json_body(body) {Ok(value)=>value,Err(error)=>return *error};
    if value.get("expectedVersion").is_none() || value.get("expectedBillVersion").is_none() {return error_response(StatusCode::PRECONDITION_REQUIRED,"Occurrence and actual bill versions are required");}
    let command=match serde_json::from_value::<bill_analyser_db::schedule_occurrences::matches::LinkOccurrenceBill>(value) {Ok(command)=>command,Err(_)=>return bad_request("Invalid occurrence allocation")};
    let runtime=match open_postgres_runtime(&state,"occurrence matches") {Ok(runtime)=>runtime,Err(error)=>return *error};
    optional_occurrence_response(bill_analyser_db::schedule_occurrences::matches::link_occurrence_bill(runtime.pool(),user,id,&command).await)
}

async fn unlink_occurrence_bill_handler(State(state):State<HttpAppState>,headers:HeaderMap,Path((id,match_id)):Path<(i64,i64)>,body:Bytes)->Response {
    let user=match user_id_from_headers(&headers,&state.config) {Ok(user)=>db_user_id(user),Err(error)=>return *error};
    let value=match parse_json_body(body) {Ok(value)=>value,Err(error)=>return *error};
    if value.get("expectedVersion").is_none() {return error_response(StatusCode::PRECONDITION_REQUIRED,"Occurrence version is required");}
    let version=match serde_json::from_value::<OccurrenceMatchVersion>(value) {Ok(version)=>version,Err(_)=>return bad_request("Invalid occurrence version")};
    let runtime=match open_postgres_runtime(&state,"occurrence matches") {Ok(runtime)=>runtime,Err(error)=>return *error};
    optional_occurrence_response(bill_analyser_db::schedule_occurrences::matches::unlink_occurrence_bill(runtime.pool(),user,id,match_id,version.expected_version).await)
}
