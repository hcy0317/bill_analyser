#[tokio::test]
async fn path_http_auth_versions_and_error_redaction() {
    let mut state = matching_test_state();
    state.config.postgres_url = None;
    for response in [
        transfer_path_context_handler(State(state.clone()), HeaderMap::new(), Path(1)).await,
        accept_transfer_path_handler(State(state.clone()), HeaderMap::new(), None).await,
        revoke_transfer_path_handler(State(state.clone()), HeaderMap::new(), Path(1), None).await,
    ] {
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        accept_transfer_path_handler(
            State(state.clone()),
            trusted_headers(),
            Some(Json(json!({})))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        revoke_transfer_path_handler(State(state.clone()), trusted_headers(), Path(1), None)
            .await
            .status(),
        StatusCode::PRECONDITION_REQUIRED
    );
    for body in [
        json!([]),
        json!({"expectedGroupVersion":0}),
        json!({"expectedGroupVersion":"1"}),
    ] {
        assert_eq!(
            revoke_transfer_path_handler(
                State(state.clone()),
                trusted_headers(),
                Path(1),
                Some(Json(body))
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
    }
    for response in [
        transfer_path_context_handler(State(state.clone()), trusted_headers(), Path(1)).await,
        accept_transfer_path_handler(
            State(state.clone()),
            trusted_headers(),
            Some(Json(json!({"operationId":"offline","hops":[]}))),
        )
        .await,
        revoke_transfer_path_handler(
            State(state.clone()),
            trusted_headers(),
            Path(1),
            Some(Json(json!({"expectedGroupVersion":1}))),
        )
        .await,
    ] {
        assert!(response.status().is_server_error());
    }
    let (status, body) = response_value(transfer_path_result(Err(MatchingRuntimeError::Db(
        "private connection details".into(),
    ))))
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!body.to_string().contains("private connection"));
}

#[tokio::test(flavor = "multi_thread")]
async fn path_http_real_round_trip_replay_conflict_and_clear(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = row_version_conflict_fixture("learning").await?;
    let runtime = fixture
        .state
        .open_postgres_repository_runtime("path-http")?;
    let pool = runtime.pool();
    let mut accounts = Vec::new();
    for name in ["path A", "path B"] {
        let id:i64=sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,currency) VALUES($1,$2,'cash','CNY') RETURNING id").bind(fixture.user_id).bind(name).fetch_one(pool).await?;
        accounts.push(id);
    }
    let mut bills = Vec::new();
    for (from, to, date) in [
        (accounts[0], accounts[1], "2026-10-04 10:00:00+08"),
        (accounts[1], accounts[0], "2026-10-04 11:00:00+08"),
    ] {
        let id:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id,target_account_id) VALUES($1,$2::timestamptz,1000,'expense','transfer',$3,$3,$4) RETURNING id").bind(fixture.user_id).bind(date).bind(from).bind(to).fetch_one(pool).await?;
        bills.push(id);
    }
    let headers = trusted_headers_for_user(fixture.user_id);
    let mut hops = Vec::new();
    for id in &bills {
        let (status, body) = response_value(
            transfer_path_context_handler(State(fixture.state.clone()), headers.clone(), Path(*id))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        hops.push(body["data"]["options"][0].clone());
    }
    let payload = json!({"operationId":"http-path","hops":hops});
    let (status, body) = response_value(
        accept_transfer_path_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Some(Json(payload.clone())),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["data"]["group"]["groupId"].as_i64().unwrap();
    assert_eq!(
        response_value(
            accept_transfer_path_handler(
                State(fixture.state.clone()),
                headers.clone(),
                Some(Json(payload))
            )
            .await
        )
        .await
        .1["data"]["replayed"],
        true
    );
    let (status, body) = response_value(
        revoke_transfer_path_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Path(id),
            Some(Json(json!({"expectedGroupVersion":9}))),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "TRANSFER_PATH_STATE_CONFLICT");
    assert_eq!(
        revoke_transfer_path_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Path(id),
            Some(Json(json!({"expectedGroupVersion":1})))
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        transfer_path_context_handler(
            State(fixture.state.clone()),
            trusted_headers_for_user(fixture.user_id + 1000000),
            Path(bills[0])
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    cleanup_row_version_conflict_fixture(&fixture).await?;
    Ok(())
}
