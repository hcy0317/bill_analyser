#[tokio::test]
async fn allocation_http_rejects_missing_auth_invalid_requests_and_missing_versions() {
    let mut state = matching_test_state();
    state.config.postgres_url = None;
    assert_eq!(
        transfer_allocation_context_handler(State(state.clone()), HeaderMap::new(), Path(1))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        accept_transfer_allocation_handler(State(state.clone()), HeaderMap::new(), None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        revoke_transfer_allocation_handler(State(state.clone()), HeaderMap::new(), Path(1), None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        accept_transfer_allocation_handler(
            State(state.clone()),
            trusted_headers(),
            Some(Json(json!({})))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let (status, body) = response_value(
        revoke_transfer_allocation_handler(State(state.clone()), trusted_headers(), Path(1), None)
            .await,
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_REQUIRED);
    assert_eq!(body["code"], "TRANSFER_ALLOCATION_VERSION_REQUIRED");
    for value in [
        json!([]),
        json!({"expectedGroupVersion":0}),
        json!({"expectedGroupVersion":"1"}),
    ] {
        assert_eq!(
            revoke_transfer_allocation_handler(
                State(state.clone()),
                trusted_headers(),
                Path(1),
                Some(Json(value))
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let (status, body) = response_value(transfer_allocation_result(Err(MatchingRuntimeError::Db(
        "synthetic private database detail".into(),
    ))))
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["error"], "Transfer allocation operation failed");
    assert!(!body.to_string().contains("synthetic private"));
    for response in [
        transfer_allocation_context_handler(State(state.clone()), trusted_headers(), Path(1)).await,
        accept_transfer_allocation_handler(
            State(state.clone()),
            trusted_headers(),
            Some(Json(json!({"operationId":"offline","members":[]}))),
        )
        .await,
        revoke_transfer_allocation_handler(
            State(state.clone()),
            trusted_headers(),
            Path(1),
            Some(Json(json!({"expectedGroupVersion":1}))),
        )
        .await,
    ] {
        assert!(response.status().is_server_error());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn allocation_http_reads_real_capacity_accepts_split_and_clears_with_cas(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = row_version_conflict_fixture("learning").await?;
    let runtime = fixture
        .state
        .open_postgres_repository_runtime("transfer-allocation-http")?;
    let pool = runtime.pool();
    let mut bills = Vec::new();
    for (name, direction, amount) in [
        ("split-out", "expense", 1575_i64),
        ("split-in-one", "income", 1000),
        ("split-in-two", "income", 575),
    ] {
        let account:i64=sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,currency) VALUES($1,$2,'cash','CNY') RETURNING id").bind(fixture.user_id).bind(name).fetch_one(pool).await?;
        let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id) VALUES($1,'2026-10-04 12:00:00+08',$2,$3,$3,$4,$4) RETURNING id").bind(fixture.user_id).bind(amount).bind(direction).bind(account).fetch_one(pool).await?;
        bills.push(bill);
    }
    let headers = trusted_headers_for_user(fixture.user_id);
    let (status, context) = response_value(
        transfer_allocation_context_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Path(bills[0]),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let members:Vec<Value>=context["data"]["options"].as_array().unwrap().iter().map(|leg|json!({"billId":leg["billId"],"accountId":leg["accountId"],"role":leg["role"],"amountMinorUnits":leg["remainingMinorUnits"],"expectedBillVersion":leg["billVersion"],"expectedAccountVersion":leg["accountVersion"]})).collect();
    let payload = json!({"operationId":"http-split-1","members":members});
    let (status, accepted) = response_value(
        accept_transfer_allocation_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Some(Json(payload.clone())),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    assert_eq!(accepted["data"]["group"]["allocationKind"], "split");
    let group = accepted["data"]["group"]["groupId"].as_i64().unwrap();
    let (status, conflict) = response_value(
        revoke_transfer_allocation_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Path(group),
            Some(Json(json!({"expectedGroupVersion":9}))),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "TRANSFER_ALLOCATION_STATE_CONFLICT");
    assert_eq!(
        revoke_transfer_allocation_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Path(group),
            Some(Json(json!({"expectedGroupVersion":1})))
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        transfer_allocation_context_handler(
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
