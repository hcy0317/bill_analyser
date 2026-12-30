//! Same-ledger identity and application write fencing. This is not leader election.
//! Physical old-primary fencing remains a prerequisite to promotion.
use crate::{DbError, DbResult, PostgresPool};
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterState {
    pub ledger_id: String,
    pub managed: bool,
    pub active_node_id: Option<String>,
    pub epoch: i64,
    pub in_recovery: bool,
    pub read_only: bool,
}
pub async fn read_cluster_state(pool: &PostgresPool) -> DbResult<ClusterState> {
    let row:(String,bool,Option<String>,i64,bool,bool)=sqlx::query_as("SELECT ledger_id::text,managed,active_node_id,epoch,pg_is_in_recovery(),current_setting('transaction_read_only')::boolean FROM runtime_cluster_control WHERE singleton=1").fetch_one(pool).await?;
    Ok(ClusterState {
        ledger_id: row.0,
        managed: row.1,
        active_node_id: row.2,
        epoch: row.3,
        in_recovery: row.4,
        read_only: row.5,
    })
}
pub fn cluster_node_writable(state: &ClusterState, node: Option<&str>) -> bool {
    !state.in_recovery
        && !state.read_only
        && if state.managed {
            node.is_some() && state.active_node_id.as_deref() == node
        } else {
            node.is_none()
        }
}
pub async fn activate_cluster_node(
    pool: &PostgresPool,
    node: &str,
    expected_epoch: i64,
    old_primary_fenced: bool,
) -> DbResult<ClusterState> {
    if !old_primary_fenced || !valid_node_id(node) {
        return Err(DbError::InvalidOperation(
            "explicit old-primary fencing acknowledgement and valid node identity required".into(),
        ));
    }
    change_cluster_node(pool, Some(node), expected_epoch).await
}
pub async fn fence_cluster_node(
    pool: &PostgresPool,
    expected_epoch: i64,
) -> DbResult<ClusterState> {
    change_cluster_node(pool, None, expected_epoch).await
}
pub fn valid_node_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}
async fn change_cluster_node(
    pool: &PostgresPool,
    node: Option<&str>,
    expected_epoch: i64,
) -> DbResult<ClusterState> {
    let mut tx = pool.begin().await?;
    let changed:Option<String>=sqlx::query_scalar("UPDATE runtime_cluster_control SET managed=true,active_node_id=$1,epoch=epoch+1,updated_at=now() WHERE singleton=1 AND epoch=$2 AND NOT pg_is_in_recovery() RETURNING ledger_id::text").bind(node).bind(expected_epoch).fetch_optional(&mut *tx).await?;
    let ledger_id = changed.ok_or_else(|| {
        DbError::InvalidOperation("cluster epoch changed or database is in recovery".into())
    })?;
    sqlx::query("INSERT INTO business_audit_events(entity_type,entity_id,action,actor,after_payload) VALUES('cluster',$1,'write_fence_changed','operator',$2)").bind(&ledger_id).bind(json!({"activeNodeId":node,"epoch":expected_epoch+1})).execute(&mut *tx).await?;
    let state = ClusterState {
        ledger_id,
        managed: true,
        active_node_id: node.map(str::to_string),
        epoch: expected_epoch + 1,
        in_recovery: false,
        read_only: false,
    };
    tx.commit().await?;
    Ok(state)
}

pub struct WriteOperationDraft<'a> {
    pub user_id: i64,
    pub key: &'a str,
    pub fingerprint: &'a str,
    pub method: &'a str,
    pub path: &'a str,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteOperation {
    pub method: String,
    pub path: String,
    pub status_code: Option<i32>,
    pub response: Option<Value>,
    pub reviewed: bool,
}
type WriteOperationRow = (String, String, Option<i32>, Option<Value>, bool);
type WriteOperationFullRow = (String, String, String, Option<i32>, Option<Value>, bool);
pub enum OperationAdmission {
    Fresh,
    Existing(WriteOperation),
}

pub async fn begin_write_operation(
    pool: &PostgresPool,
    draft: &WriteOperationDraft<'_>,
) -> DbResult<OperationAdmission> {
    let mut tx = pool.begin().await?;
    // Serialize only admission, never hold this lock while the business handler runs.
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(draft.user_id)
        .fetch_one(&mut *tx)
        .await?;
    // Pending outcomes must never expire into a new attempt.
    sqlx::query("DELETE FROM http_write_operations WHERE user_id=$1 AND completed_at<now()-interval '30 days'").bind(draft.user_id).execute(&mut *tx).await?;
    let pending:i64=sqlx::query_scalar("SELECT count(*) FROM http_write_operations WHERE user_id=$1 AND status_code IS NULL AND reviewed_at IS NULL").bind(draft.user_id).fetch_one(&mut *tx).await?;
    if pending >= 10000 {
        return Err(DbError::InvalidOperation(
            "too many unresolved write operations".into(),
        ));
    }
    let inserted=sqlx::query("INSERT INTO http_write_operations(user_id,operation_key,fingerprint,method,path) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING")
        .bind(draft.user_id).bind(draft.key).bind(draft.fingerprint).bind(draft.method).bind(draft.path).execute(&mut *tx).await?.rows_affected()==1;
    if inserted {
        tx.commit().await?;
        return Ok(OperationAdmission::Fresh);
    }
    let (fingerprint, method, path, status_code, response, reviewed): WriteOperationFullRow =
        sqlx::query_as(
        "SELECT fingerprint,method,path,status_code,response,reviewed_at IS NOT NULL FROM http_write_operations WHERE user_id=$1 AND operation_key=$2",
    )
    .bind(draft.user_id)
    .bind(draft.key)
    .fetch_one(&mut *tx)
    .await?;
    if fingerprint != draft.fingerprint {
        return Err(DbError::InvalidOperation(
            "operation key payload conflict".into(),
        ));
    }
    tx.commit().await?;
    Ok(OperationAdmission::Existing(WriteOperation {
        method,
        path,
        status_code,
        response,
        reviewed,
    }))
}
pub async fn complete_write_operation(
    pool: &PostgresPool,
    user: i64,
    key: &str,
    status: i32,
    response: Option<&Value>,
) -> DbResult<()> {
    let changed=sqlx::query("UPDATE http_write_operations SET status_code=$1,response=$2,completed_at=now() WHERE user_id=$3 AND operation_key=$4 AND status_code IS NULL").bind(status).bind(response).bind(user).bind(key).execute(pool).await?.rows_affected()==1;
    if !changed {
        return Err(DbError::InvalidOperation(
            "write operation is not pending".into(),
        ));
    }
    Ok(())
}
pub async fn read_write_operation(
    pool: &PostgresPool,
    user: i64,
    key: &str,
) -> DbResult<Option<WriteOperation>> {
    let row: Option<WriteOperationRow> = sqlx::query_as(
        "SELECT method,path,status_code,response,reviewed_at IS NOT NULL FROM http_write_operations WHERE user_id=$1 AND operation_key=$2",
    )
    .bind(user)
    .bind(key)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(
        |(method, path, status_code, response, reviewed)| WriteOperation {
            method,
            path,
            status_code,
            response,
            reviewed,
        },
    ))
}

pub async fn pending_write_operations(pool: &PostgresPool, user: i64) -> DbResult<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT operation_key FROM http_write_operations WHERE user_id=$1 AND status_code IS NULL AND reviewed_at IS NULL ORDER BY created_at LIMIT 100").bind(user).fetch_all(pool).await?)
}
pub async fn review_write_operation(pool: &PostgresPool, user: i64, key: &str) -> DbResult<bool> {
    // Review acknowledges uncertainty; it never resets a pending receipt for replay.
    let rows = sqlx::query(
        "UPDATE http_write_operations SET reviewed_at=COALESCE(reviewed_at, now()) WHERE user_id=$1 AND operation_key=$2",
    )
    .bind(user)
    .bind(key)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(rows > 0)
}
