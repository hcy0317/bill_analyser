#[tokio::test(flavor = "multi_thread")]
async fn folded_transfer_source_response_preserves_minor_units_and_owner_scope() -> Result<(),Box<dyn std::error::Error>> {
    let fixture=row_version_conflict_fixture("learning").await?;
    let runtime=fixture.state.open_postgres_repository_runtime("folded-transfer-source-http")?;
    let evidence=json!({"schema_version":1,"source_state":"captured","sources":[{"role":"outgoing","amount_cents":-12345,"currency":"CNY","description":"原始来源"}]});
    let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,standard_payload) VALUES($1,now(),12345,'expense','transfer',jsonb_build_object('transfer_source_evidence',$2::jsonb)) RETURNING id")
        .bind(fixture.user_id).bind(&evidence).fetch_one(runtime.pool()).await?;
    let (status,body)=response_value(matching_bill_candidates_response(&fixture.state,&trusted_headers_for_user(fixture.user_id),bill).await).await;
    assert_eq!(status,StatusCode::OK);
    assert_eq!(body["data"]["sourceEvidence"],evidence);
    assert_eq!(body["data"]["linkedPair"],Value::Null);
    let response=matching_bill_candidates_response(&fixture.state,&trusted_headers_for_user(fixture.user_id+1_000_000),bill).await;
    assert_eq!(response.status(),StatusCode::NOT_FOUND);
    cleanup_row_version_conflict_fixture(&fixture).await?;
    Ok(())
}

#[tokio::test]
async fn formal_transfer_review_rejects_invalid_input_before_runtime_access() {
    let state=matching_test_state(); let headers=trusted_headers();
    for (payload,status) in [(None,StatusCode::PRECONDITION_REQUIRED),(Some(json!([])),StatusCode::BAD_REQUEST),(Some(json!({"expectedPairVersion":0})),StatusCode::BAD_REQUEST),(Some(json!({"expectedPairVersion":"1"})),StatusCode::BAD_REQUEST),(Some(json!({"expectedPairVersion":1,"expectedGroupVersion":0})),StatusCode::BAD_REQUEST)] {
        assert_eq!(delete_manual_pair_handler(State(state.clone()),headers.clone(),Path(1),payload.map(Json)).await.status(),status);
    }
    let response=clear_matching_candidate_handler(State(state.clone()),headers.clone(),Path("bill:42:transfer:43".into()),None).await;
    assert!(response.status().is_server_error());
    for response in [
        matching_pairs_handler(State(state.clone()),HeaderMap::new()).await,
        create_manual_pair_handler(State(state.clone()),HeaderMap::new(),None).await,
        delete_manual_pair_handler(State(state.clone()),HeaderMap::new(),Path(1),None).await,
    ] { assert_eq!(response.status(),StatusCode::UNAUTHORIZED); }
    assert_eq!(create_manual_pair_handler(State(state.clone()),headers.clone(),Some(Json(json!([])))).await.status(),StatusCode::BAD_REQUEST);
    for response in [
        matching_pairs_handler(State(state.clone()),headers.clone()).await,
        create_manual_pair_handler(State(state.clone()),headers.clone(),Some(Json(json!({"billId":42,"candidateBillId":43,"pairType":"transfer"})))).await,
        delete_manual_pair_handler(State(state.clone()),headers.clone(),Path(1),Some(Json(json!({"expectedPairVersion":1,"expectedGroupVersion":1})))).await,
        matching_candidate_action_response(&state,&headers,"bill:42:transfer:43".into(),"accept",Some(Json(json!({"expectedTransferState":{"billVersion":1,"candidateBillVersion":1,"accountVersion":1,"candidateAccountVersion":1}})))).await,
    ] { assert!(response.status().is_server_error()); }
    for (action,payload) in [("clear",json!([])),("clear",json!({"expectedSuppressionId":0})),("clear",json!({"expectedTransferState":{"billVersion":0,"candidateBillVersion":1,"accountVersion":1,"candidateAccountVersion":1}})),("accept",json!([])),("accept",json!({"expectedTransferState":{}})),
        ("accept",json!({"expectedTransferState":{"billVersion":0,"candidateBillVersion":1,"accountVersion":1,"candidateAccountVersion":1}}))] {
        let (status,_)=response_value(matching_candidate_action_response(&state,&headers,"bill:42:transfer:43".into(),action,Some(Json(payload))).await).await;
        assert_eq!(status,StatusCode::BAD_REQUEST);
    }
    let (status,_)=response_value(matching_candidate_action_response(&state,&HeaderMap::new(),"bill:42:transfer:43".into(),"accept",None).await).await;
    assert_eq!(status,StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor="multi_thread")]
async fn formal_transfer_handlers_apply_review_and_return_typed_conflicts() -> Result<(),Box<dyn std::error::Error>> {
    let fixture=row_version_conflict_fixture("learning").await?;
    let runtime=fixture.state.open_postgres_repository_runtime("formal-transfer-http")?;
    let pool=runtime.pool();
    let mut bills=Vec::new();
    for (name,direction) in [("out","expense"),("in","income")] {
        let account:i64=sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,currency) VALUES($1,$2,'cash','CNY') RETURNING id")
            .bind(fixture.user_id).bind(name).fetch_one(pool).await?;
        let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id) VALUES($1,'2026-10-04 12:00:00+08',12345,$2,$2,$3,$3) RETURNING id")
            .bind(fixture.user_id).bind(direction).bind(account).fetch_one(pool).await?;
        bills.push(bill);
    }
    let headers=trusted_headers_for_user(fixture.user_id);
    let (status,read)=response_value(matching_bill_candidates_response(&fixture.state,&headers,bills[0]).await).await;
    assert_eq!(status,StatusCode::OK);
    let candidate=&read["data"]["candidates"][0];
    let id=candidate["candidateId"].as_str().unwrap().to_string();
    let payload=json!({"expectedTransferState":candidate["expectedTransferState"]});
    let (status,manual)=response_value(create_manual_pair_handler(State(fixture.state.clone()),headers.clone(),Some(Json(json!({"billId":bills[0],"candidateBillId":bills[1],"pairType":"transfer"})))).await).await;
    assert_eq!(status,StatusCode::OK,"{manual}");
    let manual_id=manual["data"]["pair"]["id"].as_i64().unwrap();
    let (status,listed)=response_value(matching_pairs_handler(State(fixture.state.clone()),headers.clone()).await).await;
    assert_eq!(status,StatusCode::OK); assert_eq!(listed["data"]["pairs"].as_array().unwrap().len(),1);
    assert_eq!(create_manual_pair_handler(State(fixture.state.clone()),headers.clone(),Some(Json(json!({"billId":bills[0],"candidateBillId":bills[1],"pairType":"transfer"})))).await.status(),StatusCode::CONFLICT);
    let clear_payload=json!({"expectedPairVersion":manual["data"]["pair"]["version"],"expectedGroupVersion":manual["data"]["pair"]["relation"]["groupVersion"]});
    let (status,missing)=response_value(delete_manual_pair_handler(State(fixture.state.clone()),headers.clone(),Path(manual_id),Some(Json(json!({"expectedPairVersion":1})))).await).await;
    assert_eq!(status,StatusCode::PRECONDITION_REQUIRED); assert_eq!(missing["code"],"MATCHING_GROUP_VERSION_REQUIRED");
    let (status,stale)=response_value(delete_manual_pair_handler(State(fixture.state.clone()),headers.clone(),Path(manual_id),Some(Json(json!({"expectedPairVersion":9,"expectedGroupVersion":1})))).await).await;
    assert_eq!(status,StatusCode::CONFLICT); assert_eq!(stale["code"],"MATCHING_PAIR_STATE_CONFLICT");
    assert_eq!(delete_manual_pair_handler(State(fixture.state.clone()),headers.clone(),Path(manual_id),Some(Json(clear_payload.clone()))).await.status(),StatusCode::OK);
    assert_eq!(delete_manual_pair_handler(State(fixture.state.clone()),headers.clone(),Path(manual_id),Some(Json(clear_payload))).await.status(),StatusCode::OK);
    let trigger=format!("formal_review_failure_{}",fixture.user_id);
    sqlx::query(&format!("CREATE FUNCTION {trigger}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic private database detail'; END $$")).execute(pool).await?;
    sqlx::query(&format!("CREATE TRIGGER {trigger} BEFORE INSERT ON matching_feedback_events FOR EACH ROW WHEN (NEW.user_id={}) EXECUTE FUNCTION {trigger}()",fixture.user_id)).execute(pool).await?;
    let (status,failed)=response_value(accept_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(payload.clone()))).await).await;
    assert_eq!(status,StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(failed["error"],"Transfer review failed");
    assert!(!failed.to_string().contains("synthetic private"));
    sqlx::query(&format!("DROP TRIGGER {trigger} ON matching_feedback_events")).execute(pool).await?;
    sqlx::query(&format!("DROP FUNCTION {trigger}()")).execute(pool).await?;
    let (status,accepted)=response_value(accept_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(payload.clone()))).await).await;
    assert_eq!(status,StatusCode::OK,"{accepted}");
    let pair=accepted["data"]["pair"]["id"].as_i64().unwrap();
    let (status,conflict)=response_value(reject_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(payload.clone()))).await).await;
    assert_eq!(status,StatusCode::CONFLICT);
    assert_eq!(conflict["code"],"TRANSFER_CANDIDATE_STATE_CONFLICT");
    let user=bill_analyser_core::UserId::new(fixture.user_id as u64).unwrap();
    let expected_pair=bill_analyser_db::matching::MatchingPairExpectedState {pair_version:accepted["data"]["pair"]["version"].as_i64().unwrap(),group_version:accepted["data"]["pair"]["relation"]["groupVersion"].as_i64()};
    bill_analyser_db::delete_postgres_manual_matching_pair(pool,user,pair,Some(&expected_pair)).await?;
    let (status,_)=response_value(reject_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(payload.clone()))).await).await;
    assert_eq!(status,StatusCode::OK);
    let (status,after_reject)=response_value(matching_bill_candidates_response(&fixture.state,&headers,bills[0]).await).await;
    assert_eq!(status,StatusCode::OK);
    assert!(after_reject["data"]["candidates"].as_array().unwrap().is_empty());
    assert_eq!(after_reject["data"]["suppressedCandidates"].as_array().unwrap().len(),1);
    assert_eq!(after_reject["data"]["suppressedCandidates"][0]["candidateId"],id);
    assert_eq!(after_reject["data"]["suppressedCandidates"][0]["suppressed"],true);
    let first_suppression_id=after_reject["data"]["suppressedCandidates"][0]["suppressionId"].as_i64().unwrap();
    let clear_req=json!({"expectedTransferState":payload["expectedTransferState"],"expectedSuppressionId":first_suppression_id});
    let (status,cleared)=response_value(clear_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(clear_req.clone()))).await).await;
    assert_eq!(status,StatusCode::OK,"{cleared}");
    assert_eq!(cleared["data"]["cleared"],true);
    assert_eq!(cleared["data"]["suppressed"],false);
    assert_eq!(cleared["data"]["replayed"],false);
    let (status,cleared_replay)=response_value(clear_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(clear_req.clone()))).await).await;
    assert_eq!(status,StatusCode::OK,"{cleared_replay}");
    assert_eq!(cleared_replay["data"]["replayed"],true);
    let (status,after_clear)=response_value(matching_bill_candidates_response(&fixture.state,&headers,bills[0]).await).await;
    assert_eq!(status,StatusCode::OK);
    assert_eq!(after_clear["data"]["candidates"].as_array().unwrap().len(),1);
    assert!(after_clear["data"]["suppressedCandidates"].as_array().unwrap().is_empty());
    let (status,_)=response_value(reject_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(payload.clone()))).await).await;
    assert_eq!(status,StatusCode::OK);
    let (status,stale_sup)=response_value(clear_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(clear_req))).await).await;
    assert_eq!(status,StatusCode::CONFLICT,"old suppressionId retry must not delete a newer rejection: {stale_sup}");
    assert_eq!(stale_sup["code"],"TRANSFER_CANDIDATE_STATE_CONFLICT");
    sqlx::query("UPDATE bills SET version=version+1 WHERE id=$1").bind(bills[0]).execute(pool).await?;
    let (status,clear_conflict)=response_value(clear_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id.clone()),Some(Json(payload.clone()))).await).await;
    assert_eq!(status,StatusCode::CONFLICT);
    assert_eq!(clear_conflict["code"],"TRANSFER_CANDIDATE_STATE_CONFLICT");
    let (status,body)=response_value(accept_matching_candidate_handler(State(fixture.state.clone()),headers.clone(),Path(id),Some(Json(payload.clone()))).await).await;
    assert_eq!(status,StatusCode::CONFLICT);
    assert_eq!(body["code"],"TRANSFER_CANDIDATE_STATE_CONFLICT");
    let (status,_)=response_value(matching_candidate_action_response(&fixture.state,&headers,format!("bill:{}:transfer:{}",bills[0],i64::MAX),"accept",Some(Json(payload))).await).await;
    assert_eq!(status,StatusCode::NOT_FOUND);
    cleanup_row_version_conflict_fixture(&fixture).await?;
    Ok(())
}
