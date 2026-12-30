use bill_analyser_core::{
    build_import_learning_vector_recall_queries, build_weaviate_batch_upsert_payload,
    build_weaviate_collection_names, build_weaviate_delete_path, build_weaviate_derived_object,
    build_weaviate_graphql_query, build_weaviate_required_metadata, build_weaviate_schema_classes,
    derive_weaviate_feature_vector, deterministic_weaviate_object_id,
    validate_weaviate_collection_prefix, WeaviateDerivedClass, WeaviateFilterValue,
    WeaviateMetadataFilter, FEATURE_SCHEMA_VERSION, WEAVIATE_DEFAULT_COLLECTION_PREFIX,
    WEAVIATE_DEFAULT_VECTOR_DIMENSIONS, WEAVIATE_RULE_STATE_POSTGRES_AUTHORITATIVE,
};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn weaviate_collection_names_are_prefixed_and_validated() {
    assert!(validate_weaviate_collection_prefix(
        WEAVIATE_DEFAULT_COLLECTION_PREFIX
    ));
    assert!(validate_weaviate_collection_prefix("BillDev_01"));
    assert!(!validate_weaviate_collection_prefix(""));
    assert!(!validate_weaviate_collection_prefix("1Bill"));
    assert!(!validate_weaviate_collection_prefix("Bill-Dev"));

    let names = build_weaviate_collection_names("BillDev").expect("valid names");
    assert_eq!(
        names.name_for(WeaviateDerivedClass::ImportLearningSample),
        "BillDevImportLearningSample"
    );
    assert_eq!(
        names.name_for(WeaviateDerivedClass::CounterpartyFeature),
        "BillDevCounterpartyFeature"
    );
    assert!(build_weaviate_collection_names("bad-prefix").is_none());
}

#[test]
fn schema_classes_use_self_provided_vectors_and_required_metadata() {
    let classes = build_weaviate_schema_classes("BillDev").expect("schema");
    assert_eq!(classes.len(), 4);
    let sample = classes
        .iter()
        .find(|class| class["class"] == "BillDevImportLearningSample")
        .expect("sample class");

    assert_eq!(sample["vectorizer"], "none");
    let properties = sample["properties"].as_array().expect("properties");
    let property_names = properties
        .iter()
        .filter_map(|property| property["name"].as_str())
        .collect::<Vec<_>>();

    for required in [
        "userId",
        "featureSchemaVersion",
        "postgresSourceId",
        "recommendationKey",
        "featureKey",
        "payloadJson",
    ] {
        assert!(
            property_names.contains(&required),
            "schema should include {required}"
        );
    }
}

#[test]
fn object_id_and_feature_vectors_are_deterministic_and_schema_scoped() {
    let id = deterministic_weaviate_object_id("BillDevCounterpartyFeature", "feature:42");
    assert_eq!(id.len(), 36);
    assert_eq!(&id[14..15], "5");
    assert_eq!(
        id,
        deterministic_weaviate_object_id("BillDevCounterpartyFeature", "feature:42")
    );
    assert_ne!(
        id,
        deterministic_weaviate_object_id("BillDevDescriptionFeature", "feature:42")
    );

    let payload = json!({
        "counterparty": "coffee shop",
        "payment_method": "card",
    });
    let vector = derive_weaviate_feature_vector(&payload, WEAVIATE_DEFAULT_VECTOR_DIMENSIONS);
    assert_eq!(vector.len(), WEAVIATE_DEFAULT_VECTOR_DIMENSIONS);
    assert_eq!(
        vector,
        derive_weaviate_feature_vector(&payload, WEAVIATE_DEFAULT_VECTOR_DIMENSIONS)
    );
    assert!(vector.iter().all(|value| (-1.0..=1.0).contains(value)));
}

#[test]
fn batch_delete_and_graphql_payloads_preserve_user_metadata_filters() {
    let mut properties = build_weaviate_required_metadata(42, "feature:42");
    properties.insert("recommendationKey".to_string(), json!("rk-42"));
    properties.insert("featureKey".to_string(), json!("counterparty"));
    properties.insert("ruleState".to_string(), json!("green"));
    properties.insert(
        "payloadJson".to_string(),
        json!("{\"counterparty\":\"coffee\"}"),
    );

    let object = build_weaviate_derived_object(
        "BillDevCounterpartyFeature",
        "feature:42",
        properties,
        vec![0.1, -0.2, 0.3],
    );
    let batch = build_weaviate_batch_upsert_payload(std::slice::from_ref(&object));

    assert_eq!(batch["objects"][0]["class"], "BillDevCounterpartyFeature");
    assert_eq!(batch["objects"][0]["properties"]["userId"], 42);
    assert_eq!(
        batch["objects"][0]["properties"]["featureSchemaVersion"],
        FEATURE_SCHEMA_VERSION
    );
    assert_eq!(
        build_weaviate_delete_path(&object.class, &object.id),
        format!("/v1/objects/{}/{}", object.class, object.id)
    );

    let query = build_weaviate_graphql_query(
        "BillDevCounterpartyFeature",
        &[0.1, -0.2, 0.3],
        7,
        &[
            WeaviateMetadataFilter {
                path: "userId".to_string(),
                value: WeaviateFilterValue::Int(42),
            },
            WeaviateMetadataFilter {
                path: "featureSchemaVersion".to_string(),
                value: WeaviateFilterValue::Text(FEATURE_SCHEMA_VERSION.to_string()),
            },
            WeaviateMetadataFilter {
                path: "ruleState".to_string(),
                value: WeaviateFilterValue::Text(
                    WEAVIATE_RULE_STATE_POSTGRES_AUTHORITATIVE.to_string(),
                ),
            },
            WeaviateMetadataFilter {
                path: "transactionType".to_string(),
                value: WeaviateFilterValue::Text("transfer".to_string()),
            },
        ],
    );
    let query_text = query["query"].as_str().expect("query text");
    assert!(query_text.contains("nearVector"));
    assert!(query_text.contains("limit: 7"));
    assert!(query_text.contains("operator: And"));
    assert!(query_text.contains("path: [\"userId\"]"));
    assert!(query_text.contains("path: [\"featureSchemaVersion\"]"));
    assert!(query_text.contains("path: [\"ruleState\"]"));
    assert!(query_text.contains("path: [\"transactionType\"]"));
    assert!(query_text.contains("valueInt: 42"));
    assert!(query_text.contains("valueText: \"transfer\""));
    assert!(query_text.contains("_additional { id distance }"));
    assert!(query_text.contains("transactionType categoryId sourceAccountId destinationAccountId"));
}

#[test]
fn import_learning_recall_queries_pin_schema_user_type_and_rule_state() {
    let features = BTreeMap::from([
        ("parser_id".to_string(), "cmb".to_string()),
        ("counterparty".to_string(), "coffee".to_string()),
        ("description".to_string(), "latte".to_string()),
    ]);

    let queries = build_import_learning_vector_recall_queries("BillDev", 42, &features, "支出", 50);

    assert_eq!(queries.len(), 3);
    assert!(queries.iter().all(|query| query.limit <= 20));
    assert!(queries
        .iter()
        .any(|query| query.class_name == "BillDevCounterpartyFeature"));
    assert!(queries
        .iter()
        .any(|query| query.class_name == "BillDevDescriptionFeature"));
    assert!(queries
        .iter()
        .any(|query| query.class_name == "BillDevImportLearningSample"));
    for query in &queries {
        let filter_text = serde_json::to_string(&query.filters).expect("filters");
        assert!(filter_text.contains("userId"));
        assert!(filter_text.contains("featureSchemaVersion"));
        assert!(filter_text.contains("transactionType"));
        assert!(filter_text.contains("expense"));
        assert!(filter_text.contains(WEAVIATE_RULE_STATE_POSTGRES_AUTHORITATIVE));
        assert_eq!(
            query.feature_payload["feature_schema_version"],
            FEATURE_SCHEMA_VERSION
        );
    }
}

fn cosine_similarity(left: &[f32], right: &[f32]) -> f64 {
    let dot: f64 = left
        .iter()
        .zip(right.iter())
        .map(|(a, b)| f64::from(*a) * f64::from(*b))
        .sum();
    let norm_l: f64 = left
        .iter()
        .map(|v| f64::from(*v) * f64::from(*v))
        .sum::<f64>()
        .sqrt();
    let norm_r: f64 = right
        .iter()
        .map(|v| f64::from(*v) * f64::from(*v))
        .sum::<f64>()
        .sqrt();
    if norm_l <= f64::EPSILON || norm_r <= f64::EPSILON {
        return 0.0;
    }
    dot / (norm_l * norm_r)
}

#[test]
fn feature_vectors_align_indexed_and_recalled_shapes_and_preserve_semantic_similarity() {
    let flat_indexed = json!({
        "parser_id": "alipay",
        "counterparty": "星巴克咖啡",
        "description": "大杯冰拿铁",
        "payment_method": "招商信用卡"
    });
    let wrapped_recall = json!({
        "feature_schema_version": FEATURE_SCHEMA_VERSION,
        "feature_key": "composite",
        "transaction_type": "expense",
        "features": flat_indexed.clone()
    });
    let v_indexed =
        derive_weaviate_feature_vector(&flat_indexed, WEAVIATE_DEFAULT_VECTOR_DIMENSIONS);
    let v_recall =
        derive_weaviate_feature_vector(&wrapped_recall, WEAVIATE_DEFAULT_VECTOR_DIMENSIONS);
    assert_eq!(v_indexed, v_recall);
    assert!(cosine_similarity(&v_indexed, &v_recall) > 0.9999);

    let same_merchant_other_order = json!({
        "parser_id": "alipay",
        "counterparty": "星巴克咖啡",
        "description": "中杯美式咖啡",
        "payment_method": "招商信用卡"
    });
    let unrelated = json!({
        "parser_id": "wechat",
        "counterparty": "中国石化加油站",
        "description": "95号汽油充值",
        "payment_method": "工商借记卡"
    });
    let v_similar = derive_weaviate_feature_vector(
        &same_merchant_other_order,
        WEAVIATE_DEFAULT_VECTOR_DIMENSIONS,
    );
    let v_unrelated =
        derive_weaviate_feature_vector(&unrelated, WEAVIATE_DEFAULT_VECTOR_DIMENSIONS);
    let sim_same = cosine_similarity(&v_indexed, &v_similar);
    let sim_diff = cosine_similarity(&v_indexed, &v_unrelated);
    assert!(
        sim_same >= 0.72,
        "same merchant cosine should be high: {sim_same}"
    );
    assert!(
        sim_same > sim_diff + 0.30,
        "same={sim_same}, diff={sim_diff}"
    );

    // Focused counterparty query and scalar/empty fallbacks stay unit-bounded and deterministic.
    let focused = derive_weaviate_feature_vector(
        &json!({
            "feature_key": "counterparty",
            "features": {"counterparty": "星巴克咖啡", "description": "拿铁"}
        }),
        WEAVIATE_DEFAULT_VECTOR_DIMENSIONS,
    );
    assert!(focused.iter().all(|v| (-1.0..=1.0).contains(v)));
    let scalar_vec = derive_weaviate_feature_vector(&json!("单值咖啡"), 8);
    let empty_vec = derive_weaviate_feature_vector(&json!({}), 8);
    assert_eq!(scalar_vec.len(), 8);
    assert_eq!(empty_vec.len(), 8);
    assert!(empty_vec.iter().any(|v| v.abs() > 0.0));
}
