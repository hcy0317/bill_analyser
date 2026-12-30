#[tokio::test(flavor = "multi_thread")]
async fn settlement_http_preserves_original_units_evidence_and_clear_versions(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = row_version_conflict_fixture("learning").await?;
    let runtime = fixture
        .state
        .open_postgres_repository_runtime("settlement-http")?;
    let pool = runtime.pool();
    let mut bills = Vec::new();
    for (name, currency, kind, amount) in [
        ("settlement-out", "CNY", "expense", 10000_i64),
        ("settlement-in", "USD", "income", 1386),
        ("separate-fee", "CNY", "expense", 50),
    ] {
        let account:i64=sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,currency) VALUES($1,$2,'cash',$3) RETURNING id").bind(fixture.user_id).bind(name).bind(currency).fetch_one(pool).await?;
        let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id) VALUES($1,'2026-10-04 12:00:00+08',$2,$3,$3,$4,$4) RETURNING id").bind(fixture.user_id).bind(amount).bind(kind).bind(account).fetch_one(pool).await?;
        bills.push(bill);
    }
    let headers = trusted_headers_for_user(fixture.user_id);
    let (_, context) = response_value(
        transfer_allocation_context_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Path(bills[0]),
        )
        .await,
    )
    .await;
    let pick = |id| {
        let leg = context["data"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["billId"] == id)
            .unwrap();
        json!({"billId":leg["billId"],"accountId":leg["accountId"],"role":leg["role"],"amountMinorUnits":leg["capacityMinorUnits"],"expectedBillVersion":leg["billVersion"],"expectedAccountVersion":leg["accountVersion"]})
    };
    let mut payload = json!({"operationId":"http-settlement","members":[pick(bills[0]),pick(bills[1])],"settlement":{"evidence":{"includedFeeMinorUnits":100,"feeSource":"bank fee statement"},"externalFees":[pick(bills[2])]}});
    assert_eq!(
        accept_transfer_allocation_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Some(Json(payload.clone()))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST,
        "missing FX is an input error, not permission to infer a rate"
    );
    payload["settlement"]["evidence"]["fx"] =
        json!({"rate":"0.14","source":"bank FX statement","effectiveDate":"2026-10-04"});
    let (status, accepted) = response_value(
        accept_transfer_allocation_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Some(Json(payload)),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    assert_eq!(
        accepted["data"]["group"]["settlement"]["targetAmountMinorUnits"],
        1386
    );
    assert_eq!(
        accepted["data"]["group"]["settlement"]["totalPaidByCurrency"]["CNY"],
        10050
    );
    let group = accepted["data"]["group"]["groupId"].as_i64().unwrap();
    let incoming_account = pick(bills[1])["accountId"].as_i64().unwrap();
    let destination:i64 = sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,currency) VALUES($1,'onward USD','cash','USD') RETURNING id")
        .bind(fixture.user_id).fetch_one(pool).await?;
    let onward:i64 = sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id,target_account_id) VALUES($1,'2026-10-04 13:00:00+08',1000,'expense','transfer',$2,$2,$3) RETURNING id")
        .bind(fixture.user_id).bind(incoming_account).bind(destination).fetch_one(pool).await?;
    let mut hops = Vec::new();
    for bill in [bills[2],onward] {
        let (status, context) = response_value(transfer_path_context_handler(State(fixture.state.clone()),headers.clone(),Path(bill)).await).await;
        assert_eq!(status,StatusCode::OK);
        hops.push(context["data"]["options"][0].clone());
    }
    let path_request = json!({"operationId":"settlement-http-path","hops":hops});
    let mut stale = path_request.clone();
    stale["hops"][0]["expectedEvidence"]["settlement"]["fx"]["rate"] = json!("0.3");
    let (status, conflict) = response_value(accept_transfer_path_handler(State(fixture.state.clone()),headers.clone(),Some(Json(stale))).await).await;
    assert_eq!(status,StatusCode::CONFLICT);
    assert_eq!(conflict["code"],"TRANSFER_PATH_STATE_CONFLICT");
    let (status,path) = response_value(accept_transfer_path_handler(State(fixture.state.clone()),headers.clone(),Some(Json(path_request))).await).await;
    assert_eq!(status,StatusCode::OK,"{path}");
    let projection = &path["data"]["group"]["projection"];
    assert!(projection["currency"].is_null());
    assert!(projection["rootAmountMinorUnits"].is_null());
    assert_eq!(projection["hops"][0]["settlement"]["fx"]["rate"],"0.14");
    assert_eq!(projection["hops"][0]["fees"][0]["amountMinorUnits"],50);
    let remaining = projection["accounts"].as_array().unwrap().iter().find(|a|a["accountId"]==incoming_account).unwrap();
    assert_eq!(remaining["currency"],"USD");
    assert_eq!(remaining["unlinkedMinorUnits"],386);
    assert_eq!(
        revoke_transfer_allocation_handler(
            State(fixture.state.clone()),
            headers.clone(),
            Path(group),
            Some(Json(json!({"expectedGroupVersion":2})))
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        revoke_transfer_allocation_handler(
            State(fixture.state.clone()),
            headers,
            Path(group),
            Some(Json(json!({"expectedGroupVersion":1})))
        )
        .await
        .status(),
        StatusCode::OK
    );
    cleanup_row_version_conflict_fixture(&fixture).await?;
    Ok(())
}
