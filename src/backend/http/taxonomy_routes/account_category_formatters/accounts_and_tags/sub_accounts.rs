// Interpret the optional child collection; the repository owns membership checks and writes.
fn frontend_sub_account_edits(parent: &Map<String, Value>) -> Result<Vec<SubAccountEdit>, String> {
    let Some(children) = parent.get("subAccounts") else {
        return Ok(Vec::new());
    };
    let children = children
        .as_array()
        .ok_or_else(|| "subAccounts must be an array".to_string())?;
    children
        .iter()
        .map(|child| {
            let object = child
                .as_object()
                .ok_or_else(|| "Sub-account must be an object".to_string())?;
            if object.contains_key("subAccounts")
                || object.contains_key("parentId")
                || object.contains_key("parent_id")
            {
                return Err(
                    "A sub-account cannot set its parent or contain sub-accounts".to_string(),
                );
            }
            let id = optional_account_field(object, &["id"], |value| {
                value_as_i64(value).filter(|id| *id >= 0)
            })?
            .unwrap_or(0);
            if optional_account_field(object, &["type"], value_as_i64)?
                .is_some_and(|kind| kind != 1)
            {
                return Err("Sub-account type must be a single account".to_string());
            }
            if id != 0 {
                return Ok(SubAccountEdit::Update {
                    id,
                    patch: frontend_account_profile_patch(object)?,
                });
            }
            let mut payload = frontend_account_to_backend(child)?;
            payload.insert("type".to_owned(), json!(1));
            Ok(SubAccountEdit::Create(Value::Object(payload)))
        })
        .collect()
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：读取账户详情并附带子账户数组，保证编辑页拿到完整父子账户结构。
async fn load_postgres_account_with_sub_accounts(
    pool: &bill_analyser_db::PostgresPool,
    account_id: i64,
    user_id: i64,
) -> bill_analyser_db::DbResult<Option<AccountRecord>> {
    let Some(mut account) = get_postgres_account_by_id(pool, account_id, user_id).await? else {
        return Ok(None);
    };
    let sub_accounts = get_postgres_sub_accounts(pool, account_id, user_id).await?;
    if !sub_accounts.is_empty() {
        account.insert(
            "subAccounts".to_string(),
            Value::Array(sub_accounts.into_iter().map(Value::Object).collect()),
        );
    }
    Ok(Some(account))
}
