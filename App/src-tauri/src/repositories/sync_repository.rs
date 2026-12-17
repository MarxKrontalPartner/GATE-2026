//! Field-level synchronization of offline edits with the Django `sync` action.
//!
//! Flow:
//! 1. `record_update` (called from `domain_repository::update`) writes one row
//!    per changed field into `client_sync_changes`:
//!    (table_name, column_name, row_pk) → server_value, new_value.
//!    Saving the same field again only updates `new_value`; changing it back
//!    to `server_value` removes the row.
//! 2. `take_pending` builds the request body from those rows:
//!    `[{"id": 2, "patch": [{"field", "base", "new"}]}]`.
//! 3. The app sends the body with PATCH to `SyncSpec::endpoint`.
//! 4. `apply_response` stores the answer: saved rows are written into the
//!    local table and their changes removed; conflicts are stored in
//!    `client_sync_conflicts` (and removed from the changes).
//!
//! The HTTP request itself is not made here; the app sends it with its
//! existing API helpers (auth headers, base URL).

use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel,
    QueryFilter, QueryOrder, Set,
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::entities::{
    client_record_state as state, client_sync_change_log as change_log,
    client_sync_changes as changes, client_sync_conflict_log as conflict_log,
    client_sync_conflicts as conflicts, client_sync_outbox as outbox,
};
use sea_orm::{DatabaseConnection, TransactionTrait};
use crate::services::domain_service::{self, DomainResource};

fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

fn err(e: impl ToString) -> String { e.to_string() }

type Patch = Vec<Value>;

/// Compares two values by meaning: numbers are equal when their values are
/// equal (`1` == `1.0`). JSON passed through the app's JavaScript loses the
/// difference between integers and decimals, so `==` alone is not enough.
pub fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) =>
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_value(p, q)),
        (Value::Object(x), Value::Object(y)) =>
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w))),
        _ => a == b,
    }
}

// ------------------------------------------------------------ record state

async fn get_state<C: ConnectionTrait>(c: &C, table: &str, id: i64)
    -> Result<Option<state::Model>, String> {
    state::Entity::find_by_id((table.to_string(), id.to_string()))
        .one(c).await.map_err(err)
}

/// Creates or updates the `client_record_state` row of a record.
/// `version`: new server version, `None` keeps the stored one.
async fn set_state<C: ConnectionTrait>(c: &C, table: &str, id: i64, status: &str,
    version: Option<i64>, bump_local: bool) -> Result<(), String> {
    match get_state(c, table, id).await? {
        Some(model) => {
            let local_revision = model.local_revision + i32::from(bump_local);
            let mut active = model.into_active_model();
            active.sync_status = Set(status.to_string());
            active.updated_at = Set(now());
            active.local_revision = Set(local_revision);
            if let Some(v) = version {
                active.base_server_revision = Set(Some(v.to_string()));
            }
            if status == "synced" {
                active.last_synced_at = Set(Some(now()));
            }
            active.update(c).await.map_err(err)?;
        }
        None => {
            state::ActiveModel {
                entity_table: Set(table.to_string()),
                local_pk: Set(id.to_string()),
                client_uuid: Set(Uuid::new_v4().to_string()),
                server_pk: Set(Some(id.to_string())),
                base_server_revision: Set(version.map(|v| v.to_string())),
                local_revision: Set(i32::from(bump_local)),
                sync_status: Set(status.to_string()),
                updated_at: Set(now()),
                last_synced_at: Set((status == "synced").then(now)),
                deleted_at: Set(None),
            }.insert(c).await.map_err(err)?;
        }
    }
    if status == "synced" {
        archive_resolved_conflicts(c, table, id).await?;
    }
    Ok(())
}

/// A synced record has no open work left: its resolved conflicts move from
/// client_sync_conflicts to client_sync_conflict_log.
async fn archive_resolved_conflicts<C: ConnectionTrait>(c: &C, table: &str, id: i64)
    -> Result<(), String> {
    let resolved = conflicts::Entity::find()
        .filter(conflicts::Column::EntityTable.eq(table))
        .filter(conflicts::Column::LocalPk.eq(id.to_string()))
        .filter(conflicts::Column::Status.ne("unresolved"))
        .all(c).await.map_err(err)?;
    for row in resolved {
        conflict_log::ActiveModel {
            conflict_id: Set(row.conflict_id.clone()),
            entity_table: Set(row.entity_table.clone()),
            local_pk: Set(row.local_pk.clone()),
            column_name: Set(row.column_name.clone()),
            server_value: Set(row.server_value.clone()),
            new_value: Set(row.new_value.clone()),
            server_revision: Set(row.server_revision.clone()),
            status: Set(row.status.clone()),
            created_at: Set(row.created_at.clone()),
            archived_at: Set(now()),
        }.insert(c).await.map_err(err)?;
        conflicts::Entity::delete_by_id(row.conflict_id).exec(c).await.map_err(err)?;
    }
    Ok(())
}

/// Stores the server version of a downloaded record.
pub async fn mark_synced<C: ConnectionTrait>(c: &C, table: &str, id: i64, version: Option<i64>)
    -> Result<(), String> {
    set_state(c, table, id, "synced", version, false).await
}

/// After the app saved a record directly on the server (online), the local
/// copy equals the server: its record state is `synced` with the new version.
/// The conflict table is left as it is.
pub async fn settle_after_server_write<C: ConnectionTrait>(c: &C, table: &str, id: i64,
    version: Option<i64>) -> Result<(), String> {
    set_state(c, table, id, "synced", version, false).await
}

// ----------------------------------------------------------------- changes

/// Unsent changes of one record, or of all records when `pk` is `None`.
async fn change_rows<C: ConnectionTrait>(c: &C, table: &str, pk: Option<&str>)
    -> Result<Vec<changes::Model>, String> {
    let mut query = changes::Entity::find().filter(changes::Column::TableName.eq(table));
    if let Some(pk) = pk {
        query = query.filter(changes::Column::RowPk.eq(pk));
    }
    query.order_by_asc(changes::Column::RowPk).all(c).await.map_err(err)
}

async fn find_change<C: ConnectionTrait>(c: &C, table: &str, column: &str, pk: &str)
    -> Result<Option<changes::Model>, String> {
    changes::Entity::find_by_id((table.to_string(), column.to_string(), pk.to_string()))
        .one(c).await.map_err(err)
}

async fn delete_change<C: ConnectionTrait>(c: &C, table: &str, column: &str, pk: &str)
    -> Result<(), String> {
    changes::Entity::delete_by_id((table.to_string(), column.to_string(), pk.to_string()))
        .exec(c).await.map_err(err)?;
    Ok(())
}

/// True when the record has changes that are not yet saved on the server.
pub(crate) async fn has_pending<C: ConnectionTrait>(c: &C, table: &str, pk: &str) -> Result<bool, String> {
    Ok(!change_rows(c, table, Some(pk)).await?.is_empty())
}

/// True when the server reported conflicts for the record that are still open.
async fn has_open_conflict<C: ConnectionTrait>(c: &C, table: &str, id: i64) -> Result<bool, String> {
    Ok(!open_conflicts(c, table, id).await?.is_empty())
}

/// Removes all unsent changes of a record (after an online save put the
/// current values on the server).
pub(crate) async fn clear_changes<C: ConnectionTrait>(c: &C, table: &str, id: i64) -> Result<(), String> {
    let pk = id.to_string();
    for row in change_rows(c, table, Some(&pk)).await? {
        delete_change(c, table, &row.column_name, &pk).await?;
    }
    Ok(())
}

/// True when the record has offline work the server does not have yet.
pub async fn has_unsynced<C: ConnectionTrait>(c: &C, table: &str, id: i64) -> Result<bool, String> {
    Ok(has_pending(c, table, &id.to_string()).await?
        || has_open_conflict(c, table, id).await?
        || get_state(c, table, id).await?.is_some_and(|s| matches!(s.sync_status.as_str(), "new" | "deleted" | "failed")))
}

/// True when the record was created offline and is not on the server yet.
pub(crate) async fn is_offline_create<C: ConnectionTrait>(c: &C, table: &str, id: i64)
    -> Result<bool, String> {
    Ok(get_state(c, table, id).await?.is_some_and(|s| s.sync_status == "new"))
}

/// Removes every sync trace of a record that is removed from the local database:
/// its outbox rows, record state, change rows and conflicts.
pub(crate) async fn forget_record<C: ConnectionTrait>(c: &C, table: &str, id: i64)
    -> Result<(), String> {
    let pk = id.to_string();
    outbox::Entity::delete_many()
        .filter(outbox::Column::EntityTable.eq(table))
        .filter(outbox::Column::LocalPk.eq(pk.as_str()))
        .exec(c).await.map_err(err)?;
    discard_pending(c, table, id).await?;
    state::Entity::delete_by_id((table.to_string(), pk)).exec(c).await.map_err(err)?;
    Ok(())
}

/// Drops a record's unsent field changes and its conflicts. Used before an
/// offline delete: the record is going away, so only the delete is sent and an
/// old conflict on another field cannot block it.
pub(crate) async fn discard_pending<C: ConnectionTrait>(c: &C, table: &str, id: i64)
    -> Result<(), String> {
    clear_changes(c, table, id).await?;
    conflicts::Entity::delete_many()
        .filter(conflicts::Column::EntityTable.eq(table))
        .filter(conflicts::Column::LocalPk.eq(id.to_string()))
        .exec(c).await.map_err(err)?;
    Ok(())
}

/// Why a download must not overwrite the local record, if it must not:
/// "changes" = unsent offline changes, "conflict" = the last sync reported a conflict.
pub(crate) async fn keep_local_reason<C: ConnectionTrait>(c: &C, table: &str, id: i64)
    -> Result<Option<&'static str>, String> {
    if has_open_conflict(c, table, id).await? { return Ok(Some("conflict")); }
    if has_pending(c, table, &id.to_string()).await? {
        return Ok(Some("changes"));
    }
    Ok(match get_state(c, table, id).await?.map(|s| s.sync_status).as_deref() {
        Some("conflict") => Some("conflict"),
        Some("deleted") => Some("changes"), // offline delete not sent yet
        _ => None,
    })
}

/// Builds the patch of a single local save. Only fields in `fields` are synced.
pub fn diff(fields: &[&str], before: &Value, after: &Value) -> Patch {
    fields.iter().filter_map(|field| {
        let base = before.get(*field).cloned().unwrap_or(Value::Null);
        let new = after.get(*field).cloned().unwrap_or(Value::Null);
        (!same_value(&base, &new)).then(|| json!({ "field": field, "base": base, "new": new }))
    }).collect()
}

/// Writes one changed field: insert, update `new_value`, or remove the row
/// when the field is back at its server value.
async fn upsert_change<C: ConnectionTrait>(c: &C, table: &str, pk: &str, field: &str,
    base: &Value, new: &Value) -> Result<(), String> {
    match find_change(c, table, field, pk).await? {
        Some(row) if same_value(&row.server_value, new) => delete_change(c, table, field, pk).await?,
        Some(row) => {
            let mut active = row.into_active_model();
            active.new_value = Set(new.clone());
            active.update(c).await.map_err(err)?;
        }
        None => {
            changes::ActiveModel {
                table_name: Set(table.to_string()),
                column_name: Set(field.to_string()),
                row_pk: Set(pk.to_string()),
                server_value: Set(base.clone()),
                new_value: Set(new.clone()),
            }.insert(c).await.map_err(err)?;
        }
    }
    Ok(())
}

/// Called inside the transaction of `domain_repository::update` (offline saves).
pub async fn record_update<C: ConnectionTrait>(c: &C, table: &str, id: i64, fields: &[&str],
    before: &Value, after: &Value) -> Result<(), String> {
    // A record created offline is not on the server yet: its create sends the
    // latest values, so its edits need no change rows.
    if get_state(c, table, id).await?.is_some_and(|s| s.sync_status == "new") {
        return Ok(());
    }
    let patch = diff(fields, before, after);
    let pk = id.to_string();
    for op in &patch {
        upsert_change(c, table, &pk, op["field"].as_str().unwrap_or_default(), &op["base"], &op["new"]).await?;
    }
    // Fields with an open conflict keep their old base: only the user's
    // "Serverwert als Basis übernehmen" button moves it (`resolve_conflict`).
    // The conflict row shows the latest local value.
    note_local_values(c, table, id, after).await?;
    if patch.is_empty() {
        return Ok(());
    }
    let status = open_status(c, table, id).await?;
    set_state(c, table, id, status, None, true).await
}

/// Sets both values of a change row (insert or update); removes the row when
/// the new value equals the base.
async fn set_change<C: ConnectionTrait>(c: &C, table: &str, pk: &str, field: &str,
    base: &Value, new: &Value) -> Result<(), String> {
    if same_value(base, new) {
        if find_change(c, table, field, pk).await?.is_some() {
            delete_change(c, table, field, pk).await?;
        }
        return Ok(());
    }
    match find_change(c, table, field, pk).await? {
        Some(row) => {
            let mut active = row.into_active_model();
            active.server_value = Set(base.clone());
            active.new_value = Set(new.clone());
            active.update(c).await.map_err(err)?;
        }
        None => {
            changes::ActiveModel {
                table_name: Set(table.to_string()),
                column_name: Set(field.to_string()),
                row_pk: Set(pk.to_string()),
                server_value: Set(base.clone()),
                new_value: Set(new.clone()),
            }.insert(c).await.map_err(err)?;
        }
    }
    Ok(())
}

/// Media `media_id` was deleted locally: no unsent change of `field` may set it
/// any more. When it is also gone `on_server`, the server emptied the field, so
/// that is the new base.
pub(crate) async fn forget_media_reference<C: ConnectionTrait>(c: &C, table: &str, field: &str,
    media_id: i64, on_server: bool) -> Result<(), String> {
    let media = Value::from(media_id);
    let rows = changes::Entity::find()
        .filter(changes::Column::TableName.eq(table))
        .filter(changes::Column::ColumnName.eq(field))
        .all(c).await.map_err(err)?;
    for row in rows {
        let keep = |value: &Value, drop: bool| if drop && same_value(value, &media) { Value::Null } else { value.clone() };
        let (base, new) = (keep(&row.server_value, on_server), keep(&row.new_value, true));
        if base == row.server_value && new == row.new_value { continue; }
        set_change(c, table, &row.row_pk, field, &base, &new).await?;
        let id: i64 = row.row_pk.parse().map_err(err)?;
        let status = open_status(c, table, id).await?;
        set_state(c, table, id, status, None, true).await?;
    }
    Ok(())
}

/// Status of a record known to the server, from its open conflicts and changes.
async fn open_status<C: ConnectionTrait>(c: &C, table: &str, id: i64) -> Result<&'static str, String> {
    Ok(if has_open_conflict(c, table, id).await? { "conflict" }
        else if has_pending(c, table, &id.to_string()).await? { "pending" } else { "synced" })
}

/// Open conflicts of a record, one per field.
async fn open_conflicts<C: ConnectionTrait>(c: &C, table: &str, id: i64)
    -> Result<Vec<conflicts::Model>, String> {
    conflicts::Entity::find()
        .filter(conflicts::Column::EntityTable.eq(table))
        .filter(conflicts::Column::LocalPk.eq(id.to_string()))
        .filter(conflicts::Column::Status.eq("unresolved"))
        .all(c).await.map_err(err)
}

async fn mark_conflict<C: ConnectionTrait>(c: &C, row: conflicts::Model, status: &str) -> Result<(), String> {
    let mut active = row.into_active_model();
    active.status = Set(status.to_string());
    active.update(c).await.map_err(err)?;
    Ok(())
}

/// Keeps `new_value` of the record's open conflicts equal to the saved local value.
async fn note_local_values<C: ConnectionTrait>(c: &C, table: &str, id: i64, after: &Value)
    -> Result<(), String> {
    for row in open_conflicts(c, table, id).await? {
        let new = after.get(&row.column_name).cloned().unwrap_or(Value::Null);
        if !same_value(&row.new_value, &new) {
            let mut active = row.into_active_model();
            active.new_value = Set(new);
            active.update(c).await.map_err(err)?;
        }
    }
    Ok(())
}

/// The user's conflict button: the field's change now builds on the server value
/// stored with the conflict (base = server value, new = local value). The next
/// sync then passes the server's check and saves the local value. When the local
/// value equals the server value, the change row is removed. The conflict is
/// marked `resolved_local` and the record state updated. The server version
/// reported with the conflict becomes the record's base server version (only
/// forward: an older version never replaces a newer one).
/// Returns false when the conflict is unknown or no longer open.
pub async fn resolve_conflict<C: ConnectionTrait>(c: &C, conflict_id: &str) -> Result<bool, String> {
    let Some(row) = conflicts::Entity::find_by_id(conflict_id.to_string())
        .filter(conflicts::Column::Status.eq("unresolved"))
        .one(c).await.map_err(err)? else { return Ok(false) };
    let table = row.entity_table.clone();
    let pk = row.local_pk.clone();
    let id: i64 = pk.parse().map_err(err)?;
    let resource = table.strip_prefix("bauwerksdiagnostik_").ok_or("Unsupported domain table")?;
    let spec = domain_service::resource(resource)?;
    let record = crate::repositories::domain_repository::get(c, spec, id).await?;
    let current = record.get(&row.column_name).ok_or("Conflict field not found")?;
    if !same_value(current, &row.new_value) { return Err("Local value has changed; reload conflict".into()); }
    set_change(c, &table, &pk, &row.column_name, &row.server_value, current).await?;
    let conflict_version = row.server_revision.as_deref().and_then(|v| v.parse::<i64>().ok());
    mark_conflict(c, row, "resolved_local").await?;
    let known = get_state(c, &table, id).await?
        .and_then(|s| s.base_server_revision)
        .and_then(|v| v.parse::<i64>().ok());
    let new_version = conflict_version.filter(|v| known.is_none_or(|k| *v > k));
    let status = open_status(c, &table, id).await?;
    set_state(c, &table, id, status, new_version, false).await?;
    Ok(true)
}

/// An online save put the form's values on the server: the record's open
/// conflicts are handled.
pub(crate) async fn resolve_conflicts_by_online_save<C: ConnectionTrait>(c: &C, table: &str, id: i64)
    -> Result<(), String> {
    for row in open_conflicts(c, table, id).await? {
        mark_conflict(c, row, "resolved_local").await?;
    }
    Ok(())
}
/// Resolves one stored field-level conflict without affecting
/// other conflicts or unrelated pending changes.
pub async fn resolve_conflict_checked(
    db: &DatabaseConnection,
    conflict_id: &str,
    choice: &str,
    expected: &Value,
) -> Result<(), String> {
    if !matches!(choice, "local" | "server") {
        return Err("Invalid conflict resolution choice".into());
    }

    let txn = db.begin().await.map_err(err)?;

    let conflict = conflicts::Entity::find_by_id(
        conflict_id.to_string()
    )
    .one(&txn)
    .await
    .map_err(err)?
    .ok_or("Conflict not found")?;

    if conflict.status != "unresolved" {
        return Err("Conflict has already been resolved".into());
    }

    // Compare the values actually presented to the user with the stored conflict.
    let version = json!(conflict.server_revision.as_deref().and_then(|v| v.parse::<i64>().ok()));
    if !expected.get("serverValue").is_some_and(|v| same_value(v, &conflict.server_value))
        || !expected.get("newValue").is_some_and(|v| same_value(v, &conflict.new_value))
        || !expected.get("serverVersion").is_some_and(|v| same_value(v, &version))
    {
        return Err("Conflict values have changed. Reload the conflict before resolving it.".into());
    }

    let table = conflict.entity_table.clone();
    let pk = conflict.local_pk.clone();
    let field = conflict.column_name.clone();
    let id: i64 = pk.parse().map_err(err)?;

    let sync = domain_service::sync_spec(&table)
        .ok_or("Unsupported synchronization table")?;

    if !sync.fields.contains(&field.as_str()) {
        return Err("Unsupported conflict field".into());
    }

    let resource = table
        .strip_prefix("bauwerksdiagnostik_")
        .ok_or("Unsupported domain table")?;

    let spec = domain_service::resource(resource)?;
    // Prevent an outdated conflict from overwriting newer local edits.
    let current_record = crate::repositories::domain_repository::get(&txn, spec, id).await?;
    let current_value = current_record.get(&field)
        .ok_or("Conflict field not found in local record")?;
    if !same_value(current_value, &conflict.new_value) {
        return Err("Local value has changed since the conflict was detected. Synchronize again before resolving this conflict.".into());
    }

    let selected_value = if choice == "local" {
        conflict.new_value.clone()
    } else {
        conflict.server_value.clone()
    };

    let mut payload = serde_json::Map::new();
    payload.insert(field.clone(), selected_value.clone());

    if spec.relations.iter().any(|r| r.property == field) {
        crate::repositories::domain_repository::set_links(&txn, spec, id, &payload, true).await?;
    } else {
        crate::repositories::domain_repository::apply_server_row(&txn, spec, id, &Value::Object(payload)).await?;
    }

    // Keep local: rebase the pending change against the server.
    // Keep server: remove the pending change for this field.
    set_change(
        &txn,
        &table,
        &pk,
        &field,
        &conflict.server_value,
        &selected_value,
    )
    .await?;

    let conflict_version = conflict.server_revision.as_deref().and_then(|v| v.parse::<i64>().ok());
    let known = get_state(&txn, &table, id).await?
        .and_then(|s| s.base_server_revision)
        .and_then(|v| v.parse::<i64>().ok());
    let new_version = conflict_version.filter(|v| known.is_none_or(|k| *v > k));

    let resolution_status = if choice == "local" {
        "resolved_local"
    } else {
        "resolved_server"
    };

    mark_conflict(
        &txn,
        conflict,
        resolution_status,
    )
    .await?;

    let status = if has_open_conflict(&txn, &table, id).await? {
        "conflict"
    } else if has_pending(&txn, &table, &pk).await? {
        "pending"
    } else {
        "synced"
    };

    set_state(
        &txn,
        &table,
        id,
        status,
        new_version,
        true,
    )
    .await?;

    txn.commit().await.map_err(err)?;

    Ok(())
}

/// True when `field` refers to a record that so far only exists on this device.
fn is_temporary_reference(field: &str, value: &Value) -> bool {
    (domain_service::SYNCED_REFERENCES.contains(&field) && value.as_i64().is_some_and(|id| id < 0))
        || (domain_service::SYNCED_MEDIA_ARRAYS.contains(&field) && value.as_array()
            .is_some_and(|ids| ids.iter().any(|id| id.as_i64().is_some_and(|v| v < 0))))
}

/// Remap only fields that refer to the remapped entity, never unrelated negative IDs.
pub(crate) async fn remap_pending_references<C: ConnectionTrait>(c: &C, fields: &[&str], media: bool,
    from: i64, to: i64) -> Result<(), String> {
    fn mapped(field: &str, value: &Value, fields: &[&str], media: bool, from: i64, to: i64) -> Option<Value> {
        if fields.contains(&field) && value.as_i64() == Some(from) { return Some(json!(to)); }
        if media && domain_service::SYNCED_MEDIA_ARRAYS.contains(&field) {
            if let Some(ids) = value.as_array() {
                if ids.iter().any(|id| id.as_i64() == Some(from)) {
                    let mut new: Vec<Value> = ids.iter().map(|id| if id.as_i64() == Some(from) { json!(to) } else { id.clone() }).collect();
                    new.sort_by_key(Value::as_i64); new.dedup();
                    return Some(Value::Array(new));
                }
            }
        }
        None
    }
    for row in changes::Entity::find().all(c).await.map_err(err)? {
        if let Some(value) = mapped(&row.column_name, &row.new_value, fields, media, from, to) {
            let mut active = row.into_active_model(); active.new_value = Set(value);
            active.update(c).await.map_err(err)?;
        }
    }
    for row in conflicts::Entity::find().filter(conflicts::Column::Status.eq("unresolved")).all(c).await.map_err(err)? {
        if let Some(value) = mapped(&row.column_name, &row.new_value, fields, media, from, to) {
            let mut active = row.into_active_model(); active.new_value = Set(value);
            active.update(c).await.map_err(err)?;
        }
    }
    Ok(())
}

/// Builds the request body `[{"id": 2, "patch": [{"field", "base", "new"}]}]`
/// from all unsent changes. Fields keep the order of the sync field list.
pub async fn take_pending<C: ConnectionTrait>(c: &C, table: &str) -> Result<Vec<Value>, String> {
    take_pending_for(c, table, None).await
}

/// Like `take_pending`, limited to one record when `only` is set (online save
/// of a record with unsynced edits sends just that record through /sync/).
pub async fn take_pending_for<C: ConnectionTrait>(c: &C, table: &str, only: Option<i64>)
    -> Result<Vec<Value>, String> {
    let only_pk = only.map(|id| id.to_string());
    let order = domain_service::sync_spec(table).map(|s| s.fields).unwrap_or(&[]);
    let position = |field: &str| order.iter().position(|f| *f == field).unwrap_or(usize::MAX);
    let mut groups: Vec<(i64, Vec<changes::Model>)> = Vec::new();
    for row in change_rows(c, table, only_pk.as_deref()).await? {
        // Waits until the record it refers to was created on the server.
        if !order.contains(&row.column_name.as_str()) || is_temporary_reference(&row.column_name, &row.new_value)
            || is_temporary_reference(&row.column_name, &row.server_value) { continue; }
        let id: i64 = row.row_pk.parse().map_err(err)?;
        match groups.iter_mut().find(|(g, _)| *g == id) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((id, vec![row])),
        }
    }
    groups.sort_by_key(|(id, _)| *id);
    Ok(groups.into_iter().map(|(id, mut rows)| {
        rows.sort_by_key(|r| position(&r.column_name));
        let patch: Patch = rows.into_iter().map(|r| json!({
            "field": r.column_name, "base": r.server_value, "new": r.new_value,
        })).collect();
        json!({ "id": id, "patch": patch })
    }).collect())
}

// ---------------------------------------------------------------- response

/// The patch that was sent for record `id`.
fn sent_patch(sent: &[Value], id: i64) -> Patch {
    sent.iter().find(|item| item["id"].as_i64() == Some(id))
        .and_then(|item| item["patch"].as_array()).cloned().unwrap_or_default()
}

/// The server now holds the values that were sent for `id`. Each sent field
/// change is written to client_sync_change_log (with the server `version`
/// when known). Changes that are still the sent value are removed; a field
/// changed again meanwhile stays, based on the value the server now has.
async fn clear_sent<C: ConnectionTrait>(c: &C, table: &str, id: i64, patch: &Patch,
    version: Option<i64>) -> Result<(), String> {
    let pk = id.to_string();
    for op in patch {
        let field = op["field"].as_str().unwrap_or_default();
        change_log::ActiveModel {
            table_name: Set(table.to_string()),
            row_pk: Set(pk.clone()),
            column_name: Set(field.to_string()),
            base_value: Set(op["base"].clone()),
            new_value: Set(op["new"].clone()),
            server_version: Set(version.map(|v| v.to_string())),
            synced_at: Set(now()),
            ..Default::default()
        }.insert(c).await.map_err(err)?;
        if let Some(row) = find_change(c, table, field, &pk).await? {
            if same_value(&row.new_value, &op["new"]) {
                delete_change(c, table, field, &pk).await?;
            } else {
                let mut active = row.into_active_model();
                active.server_value = Set(op["new"].clone());
                active.update(c).await.map_err(err)?;
            }
        }
    }
    Ok(())
}

/// Stores the server answer to the request `sent`.
/// `status`: "OK" | "CONFLICT" | "NOT_FOUND" from the response body, or
/// "FAILED" when the request did not get a usable answer.
pub async fn apply_response<C: ConnectionTrait>(c: &C, spec: DomainResource, status: &str,
    body: &Value, sent: &[Value]) -> Result<(), String> {
    let table = spec.table;
    let sent_ids: Vec<i64> = sent.iter().filter_map(|item| item["id"].as_i64()).collect();

    match status {
        "OK" | "CONFLICT" => {}
        "NOT_FOUND" => {
            // A missing server row is not permission to discard local edits.
            // Keep them protected for explicit recovery/reconciliation.
            for id in body["ids"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
                set_state(c, table, id, "failed", None, false).await?;
            }
            return Ok(());
        }
        // Network or server error: the changes stay and are sent next time.
        _ => return Ok(()),
    }

    let mut handled: Vec<i64> = Vec::new();

    for row in body["saved"].as_array().into_iter().flatten() {
        let id = row["id"].as_i64().ok_or("Saved row without id")?;
        let sent_fields = sent_patch(sent, id);
        clear_sent(c, table, id, &sent_fields, row["version"].as_i64()).await?;
        // The server accepted these fields, so their open conflicts are settled
        // (normally already done by the conflict button).
        for row in open_conflicts(c, table, id).await? {
            if sent_fields.iter().any(|op| op["field"] == row.column_name.as_str()) {
                mark_conflict(c, row, "resolved_local").await?;
            }
        }
        let pending = has_pending(c, table, &id.to_string()).await?;
        // A record with an open conflict keeps the local values of the conflicting fields.
        let conflict = has_open_conflict(c, table, id).await?;
        if !pending && !conflict {
            crate::repositories::domain_repository::apply_server_row(c, spec, id, row).await?;
        }
        let status = if pending { "pending" } else if conflict { "conflict" } else { "synced" };
        set_state(c, table, id, status, row["version"].as_i64(), false).await?;
        handled.push(id);
    }

    for item in body["conflicts"].as_array().into_iter().flatten() {
        let id = item["id"].as_i64().ok_or("Conflict without id")?;
        let pk = id.to_string();
        let patch = sent_patch(sent, id);
        let server_version = item["version"].as_i64().map(|v| v.to_string());
        // One conflict row per conflicting field (updated, not duplicated, when the
        // same conflict is reported again). All changes of the record stay in
        // client_sync_changes and are sent again with the next sync.
        for conflict in item["conflicts"].as_array().into_iter().flatten() {
            let field = conflict["field"].as_str().ok_or("Conflict without field")?;
            let new_value = patch.iter().find(|op| op["field"] == field)
                .map(|op| op["new"].clone()).unwrap_or(Value::Null);
            let existing = conflicts::Entity::find()
                .filter(conflicts::Column::EntityTable.eq(table))
                .filter(conflicts::Column::LocalPk.eq(pk.as_str()))
                .filter(conflicts::Column::ColumnName.eq(field))
                .filter(conflicts::Column::Status.eq("unresolved"))
                .one(c).await.map_err(err)?;
            match existing {
                Some(row) => {
                    let mut active = row.into_active_model();
                    active.server_value = Set(conflict["server_value"].clone());
                    active.new_value = Set(new_value);
                    active.server_revision = Set(server_version.clone());
                    active.update(c).await.map_err(err)?;
                }
                None => {
                    conflicts::ActiveModel {
                        conflict_id: Set(Uuid::new_v4().to_string()),
                        entity_table: Set(table.to_string()),
                        local_pk: Set(pk.clone()),
                        column_name: Set(field.to_string()),
                        server_value: Set(conflict["server_value"].clone()),
                        new_value: Set(new_value),
                        server_revision: Set(server_version.clone()),
                        status: Set("unresolved".to_string()),
                        created_at: Set(now()),
                    }.insert(c).await.map_err(err)?;
                }
            }
        }
        // The changes keep their old base: the conflict stays open until the user
        // takes the server value as base with the conflict button (`resolve_conflict`).
        set_state(c, table, id, "conflict", None, false).await?;
        handled.push(id);
    }

    // Neither saved nor conflicting: the server already had these values.
    for id in sent_ids.into_iter().filter(|id| !handled.contains(id)) {
        clear_sent(c, table, id, &sent_patch(sent, id), None).await?;
        if !has_pending(c, table, &id.to_string()).await? {
            let status = if has_open_conflict(c, table, id).await? { "conflict" } else { "synced" };
            set_state(c, table, id, status, None, false).await?;
        }
    }
    Ok(())
}

// ------------------------------------------------- records created offline

/// Fields not sent when creating a record: the local id (the server assigns
/// its own), the server version and media. Media are uploaded after their record
/// exists and are linked then; see also `MEDIA_FIELDS_AFTER_CREATE`.
const NOT_SENT_ON_CREATE: &[&str] = &["id", "version", "bilder", "messprotokolle", "pruefberichte",
    "media", "titelBild", "pruefbericht", "fotos", "foto"];

/// Single media fields of a record created offline: sent as a field change once
/// the record and the media are on the server.
const MEDIA_FIELDS_AFTER_CREATE: &[&str] = &["titelBild", "pruefbericht"];

/// Called inside the transaction of `domain_repository::create` (offline):
/// status "new" in client_record_state and a "create" row in client_sync_outbox.
pub async fn record_create<C: ConnectionTrait>(c: &C, table: &str, temp_id: i64) -> Result<(), String> {
    let uuid = Uuid::new_v4().to_string();
    state::ActiveModel {
        entity_table: Set(table.to_string()),
        local_pk: Set(temp_id.to_string()),
        client_uuid: Set(uuid.clone()),
        server_pk: Set(None),
        base_server_revision: Set(None),
        local_revision: Set(0),
        sync_status: Set("new".to_string()),
        updated_at: Set(now()),
        last_synced_at: Set(None),
        deleted_at: Set(None),
    }.insert(c).await.map_err(err)?;
    outbox::ActiveModel {
        operation_id: Set(uuid),
        entity_table: Set(table.to_string()),
        local_pk: Set(temp_id.to_string()),
        operation: Set("create".to_string()),
        base_server_revision: Set(None),
        payload_json: Set(None),
        status: Set("pending".to_string()),
        attempt_count: Set(0),
        last_error: Set(None),
        created_at: Set(now()),
        last_attempt_at: Set(None),
        acknowledged_at: Set(None),
    }.insert(c).await.map_err(err)?;
    Ok(())
}

async fn create_rows<C: ConnectionTrait>(c: &C, table: &str, statuses: &[&str])
    -> Result<Vec<outbox::Model>, String> {
    outbox::Entity::find()
        .filter(outbox::Column::EntityTable.eq(table))
        .filter(outbox::Column::Operation.eq("create"))
        .filter(outbox::Column::Status.is_in(statuses.iter().copied()))
        .order_by_asc(outbox::Column::CreatedAt)
        .all(c).await.map_err(err)
}

/// Records created offline, in creation order, as (local id, record without
/// local id) for one bulk create. Marks their outbox rows "sending"; rows left
/// "sending" by an interrupted sync are sent again. Investigations whose
/// Untersuchungsstelle is not on the server yet wait for the next sync.
pub async fn take_creates(db: &DatabaseConnection, spec: DomainResource) -> Result<Vec<(i64, Value)>, String> {
    take_creates_scoped(db, spec, None).await
}

pub(crate) async fn building_ids(db: &DatabaseConnection, table: &str, building: Option<i64>)
    -> Result<Option<std::collections::HashSet<i64>>, String> {
    let Some(building) = building else { return Ok(None); };
    if building <= 0 { return Err("Invalid Bauwerk ID".into()); }
    Ok(Some(crate::repositories::dashboard_repository::sync_record_owners(db, table).await?
        .into_iter().filter(|(_, b)| *b == building).map(|(id, _)| id).collect()))
}

pub async fn take_creates_scoped(db: &DatabaseConnection, spec: DomainResource, building: Option<i64>) -> Result<Vec<(i64, Value)>, String> {
    let scope = building_ids(db, spec.table, building).await?;
    let mut creates = Vec::new();
    for row in create_rows(db, spec.table, &["pending", "sending"]).await? {
        let id = row.local_pk.parse::<i64>().map_err(err)?;
        if scope.as_ref().is_some_and(|ids| !ids.contains(&id)) { continue; }
        let mut record = crate::repositories::domain_repository::get(db, spec, id).await?;
        if ["untersuchungsstelle", "bohrkern", "probe"].iter()
            .any(|field| is_temporary_reference(field, &record[*field])) { continue; }
        if let Some(fields) = record.as_object_mut() {
            let supported = domain_service::sync_spec(spec.table).map(|s| s.fields).unwrap_or(&[]);
            for field in NOT_SENT_ON_CREATE {
                // Existing positive media IDs can be linked at create time. Only
                // local-only files wait for their own uploads; other forms retain
                // the original upload-and-link contract.
                if domain_service::SYNCED_MEDIA_ARRAYS.contains(field) && supported.contains(field) {
                    if let Some(Value::Array(ids)) = fields.get_mut(*field) {
                        ids.retain(|id| id.as_i64().is_some_and(|id| id > 0));
                    }
                } else { fields.remove(*field); }
            }
        }
        mark_sending(db, row).await?;
        creates.push((id, record));
    }
    Ok(creates)
}

async fn mark_sending<C: ConnectionTrait>(c: &C, row: outbox::Model) -> Result<(), String> {
    let attempts = row.attempt_count + 1;
    let mut active = row.into_active_model();
    active.status = Set("sending".to_string());
    active.attempt_count = Set(attempts);
    active.last_attempt_at = Set(Some(now()));
    active.update(c).await.map_err(err)?;
    Ok(())
}

/// Photos and files added offline whose record is on the server. Each one is
/// uploaded on its own: `clientUuid` lets the server recognize a repeated upload,
/// `linkField` is the field of the record (e.g. "bilder") it belongs to.
/// The answers are stored with `apply_creates`.
pub async fn take_uploads(db: &DatabaseConnection) -> Result<Vec<Value>, String> {
    take_uploads_scoped(db, None).await
}

pub async fn take_uploads_scoped(db: &DatabaseConnection, building: Option<i64>) -> Result<Vec<Value>, String> {
    use crate::repositories::domain_repository as repo;
    let spec = domain_service::resource("Media")?;
    let scope = building_ids(db, spec.table, building).await?;
    let mut uploads = Vec::new();
    for row in create_rows(db, spec.table, &["pending", "sending"]).await? {
        let id = row.local_pk.parse::<i64>().map_err(err)?;
        if scope.as_ref().is_some_and(|ids| !ids.contains(&id)) { continue; }
        let record = repo::get(db, spec, id).await?;
        let owner_id = record["model_pk"].as_i64().ok_or("Media without record")?;
        if owner_id < 0 { continue; }
        if building.is_some() {
            // Legacy metadata can disagree with the actual owner's building.
            // Keep such files queued rather than upload them under the wrong scope.
            let Ok(owner) = domain_service::resource(record["model_name"].as_str().unwrap_or_default()) else { continue; };
            if !domain_service::SYNCED_TABLES.contains(&owner.table) { continue; }
            if building_ids(db, owner.table, building).await?.is_some_and(|ids| !ids.contains(&owner_id)) { continue; }
        }
        let link_field = match domain_service::resource(record["model_name"].as_str().unwrap_or_default()) {
            Ok(owner) => repo::media_link_field(db, owner, owner_id, id).await?,
            Err(_) => None,
        };
        let client_uuid = get_state(db, spec.table, id).await?.map(|s| s.client_uuid);
        mark_sending(db, row).await?;
        uploads.push(json!({ "localId": id, "clientUuid": client_uuid, "linkField": link_field, "record": record }));
    }
    Ok(uploads)
}

/// Offline delete of a record without soft delete on the server (media): status
/// "deleted" and a "delete" row in the outbox. Both go away with the local row
/// once the server deleted it (`forget_record`).
pub(crate) async fn record_delete<C: ConnectionTrait>(c: &C, table: &str, id: i64) -> Result<(), String> {
    set_state(c, table, id, "deleted", None, true).await?;
    outbox::ActiveModel {
        operation_id: Set(Uuid::new_v4().to_string()),
        entity_table: Set(table.to_string()),
        local_pk: Set(id.to_string()),
        operation: Set("delete".to_string()),
        base_server_revision: Set(None),
        payload_json: Set(None),
        status: Set("pending".to_string()),
        attempt_count: Set(0),
        last_error: Set(None),
        created_at: Set(now()),
        last_attempt_at: Set(None),
        acknowledged_at: Set(None),
    }.insert(c).await.map_err(err)?;
    Ok(())
}

/// Ids of the records to delete on the server.
pub async fn pending_deletes<C: ConnectionTrait>(c: &C, table: &str) -> Result<Vec<i64>, String> {
    outbox::Entity::find()
        .filter(outbox::Column::EntityTable.eq(table))
        .filter(outbox::Column::Operation.eq("delete"))
        .order_by_asc(outbox::Column::CreatedAt)
        .all(c).await.map_err(err)?
        .iter().map(|row| row.local_pk.parse().map_err(err)).collect()
}

/// Stores the answer to the bulk create. `status` "OK": `created` are the
/// server records in the order of `local_ids`; each record gets its server id,
/// the server values and the status "synced". Otherwise the creates are sent
/// again next time (`error` is kept in the outbox row).
pub async fn apply_creates(db: &DatabaseConnection, spec: DomainResource, local_ids: &[i64],
    status: &str, created: &[Value], error: Option<String>) -> Result<(), String> {
    let table = spec.table;
    let txn = db.begin().await.map_err(err)?;
    if status == "OK" && created.len() == local_ids.len() {
        for (local, row) in local_ids.iter().zip(created) {
            let server_id = row["id"].as_i64().ok_or("Created record without id")?;
            use crate::repositories::domain_repository as repo;
            let mut server_row = row.clone();
            let local_row = repo::get(&txn, spec, *local).await?;
            let uploaded_link = if table == domain_service::MEDIA_TABLE {
                match (domain_service::resource(local_row["model_name"].as_str().unwrap_or_default()), local_row["model_pk"].as_i64()) {
                    (Ok(owner), Some(owner_id)) if owner_id > 0 => repo::media_link_field(&txn, owner, owner_id, *local).await?
                        .map(|field| (owner.table, owner_id, field)),
                    _ => None,
                }
            } else { None };
            // An upload whose answer got lost may have been downloaded meanwhile.
            if spec.table == domain_service::MEDIA_TABLE && repo::find(&txn, spec, server_id).await?.is_some() {
                repo::delete_record(&txn, spec, server_id).await?;
            }
            repo::remap_id(&txn, spec, *local, server_id).await?;
            repo::remap_references(&txn, table, *local, server_id).await?;
            // The media POST also adds its link on Django. Rebase only that
            // known self-authored addition, not unrelated remote changes.
            if let Some((owner_table, owner_id, field)) = uploaded_link {
                if let Some(change) = find_change(&txn, owner_table, field, &owner_id.to_string()).await? {
                    if let Some(base) = change.server_value.as_array() {
                        let mut base = base.clone();
                        base.push(json!(server_id)); base.sort_by_key(Value::as_i64); base.dedup();
                        let mut active = change.into_active_model();
                        active.server_value = Set(Value::Array(base));
                        active.update(&txn).await.map_err(err)?;
                    }
                }
            }
            let supported = domain_service::sync_spec(table).map(|s| s.fields).unwrap_or(&[]);
            for field in MEDIA_FIELDS_AFTER_CREATE.iter().chain(domain_service::SYNCED_MEDIA_ARRAYS.iter()) {
                if !supported.contains(field) { continue; }
                let value = &local_row[*field];
                if value.is_null() { continue; }
                let base = row.get(*field).cloned().unwrap_or_else(|| if value.is_array() { json!([]) } else { Value::Null });
                if let Some(fields) = server_row.as_object_mut() { fields.remove(*field); }
                set_change(&txn, table, &server_id.to_string(), field, &base, value).await?;
            }
            repo::apply_server_row(&txn, spec, server_id, &server_row).await?;
            let status = open_status(&txn, table, server_id).await?;
            if let Some(model) = get_state(&txn, table, server_id).await? {
                let mut active = model.into_active_model();
                active.server_pk = Set(Some(server_id.to_string()));
                active.sync_status = Set(status.to_string());
                active.base_server_revision = Set(row["version"].as_i64().map(|v| v.to_string()));
                active.updated_at = Set(now());
                active.last_synced_at = Set(Some(now()));
                active.update(&txn).await.map_err(err)?;
            }
            for op in create_rows(&txn, table, &["sending"]).await?.into_iter()
                .filter(|op| op.local_pk == server_id.to_string()) {
                let mut active = op.into_active_model();
                active.status = Set("acknowledged".to_string());
                active.acknowledged_at = Set(Some(now()));
                active.update(&txn).await.map_err(err)?;
            }
        }
    } else {
        let message = error.unwrap_or_else(|| "Create request failed".to_string());
        for op in create_rows(&txn, table, &["sending"]).await?.into_iter()
            .filter(|op| local_ids.iter().any(|id| op.local_pk == id.to_string())) {
            let mut active = op.into_active_model();
            active.status = Set("pending".to_string());
            active.last_error = Set(Some(message.clone()));
            active.update(&txn).await.map_err(err)?;
        }
    }
    txn.commit().await.map_err(err)
}

// --------------------------------------------------------------- conflicts

/// Unresolved conflicts, one entry per field, newest first
/// for presentation in the conflict resolution UI.
pub async fn list_open<C: ConnectionTrait>(c: &C) -> Result<Vec<Value>, String> {
    Ok(conflicts::Entity::find()
        .filter(conflicts::Column::Status.eq("unresolved"))
        .order_by_desc(conflicts::Column::CreatedAt)
        .all(c).await.map_err(err)?
        .into_iter()
        .map(|m| json!({
            "conflictId": m.conflict_id,
            "table": m.entity_table,
            "id": m.local_pk.parse::<i64>().ok(),
            "field": m.column_name,
            "serverValue": m.server_value,
            "newValue": m.new_value,
            "serverVersion": m.server_revision.and_then(|v| v.parse::<i64>().ok()),
            "createdAt": m.created_at,
        }))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repositories::domain_repository as repo;
    use sea_orm::DatabaseConnection;

    const TABLE: &str = "bauwerksdiagnostik_rueckprallhammer";

    async fn test_db() -> DatabaseConnection {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("SQLite in-memory pool");
        sqlx::migrate!("./migrations").run(&pool).await.expect("migrations");
        sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(pool)
    }

    fn spec() -> DomainResource { domain_service::resource("Rueckprallhammer").unwrap() }

    /// Imports record 5 as downloaded from the server with version 3.
    async fn seed(db: &DatabaseConnection) {
        repo::import(db, spec(), vec![json!({
            "id": 5, "version": 3, "datum": "2026-10-31", "bemerkung": "Messstelle 1",
            "sort_order": 1, "hammertyp": "N", "schlagrichtung": "horizontal",
            "abgeschlossen": false, "oberflaecheGeschliffen": null,
        })]).await.expect("import");
    }

    /// Saves record 5 like the app's forms do: the whole record with some fields changed.
    async fn edit(db: &DatabaseConnection, changes: Value) {
        let mut row = repo::get(db, spec(), 5).await.expect("load record");
        for (key, value) in changes.as_object().unwrap() {
            row[key] = value.clone();
        }
        repo::update(db, spec(), 5, row).await.expect("local save");
    }

    /// (column_name, server_value, new_value) of all change rows.
    async fn rows(db: &DatabaseConnection) -> Vec<(String, Value, Value)> {
        changes::Entity::find().order_by_asc(changes::Column::ColumnName).all(db).await.unwrap()
            .into_iter().map(|r| (r.column_name, r.server_value, r.new_value)).collect()
    }

    async fn record_state(db: &DatabaseConnection) -> state::Model {
        get_state(db, TABLE, 5).await.unwrap().expect("record state")
    }

    fn server_row(bemerkung: &str, version: i64) -> Value {
        json!({"id": 5, "version": version, "datum": "2026-10-31", "bemerkung": bemerkung,
            "sort_order": 1, "hammertyp": "N", "schlagrichtung": "horizontal",
            "abgeschlossen": false, "bilder": [], "bearbeiter": [], "messprotokolle": []})
    }

    #[test]
    fn numbers_compare_by_value() {
        assert!(same_value(&json!(1), &json!(1.0)));
        assert!(same_value(&json!([1, 2.0]), &json!([1.0, 2])));
        assert!(!same_value(&json!(1), &json!(1.5)));
        assert!(!same_value(&json!(1), &json!("1")));
    }

    #[test]
    fn sync_clears_change_when_javascript_turned_decimal_into_integer() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"medianRueckprallwert": 40.0})).await;
            // The app sends the request through JavaScript, where 40.0 becomes 40.
            let sent = vec![json!({"id": 5, "patch": [
                {"field": "medianRueckprallwert", "base": null, "new": 40}]})];
            apply_response(&db, spec(), "OK", &json!({"status": "OK", "conflicts": [],
                "saved": [{"id": 5, "version": 4, "medianRueckprallwert": 40.0}]}), &sent).await.unwrap();
            assert!(rows(&db).await.is_empty());
            assert_eq!(record_state(&db).await.sync_status, "synced");
        });
    }

    async fn create_offline(db: &DatabaseConnection, bemerkung: &str) -> Value {
        repo::create(db, spec(), json!({
            "datum": "2026-11-22", "bemerkung": bemerkung, "hammertyp": "N",
            "schlagrichtung": "horizontal", "sort_order": 1,
        })).await.expect("offline create")
    }

    async fn outbox_rows(db: &DatabaseConnection) -> Vec<(String, String, String)> {
        outbox::Entity::find().order_by_asc(outbox::Column::CreatedAt).all(db).await.unwrap()
            .into_iter().map(|r| (r.local_pk, r.operation, r.status)).collect()
    }

    #[test]
    fn offline_create_gets_temporary_id_and_status_new() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            let first = create_offline(&db, "erste").await;
            let second = create_offline(&db, "zweite").await;
            assert_eq!(first["id"], json!(-1));
            assert_eq!(second["id"], json!(-2));
            let s = get_state(&db, TABLE, -1).await.unwrap().unwrap();
            assert_eq!(s.sync_status, "new");
            assert_eq!(s.server_pk, None);
            assert_eq!(outbox_rows(&db).await, vec![
                ("-1".into(), "create".into(), "pending".into()),
                ("-2".into(), "create".into(), "pending".into()),
            ]);
        });
    }

    #[test]
    fn editing_a_new_record_writes_no_change_rows() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            let created = create_offline(&db, "neu").await;
            let mut row = created.clone();
            row["bemerkung"] = json!("geändert");
            repo::update(&db, spec(), -1, row).await.unwrap();
            assert!(rows(&db).await.is_empty());
            assert_eq!(get_state(&db, TABLE, -1).await.unwrap().unwrap().sync_status, "new");
        });
    }

    #[test]
    fn creates_are_sent_without_local_id_in_creation_order() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            create_offline(&db, "erste").await;
            create_offline(&db, "zweite").await;
            let creates = take_creates(&db, spec()).await.unwrap();
            assert_eq!(creates.iter().map(|(id, _)| *id).collect::<Vec<_>>(), vec![-1, -2]);
            assert_eq!(creates[0].1["bemerkung"], json!("erste"));
            assert!(creates.iter().all(|(_, r)| r.get("id").is_none() && r.get("version").is_none()));
            assert!(outbox_rows(&db).await.iter().all(|(_, _, status)| status == "sending"));
        });
    }

    #[test]
    fn server_ids_replace_temporary_ids_and_status_becomes_synced() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            create_offline(&db, "erste").await;
            create_offline(&db, "zweite").await;
            let creates = take_creates(&db, spec()).await.unwrap();
            let ids: Vec<i64> = creates.iter().map(|(id, _)| *id).collect();
            let created = vec![
                json!({"id": 41, "version": 1, "datum": "2026-11-22", "bemerkung": "erste",
                    "hammertyp": "N", "schlagrichtung": "horizontal", "sort_order": 1}),
                json!({"id": 42, "version": 1, "datum": "2026-11-22", "bemerkung": "zweite",
                    "hammertyp": "N", "schlagrichtung": "horizontal", "sort_order": 1}),
            ];
            apply_creates(&db, spec(), &ids, "OK", &created, None).await.unwrap();
            assert!(repo::get(&db, spec(), -1).await.is_err());
            assert_eq!(repo::get(&db, spec(), 42).await.unwrap()["bemerkung"], json!("zweite"));
            let s = get_state(&db, TABLE, 41).await.unwrap().unwrap();
            assert_eq!(s.sync_status, "synced");
            assert_eq!(s.server_pk.as_deref(), Some("41"));
            assert_eq!(s.base_server_revision.as_deref(), Some("1"));
            assert_eq!(outbox_rows(&db).await, vec![
                ("41".into(), "create".into(), "acknowledged".into()),
                ("42".into(), "create".into(), "acknowledged".into()),
            ]);
            assert!(take_creates(&db, spec()).await.unwrap().is_empty());
        });
    }

    #[test]
    fn failed_create_is_sent_again() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            create_offline(&db, "erste").await;
            let ids: Vec<i64> = take_creates(&db, spec()).await.unwrap().into_iter().map(|(id, _)| id).collect();
            apply_creates(&db, spec(), &ids, "FAILED", &[], Some("HTTP 400".into())).await.unwrap();
            assert_eq!(outbox_rows(&db).await, vec![("-1".into(), "create".into(), "pending".into())]);
            assert_eq!(get_state(&db, TABLE, -1).await.unwrap().unwrap().sync_status, "new");
            assert_eq!(take_creates(&db, spec()).await.unwrap().len(), 1);
        });
    }

    #[test]
    fn other_forms_sync_the_same_way() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            let riss = domain_service::resource("Rissbreitenmessung").unwrap();
            let table = "bauwerksdiagnostik_rissbreitenmessung";
            repo::import(&db, riss, vec![json!({
                "id": 3, "version": 2, "datum": "2026-10-31", "bemerkung": "", "sort_order": 1,
                "messmittel": "risslupe", "maxRissbreite": 0.2, "risse": [{"bezeichnung": "R1", "breite": 0.2}],
            })]).await.unwrap();
            // Offline edit of a number and the JSON list of cracks.
            let mut row = repo::get(&db, riss, 3).await.unwrap();
            row["maxRissbreite"] = json!(0.4);
            row["risse"] = json!([{"bezeichnung": "R1", "breite": 0.4}]);
            repo::update(&db, riss, 3, row).await.unwrap();
            assert_eq!(take_pending(&db, table).await.unwrap(), vec![json!({"id": 3, "patch": [
                {"field": "risse", "base": [{"bezeichnung": "R1", "breite": 0.2}],
                 "new": [{"bezeichnung": "R1", "breite": 0.4}]},
                {"field": "maxRissbreite", "base": 0.2, "new": 0.4},
            ]})]);
            // Offline create gets a temporary id and status "new".
            let created = repo::create(&db, riss, json!({"datum": "2026-11-22", "messmittel": "risslupe"}))
                .await.unwrap();
            assert_eq!(created["id"], json!(-1));
            assert_eq!(get_state(&db, table, -1).await.unwrap().unwrap().sync_status, "new");
            assert_eq!(take_creates(&db, riss).await.unwrap().len(), 1);
        });
    }

    #[test]
    fn diff_only_includes_synced_fields() {
        let patch = diff(&["hammertyp", "bemerkung"],
            &json!({"hammertyp": "N", "bemerkung": "x", "sort_order": 1}),
            &json!({"hammertyp": "L", "bemerkung": "x", "sort_order": 2}));
        assert_eq!(patch, vec![json!({"field": "hammertyp", "base": "N", "new": "L"})]);
    }

    #[test]
    fn import_stores_server_version() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            let s = record_state(&db).await;
            assert_eq!(s.base_server_revision.as_deref(), Some("3"));
            assert_eq!(s.sync_status, "synced");
        });
    }

    #[test]
    fn offline_save_stores_one_row_per_changed_field() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"bemerkung": "Test 1", "abgeschlossen": true})).await;
            let saved = changes::Entity::find().all(&db).await.unwrap();
            assert_eq!(saved.len(), 2);
            assert!(saved.iter().all(|r| r.table_name == TABLE && r.row_pk == "5"));
            assert_eq!(rows(&db).await, vec![
                ("abgeschlossen".into(), json!(false), json!(true)),
                ("bemerkung".into(), json!("Messstelle 1"), json!("Test 1")),
            ]);
            assert_eq!(record_state(&db).await.sync_status, "pending");
        });
    }

    #[test]
    fn saving_a_field_again_keeps_server_value_and_updates_new_value() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"hammertyp": "L"})).await;
            edit(&db, json!({"hammertyp": "pendel"})).await;
            assert_eq!(rows(&db).await, vec![("hammertyp".into(), json!("N"), json!("pendel"))]);
        });
    }

    #[test]
    fn changing_a_field_back_removes_the_change() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"bemerkung": "neu"})).await;
            edit(&db, json!({"bemerkung": "Messstelle 1"})).await;
            assert!(rows(&db).await.is_empty());
            assert_eq!(record_state(&db).await.sync_status, "synced");
            assert!(take_pending(&db, TABLE).await.unwrap().is_empty());
        });
    }

    #[test]
    fn request_has_the_api_format() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"datum": "2026-11-01", "oberflaecheGeschliffen": true})).await;
            assert_eq!(take_pending(&db, TABLE).await.unwrap(), vec![json!({"id": 5, "patch": [
                {"field": "oberflaecheGeschliffen", "base": null, "new": true},
                {"field": "datum", "base": "2026-10-31", "new": "2026-11-01"},
            ]})]);
        });
    }

    #[test]
    fn non_synced_table_records_nothing() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            let projekt = domain_service::resource("Projekt").unwrap();
            let created = repo::create(&db, projekt, json!({
                "name": "P", "projektnummer": "P-1", "bezeichnung": "P"
            })).await.unwrap();
            repo::update(&db, projekt, created["id"].as_i64().unwrap(),
                json!({"name": "Q"})).await.unwrap();
            assert!(rows(&db).await.is_empty());
        });
    }

    #[test]
    fn ok_response_writes_server_row_and_removes_changes() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"abgeschlossen": true})).await;
            let sent = take_pending(&db, TABLE).await.unwrap();
            apply_response(&db, spec(), "OK", &json!({"status": "OK", "conflicts": [], "saved": [{
                "id": 5, "version": 4, "abgeschlossen": true, "bemerkung": "vom Server",
            }]}), &sent).await.unwrap();
            assert!(rows(&db).await.is_empty());
            let s = record_state(&db).await;
            assert_eq!(s.sync_status, "synced");
            assert_eq!(s.base_server_revision.as_deref(), Some("4"));
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["bemerkung"], json!("vom Server"));
        });
    }

    #[test]
    fn field_changed_while_sending_stays_based_on_sent_value() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"bemerkung": "erste"})).await;
            let sent = take_pending(&db, TABLE).await.unwrap();
            edit(&db, json!({"bemerkung": "zweite"})).await;
            apply_response(&db, spec(), "OK", &json!({"status": "OK", "conflicts": [],
                "saved": [server_row("erste", 4)]}), &sent).await.unwrap();
            assert_eq!(rows(&db).await, vec![("bemerkung".into(), json!("erste"), json!("zweite"))]);
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["bemerkung"], json!("zweite"));
            assert_eq!(record_state(&db).await.sync_status, "pending");
        });
    }

    #[test]
    fn conflict_keeps_all_changes_of_the_record() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"hammertyp": "pendel", "abgeschlossen": true})).await;
            let sent = take_pending(&db, TABLE).await.unwrap();
            apply_response(&db, spec(), "CONFLICT", &json!({"status": "CONFLICT", "saved": [],
                "conflicts": [{"id": 5, "version": 6,
                    "conflicts": [{"field": "hammertyp", "server_value": "L"}]}]}), &sent).await.unwrap();
            let open = list_open(&db).await.unwrap();
            assert_eq!(open.len(), 1);
            assert_eq!(open[0]["field"], json!("hammertyp"));
            assert_eq!(open[0]["serverValue"], json!("L"));
            assert_eq!(open[0]["newValue"], json!("pendel"));
            assert_eq!(open[0]["serverVersion"], json!(6));
            // Every change of the record stays, with its old base: only the
            // conflict button moves the base to the server value.
            assert_eq!(rows(&db).await, vec![
                ("abgeschlossen".into(), json!(false), json!(true)),
                ("hammertyp".into(), json!("N"), json!("pendel")),
            ]);
            assert_eq!(record_state(&db).await.sync_status, "conflict");
        });
    }

    /// Offline: Hammertyp N → pendel and Abgeschlossen → true; the server has Hammertyp L.
    async fn conflict_on_hammertyp(db: &DatabaseConnection) {
        seed(db).await;
        edit(db, json!({"hammertyp": "pendel", "abgeschlossen": true})).await;
        let sent = take_pending(db, TABLE).await.unwrap();
        apply_response(db, spec(), "CONFLICT", &json!({"status": "CONFLICT", "saved": [],
            "conflicts": [{"id": 5, "version": 6,
                "conflicts": [{"field": "hammertyp", "server_value": "L"}]}]}), &sent).await.unwrap();
    }

    /// The conflict button of the open Hammertyp conflict.
    async fn press_conflict_button(db: &DatabaseConnection) -> bool {
        let open = list_open(db).await.unwrap();
        let id = open[0]["conflictId"].as_str().unwrap().to_string();
        resolve_conflict(db, &id).await.unwrap()
    }

    #[test]
    fn explicit_resolution_keeps_local_value() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            let open = list_open(&db).await.unwrap();
            let conflict_id = open[0]["conflictId"].as_str().unwrap().to_string();
            resolve_conflict_checked(&db, &conflict_id, "local", &open[0]).await.unwrap();
            let record = repo::get(&db, spec(), 5).await.unwrap();
            assert_eq!(record["hammertyp"], json!("pendel"));
            assert_eq!(rows(&db).await, vec![
                ("abgeschlossen".into(), json!(false), json!(true)),
                ("hammertyp".into(), json!("L"), json!("pendel")),
            ]);
            assert!(list_open(&db).await.unwrap().is_empty());
            assert_eq!(record_state(&db).await.sync_status, "pending");
            let resolved = conflicts::Entity::find_by_id(conflict_id)
                .one(&db).await.unwrap().unwrap();
            assert_eq!(resolved.status, "resolved_local");
        });
    }

    #[test]
    fn explicit_resolution_keeps_server_value() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            let open = list_open(&db).await.unwrap();
            let conflict_id = open[0]["conflictId"].as_str().unwrap().to_string();
            resolve_conflict_checked(&db, &conflict_id, "server", &open[0]).await.unwrap();
            let record = repo::get(&db, spec(), 5).await.unwrap();
            assert_eq!(record["hammertyp"], json!("L"));
            assert_eq!(rows(&db).await, vec![
                ("abgeschlossen".into(), json!(false), json!(true)),
            ]);
            assert!(list_open(&db).await.unwrap().is_empty());
            assert_eq!(record_state(&db).await.sync_status, "pending");
            let resolved = conflicts::Entity::find_by_id(conflict_id)
                .one(&db).await.unwrap().unwrap();
            assert_eq!(resolved.status, "resolved_server");
        });
    }

    #[test]
    fn explicit_resolution_rejects_newer_local_edit() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"bemerkung": "First edit"})).await;
            let sent = take_pending(&db, TABLE).await.unwrap();
            edit(&db, json!({"bemerkung": "Newer edit"})).await;
            apply_response(&db, spec(), "CONFLICT", &json!({
                "status": "CONFLICT", "saved": [],
                "conflicts": [{"id": 5, "version": 6,
                    "conflicts": [{"field": "bemerkung", "server_value": "Server edit"}]}]
            }), &sent).await.unwrap();
            let open = list_open(&db).await.unwrap();
            let conflict_id = open[0]["conflictId"].as_str().unwrap().to_string();
            let before = rows(&db).await;
            for choice in ["local", "server"] {
                let error = resolve_conflict_checked(&db, &conflict_id, choice, &open[0]).await.unwrap_err();
                assert!(error.contains("Local value has changed"));
            }
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["bemerkung"], json!("Newer edit"));
            assert_eq!(rows(&db).await, before);
            assert_eq!(list_open(&db).await.unwrap(), open);
            assert_eq!(record_state(&db).await.sync_status, "conflict");
        });
    }

    #[test]
    fn explicit_resolution_rejects_outdated_snapshot() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            let open = list_open(&db).await.unwrap();
            let conflict_id = open[0]["conflictId"].as_str().unwrap().to_string();
            let sent = take_pending(&db, TABLE).await.unwrap();
            apply_response(&db, spec(), "CONFLICT", &json!({
                "status": "CONFLICT", "saved": [],
                "conflicts": [{"id": 5, "version": 7,
                    "conflicts": [{"field": "hammertyp", "server_value": "N"}]}]
            }), &sent).await.unwrap();
            let latest = list_open(&db).await.unwrap();
            assert_eq!(latest[0]["conflictId"], open[0]["conflictId"]);
            let before = rows(&db).await;
            for choice in ["local", "server"] {
                let error = resolve_conflict_checked(&db, &conflict_id, choice, &open[0]).await.unwrap_err();
                assert!(error.contains("Conflict values have changed"));
            }
            assert_eq!(rows(&db).await, before);
            assert_eq!(list_open(&db).await.unwrap(), latest);
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["hammertyp"], json!("pendel"));
            resolve_conflict_checked(&db, &conflict_id, "server", &latest[0]).await.unwrap();
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["hammertyp"], json!("N"));
        });
    }

    #[test]
    fn explicit_resolution_rejects_invalid_choice() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            let open = list_open(&db).await.unwrap();
            let conflict_id = open[0]["conflictId"].as_str().unwrap().to_string();
            let before = rows(&db).await;
            assert!(resolve_conflict_checked(&db, &conflict_id, "invalid", &open[0]).await.is_err());
            assert_eq!(rows(&db).await, before);
            assert_eq!(list_open(&db).await.unwrap().len(), 1);
            assert_eq!(record_state(&db).await.sync_status, "conflict");
        });
    }

    #[test]
    fn explicit_resolution_requires_each_displayed_snapshot_value() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            let open = list_open(&db).await.unwrap();
            let id = open[0]["conflictId"].as_str().unwrap();
            let before = rows(&db).await;
            let record = repo::get(&db, spec(), 5).await.unwrap();
            let revision = record_state(&db).await.local_revision;
            for field in ["serverValue", "newValue", "serverVersion"] {
                for replacement in [None, Some(json!("outdated"))] {
                    let mut expected = open[0].clone();
                    match replacement {
                        None => { expected.as_object_mut().unwrap().remove(field); }
                        Some(value) => { expected[field] = value; }
                    }
                    for choice in ["local", "server"] {
                        let error = resolve_conflict_checked(&db, id, choice, &expected).await.unwrap_err();
                        assert!(error.contains("Conflict values have changed"), "{field}: {error}");
                    }
                }
            }
            assert_eq!(rows(&db).await, before);
            assert_eq!(list_open(&db).await.unwrap(), open);
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap(), record);
            assert_eq!(record_state(&db).await.local_revision, revision);
        });
    }

    #[test]
    fn explicit_resolution_rejects_unknown_conflict_without_changes() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            let open = list_open(&db).await.unwrap();
            let before = rows(&db).await;
            let record = repo::get(&db, spec(), 5).await.unwrap();
            for choice in ["local", "server"] {
                let error = resolve_conflict_checked(&db, "missing-conflict", choice, &open[0]).await.unwrap_err();
                assert!(error.contains("Conflict not found"));
            }
            assert_eq!(rows(&db).await, before);
            assert_eq!(list_open(&db).await.unwrap(), open);
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap(), record);
            assert_eq!(record_state(&db).await.sync_status, "conflict");
        });
    }

    #[test]
    fn explicit_resolution_cannot_reverse_an_already_resolved_choice() {
        tauri::async_runtime::block_on(async {
            for first in ["local", "server"] {
                let db = test_db().await;
                conflict_on_hammertyp(&db).await;
                let open = list_open(&db).await.unwrap();
                let id = open[0]["conflictId"].as_str().unwrap();
                resolve_conflict_checked(&db, id, first, &open[0]).await.unwrap();
                let before = rows(&db).await;
                let record = repo::get(&db, spec(), 5).await.unwrap();
                let revision = record_state(&db).await.local_revision;
                for retry in ["local", "server"] {
                    let error = resolve_conflict_checked(&db, id, retry, &open[0]).await.unwrap_err();
                    assert!(error.contains("already been resolved"));
                }
                assert_eq!(rows(&db).await, before);
                assert_eq!(repo::get(&db, spec(), 5).await.unwrap(), record);
                assert_eq!(record_state(&db).await.local_revision, revision);
                assert!(list_open(&db).await.unwrap().is_empty());
                let stored = conflicts::Entity::find_by_id(id.to_string()).one(&db).await.unwrap().unwrap();
                assert_eq!(stored.status, format!("resolved_{first}"));
            }
        });
    }

    #[test]
    fn explicit_resolution_keeps_other_field_conflicts_open() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"hammertyp": "pendel", "bemerkung": "Local note", "abgeschlossen": true})).await;
            let sent = take_pending(&db, TABLE).await.unwrap();
            apply_response(&db, spec(), "CONFLICT", &json!({"status": "CONFLICT", "saved": [],
                "conflicts": [{"id": 5, "version": 6, "conflicts": [
                    {"field": "hammertyp", "server_value": "L"},
                    {"field": "bemerkung", "server_value": "Server note"}
                ]}]}), &sent).await.unwrap();
            let open = list_open(&db).await.unwrap();
            assert_eq!(open.len(), 2);
            // Locate by field, independently of conflict ordering.
            let hammer = open.iter().find(|r| r["field"] == "hammertyp").unwrap();
            let note = open.iter().find(|r| r["field"] == "bemerkung").unwrap();
            resolve_conflict_checked(&db, hammer["conflictId"].as_str().unwrap(), "server", hammer).await.unwrap();
            assert_eq!(list_open(&db).await.unwrap(), vec![note.clone()]);
            assert_eq!(record_state(&db).await.sync_status, "conflict");
            assert_eq!(rows(&db).await, vec![
                ("abgeschlossen".into(), json!(false), json!(true)),
                ("bemerkung".into(), json!("Messstelle 1"), json!("Local note")),
            ]);
            let record = repo::get(&db, spec(), 5).await.unwrap();
            assert_eq!(record["hammertyp"], json!("L"));
            assert_eq!(record["bemerkung"], json!("Local note"));
            resolve_conflict_checked(&db, note["conflictId"].as_str().unwrap(), "local", note).await.unwrap();
            assert!(list_open(&db).await.unwrap().is_empty());
            assert_eq!(record_state(&db).await.sync_status, "pending");
            assert_eq!(rows(&db).await, vec![
                ("abgeschlossen".into(), json!(false), json!(true)),
                ("bemerkung".into(), json!("Server note"), json!("Local note")),
            ]);
        });
    }

    #[test]
    fn saving_after_conflict_keeps_the_old_base_and_the_conflict() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            // The user saves the form again without pressing the button.
            edit(&db, json!({"hammertyp": "rueckprall", "bemerkung": "geprüft"})).await;
            assert_eq!(rows(&db).await, vec![
                ("abgeschlossen".into(), json!(false), json!(true)),
                ("bemerkung".into(), json!("Messstelle 1"), json!("geprüft")),
                ("hammertyp".into(), json!("N"), json!("rueckprall")),
            ]);
            let open = list_open(&db).await.unwrap();
            assert_eq!(open.len(), 1);
            assert_eq!(open[0]["newValue"], json!("rueckprall"));
            assert_eq!(record_state(&db).await.sync_status, "conflict");
        });
    }

    #[test]
    fn conflict_button_takes_the_server_value_as_base() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            assert!(press_conflict_button(&db).await);
            assert_eq!(rows(&db).await, vec![
                ("abgeschlossen".into(), json!(false), json!(true)),
                ("hammertyp".into(), json!("L"), json!("pendel")),
            ]);
            assert!(list_open(&db).await.unwrap().is_empty());
            let s = record_state(&db).await;
            assert_eq!(s.sync_status, "pending");
            // The server version reported with the conflict (6) is now the record's version.
            assert_eq!(s.base_server_revision.as_deref(), Some("6"));
            assert_eq!(take_pending(&db, TABLE).await.unwrap(), vec![json!({"id": 5, "patch": [
                {"field": "hammertyp", "base": "L", "new": "pendel"},
                {"field": "abgeschlossen", "base": false, "new": true},
            ]})]);
            // A second press does nothing.
            assert!(!resolve_conflict(&db, "unknown").await.unwrap());
        });
    }

    #[test]
    fn conflict_button_on_the_server_value_removes_the_change() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            // The user types the server value into the field, saves, then presses the button.
            edit(&db, json!({"hammertyp": "L"})).await;
            assert!(press_conflict_button(&db).await);
            assert_eq!(rows(&db).await, vec![("abgeschlossen".into(), json!(false), json!(true))]);
            assert!(list_open(&db).await.unwrap().is_empty());
        });
    }

    #[test]
    fn online_save_handles_open_conflicts() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            repo::mirror(&db, spec(), vec![server_row("online", 7)], true).await.unwrap();
            assert!(list_open(&db).await.unwrap().is_empty());
            assert!(rows(&db).await.is_empty());
            assert_eq!(record_state(&db).await.sync_status, "synced");
        });
    }

    #[test]
    fn conflicting_record_is_sent_again_without_duplicate_conflicts() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"hammertyp": "pendel", "abgeschlossen": true})).await;
            let sent = take_pending(&db, TABLE).await.unwrap();
            let conflict = json!({"status": "CONFLICT", "saved": [],
                "conflicts": [{"id": 5, "version": 6,
                    "conflicts": [{"field": "hammertyp", "server_value": "L"}]}]});
            apply_response(&db, spec(), "CONFLICT", &conflict, &sent).await.unwrap();
            // Without the button the next sync sends the changes again with the old base.
            let again = take_pending(&db, TABLE).await.unwrap();
            assert_eq!(again, vec![json!({"id": 5, "patch": [
                {"field": "hammertyp", "base": "N", "new": "pendel"},
                {"field": "abgeschlossen", "base": false, "new": true},
            ]})]);
            // The same conflict reported again is stored once.
            apply_response(&db, spec(), "CONFLICT", &conflict, &again).await.unwrap();
            assert_eq!(list_open(&db).await.unwrap().len(), 1);
            assert_eq!(rows(&db).await.len(), 2);
            // Downloads do not overwrite the record. An open conflict takes priority over pending changes.
            let result = repo::mirror(&db, spec(), vec![server_row("server", 7)], false).await.unwrap();
            assert_eq!(result.written, 0);
            assert_eq!(result.skipped, vec![json!({"id": 5, "reason": "conflict"})]);
            let local = repo::get(&db, spec(), 5).await.unwrap();
            assert_eq!(local["hammertyp"], json!("pendel"));
            assert_eq!(local["abgeschlossen"], json!(true));
            assert_eq!(list_open(&db).await.unwrap().len(), 1);
            assert_eq!(rows(&db).await.len(), 2);
        });
    }

    #[test]
    fn conflict_resolved_by_button_is_saved_by_the_next_sync() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            assert!(press_conflict_button(&db).await);
            let sent = take_pending(&db, TABLE).await.unwrap();
            let mut saved = server_row("Messstelle 1", 7);
            saved["hammertyp"] = json!("pendel");
            saved["abgeschlossen"] = json!(true);
            apply_response(&db, spec(), "OK", &json!({"status": "OK", "conflicts": [],
                "saved": [saved]}), &sent).await.unwrap();
            assert!(rows(&db).await.is_empty());
            assert!(list_open(&db).await.unwrap().is_empty());
            assert_eq!(record_state(&db).await.sync_status, "synced");
            // Synced: the resolved conflict left client_sync_conflicts for the log ...
            assert!(conflicts::Entity::find().all(&db).await.unwrap().is_empty());
            let archived = conflict_log::Entity::find().all(&db).await.unwrap();
            assert_eq!(archived.len(), 1);
            assert_eq!(archived[0].column_name, "hammertyp");
            assert_eq!(archived[0].status, "resolved_local");
            assert_eq!(archived[0].server_value, json!("L"));
            // ... and the accepted changes are logged with the server version.
            let logged: Vec<(String, Value, Value, Option<String>)> = change_log::Entity::find()
                .order_by_asc(change_log::Column::LogId).all(&db).await.unwrap().into_iter()
                .map(|r| (r.column_name, r.base_value, r.new_value, r.server_version)).collect();
            assert_eq!(logged, vec![
                ("hammertyp".into(), json!("L"), json!("pendel"), Some("7".into())),
                ("abgeschlossen".into(), json!(false), json!(true), Some("7".into())),
            ]);
        });
    }

    #[test]
    fn resolved_conflict_stays_until_the_record_is_synced() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            conflict_on_hammertyp(&db).await;
            assert!(press_conflict_button(&db).await);
            // Pending (not sent yet): the resolved conflict is kept, nothing logged.
            let kept = conflicts::Entity::find().all(&db).await.unwrap();
            assert_eq!(kept.len(), 1);
            assert_eq!(kept[0].status, "resolved_local");
            assert!(conflict_log::Entity::find().all(&db).await.unwrap().is_empty());
            assert!(change_log::Entity::find().all(&db).await.unwrap().is_empty());
        });
    }

    #[test]
    fn per_record_pending_and_unsynced_check() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            assert!(!has_unsynced(&db, TABLE, 5).await.unwrap());
            edit(&db, json!({"bemerkung": "neu"})).await;
            assert!(has_unsynced(&db, TABLE, 5).await.unwrap());
            assert_eq!(take_pending_for(&db, TABLE, Some(5)).await.unwrap().len(), 1);
            assert!(take_pending_for(&db, TABLE, Some(6)).await.unwrap().is_empty());
        });
    }

    #[test]
    fn not_found_preserves_changes_of_unknown_record() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"abgeschlossen": true})).await;
            let sent = take_pending(&db, TABLE).await.unwrap();
            apply_response(&db, spec(), "NOT_FOUND", &json!({"status": "NOT_FOUND", "ids": [5]}), &sent)
                .await.unwrap();
            assert_eq!(rows(&db).await.len(), 1);
            assert!(has_unsynced(&db, TABLE, 5).await.unwrap());
            assert_eq!(record_state(&db).await.sync_status, "failed");
        });
    }

    #[test]
    fn failed_request_keeps_changes() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"abgeschlossen": true})).await;
            let sent = take_pending(&db, TABLE).await.unwrap();
            apply_response(&db, spec(), "FAILED", &json!({}), &sent).await.unwrap();
            assert_eq!(rows(&db).await.len(), 1);
            assert_eq!(take_pending(&db, TABLE).await.unwrap(), sent);
        });
    }

    #[test]
    fn mirror_updates_local_copy_without_changes() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            repo::mirror(&db, spec(), vec![server_row("online gespeichert", 4)], false).await.unwrap();
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["bemerkung"], json!("online gespeichert"));
            assert!(rows(&db).await.is_empty());
            assert_eq!(record_state(&db).await.base_server_revision.as_deref(), Some("4"));
        });
    }

    #[test]
    fn online_save_overwrites_record_with_unsent_changes() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"bemerkung": "offline"})).await;
            let result = repo::mirror(&db, spec(), vec![server_row("online gespeichert", 4)], true).await.unwrap();
            assert_eq!(result.written, 1);
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["bemerkung"], json!("online gespeichert"));
            assert!(rows(&db).await.is_empty());
            assert_eq!(record_state(&db).await.sync_status, "synced");
        });
    }

    #[test]
    fn mirror_creates_record_created_online() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            assert_eq!(repo::mirror(&db, spec(), vec![server_row("neu", 1)], false).await.unwrap().written, 1);
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["bemerkung"], json!("neu"));
        });
    }

    #[test]
    fn mirror_keeps_unsent_local_edits() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            edit(&db, json!({"bemerkung": "offline"})).await;
            let result = repo::mirror(&db, spec(), vec![server_row("server", 4)], false).await.unwrap();
            assert_eq!(result.written, 0);
            assert_eq!(result.skipped, vec![json!({"id": 5, "reason": "changes"})]);
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["bemerkung"], json!("offline"));
            assert_eq!(rows(&db).await.len(), 1);
        });
    }

    #[test]
    fn offline_delete_is_a_soft_delete_sent_as_field_patch() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed(&db).await;
            // An earlier offline edit is dropped: only the delete is sent.
            edit(&db, json!({"bemerkung": "geändert"})).await;
            repo::soft_delete(&db, spec(), 5).await.expect("offline delete");

            // Kept locally, but flagged and hidden from lists.
            assert_eq!(repo::get(&db, spec(), 5).await.unwrap()["is_deleted"], json!(true));
            assert!(repo::list(&db, spec(), vec![]).await.unwrap().is_empty());
            assert_eq!(record_state(&db).await.sync_status, "pending");

            // The next sync sends it through the normal /sync/ patch.
            let body = take_pending(&db, TABLE).await.unwrap();
            assert_eq!(body, vec![json!({"id": 5, "patch": [
                {"field": "is_deleted", "base": false, "new": true}]})]);

            let mut saved = server_row("Messstelle 1", 4);
            saved["is_deleted"] = json!(true);
            apply_response(&db, spec(), "OK", &json!({"status": "OK", "conflicts": [],
                "saved": [saved]}), &body).await.unwrap();
            assert!(rows(&db).await.is_empty());
            assert_eq!(record_state(&db).await.sync_status, "synced");
            assert!(repo::list(&db, spec(), vec![]).await.unwrap().is_empty());
        });
    }

    #[test]
    fn deleting_an_unsent_offline_create_removes_it_without_sync() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            let created = repo::create(&db, spec(), json!({
                "datum": "2026-11-27", "sort_order": 1, "hammertyp": "N",
                "schlagrichtung": "horizontal", "bemerkung": "neu"})).await.expect("offline create");
            let temp = created["id"].as_i64().unwrap();
            assert!(temp < 0);

            repo::soft_delete(&db, spec(), temp).await.expect("delete offline create");
            assert!(repo::get(&db, spec(), temp).await.is_err());
            assert!(get_state(&db, TABLE, temp).await.unwrap().is_none());
            assert!(take_creates(&db, spec()).await.unwrap().is_empty());
            assert!(take_pending(&db, TABLE).await.unwrap().is_empty());
        });
    }

    // ------------------------------------------- Untersuchungsstelle and media

    const STELLE: &str = domain_service::STELLE_TABLE;
    const MEDIA: &str = domain_service::MEDIA_TABLE;

    fn stelle_spec() -> DomainResource { domain_service::resource("Untersuchungsstelle").unwrap() }
    fn media_spec() -> DomainResource { domain_service::resource("Media").unwrap() }

    /// Id of the Bauwerk all test records belong to.
    async fn any_bauwerk(db: &DatabaseConnection) -> i64 {
        let bauwerk = domain_service::resource("Bauwerk").unwrap();
        if let Some(row) = repo::list(db, bauwerk, Default::default()).await.unwrap().first() {
            return row["id"].as_i64().unwrap();
        }
        repo::create(db, bauwerk, json!({"name": "Brücke"})).await.unwrap()["id"].as_i64().unwrap()
    }

    async fn create_stelle(db: &DatabaseConnection, name: &str) -> i64 {
        let bauwerk = any_bauwerk(db).await;
        repo::create(db, stelle_spec(), json!({"name": name, "bauwerk": bauwerk})).await.unwrap()["id"].as_i64().unwrap()
    }

    async fn create_form(db: &DatabaseConnection, stelle: i64) -> i64 {
        repo::create(db, spec(), json!({"datum": "2026-11-22", "hammertyp": "N",
            "schlagrichtung": "horizontal", "sort_order": 1, "untersuchungsstelle": stelle}))
            .await.unwrap()["id"].as_i64().unwrap()
    }

    /// A photo added to the `bilder` of a Rückprallhammer record.
    async fn add_photo(db: &DatabaseConnection, form: i64, name: &str) -> i64 {
        repo::create_media(db, json!({"name": name, "datei": format!("local-media/{name}.jpg"),
            "model_name": "Rueckprallhammer", "model_pk": form, "media_type": "image",
            "link_field": "bilder"})).await.unwrap()["id"].as_i64().unwrap()
    }

    /// Server data: Stelle 7, record 5 at it with photo 30 as title picture.
    async fn seed_server(db: &DatabaseConnection) {
        seed(db).await;
        let bauwerk = any_bauwerk(db).await;
        repo::mirror(db, stelle_spec(), vec![json!({"id": 7, "version": 2, "name": "Pfeiler 1",
            "bemerkung": "", "bauwerk": bauwerk,
            "is_deleted": false})], false).await.unwrap();
        repo::mirror(db, media_spec(), vec![json!({"id": 30, "version": 1, "name": "Foto",
            "beschreibung": "", "hochgeladen_von": "", "hochgeladen_am": "2026-11-22T10:00:00Z",
            "zuletzt_geaendert_am": "2026-11-22T10:00:00Z", "datei": "/media/foto.jpg", "model_name": "Rueckprallhammer", "model_pk": 5,
            "media_type": "image"})], false).await.unwrap();
        let mut row = server_row("Messstelle 1", 3);
        row["bilder"] = json!([30]);
        row["titelBild"] = json!(30);
        row["untersuchungsstelle"] = json!(7);
        repo::mirror(db, spec(), vec![row], false).await.unwrap();
        assert_eq!(repo::get(db, spec(), 5).await.unwrap()["bilder"], json!([30]));
    }

    async fn status_of(db: &DatabaseConnection, table: &str, id: i64) -> Option<String> {
        get_state(db, table, id).await.unwrap().map(|s| s.sync_status)
    }

    #[test]
    fn child_creates_are_scoped_and_remap_investigations_and_pending_values() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            let building = any_bauwerk(&db).await;
            let other = repo::create(&db, domain_service::resource("Bauwerk").unwrap(),
                json!({"bezeichnung": "Other"})).await.unwrap()["id"].as_i64().unwrap();
            let core_spec = domain_service::resource("Bohrkern").unwrap();
            let probe_spec = domain_service::resource("Probe").unwrap();
            let drill_spec = domain_service::resource("Kernbohrung").unwrap();
            let chlor_spec = domain_service::resource("Chloridanalyse").unwrap();
            let core = repo::create(&db, core_spec, json!({"name": "Core"})).await.unwrap()["id"].as_i64().unwrap();
            let sample = repo::create(&db, probe_spec, json!({"probenbezeichnung": "P", "bohrkern": core,
                "bauwerk_id": building})).await.unwrap()["id"].as_i64().unwrap();
            let drill = repo::create(&db, drill_spec, json!({"bauwerk": building,
                "bohrkern": core, "datum": "2026-12-15", "sort_order": 1})).await.unwrap()["id"].as_i64().unwrap();
            let chlor = repo::create(&db, chlor_spec, json!({"bauwerk": building,
                "probe": sample, "datum": "2026-12-15", "sort_order": 1})).await.unwrap()["id"].as_i64().unwrap();
            let other_sample = repo::create(&db, probe_spec, json!({"probenbezeichnung": "Other",
                "bauwerk_id": other})).await.unwrap()["id"].as_i64().unwrap();
            assert!(take_creates_scoped(&db, drill_spec, Some(building)).await.unwrap().is_empty());
            assert!(take_creates_scoped(&db, chlor_spec, Some(building)).await.unwrap().is_empty());
            assert!(take_creates_scoped(&db, probe_spec, Some(building)).await.unwrap().is_empty());
            let cores = take_creates_scoped(&db, core_spec, Some(building)).await.unwrap();
            assert_eq!(cores.len(), 1); assert_eq!(cores[0].0, core);
            apply_creates(&db, core_spec, &[core], "OK", &[json!({"id": 71, "version": 1, "name": "Core"})], None).await.unwrap();
            assert_eq!(repo::get(&db, drill_spec, drill).await.unwrap()["bohrkern"], json!(71));
            let probes = take_creates_scoped(&db, probe_spec, Some(building)).await.unwrap();
            assert_eq!(probes.len(), 1); assert_eq!(probes[0].0, sample);
            assert_eq!(probes[0].1["bohrkern"], json!(71));
            apply_creates(&db, probe_spec, &[sample], "OK", &[json!({"id": 81, "version": 1, "probenbezeichnung": "P"})], None).await.unwrap();
            assert_eq!(repo::get(&db, chlor_spec, chlor).await.unwrap()["probe"], json!(81));
            assert_eq!(get_state(&db, probe_spec.table, other_sample).await.unwrap().unwrap().sync_status, "new");
            assert_eq!(take_creates_scoped(&db, drill_spec, Some(building)).await.unwrap()[0].1["bohrkern"], json!(71));
            assert_eq!(take_creates_scoped(&db, chlor_spec, Some(building)).await.unwrap()[0].1["probe"], json!(81));
            apply_creates(&db, chlor_spec, &[chlor], "OK", &[json!({"id": 92, "version": 1, "probe": 81})], None).await.unwrap();
            set_change(&db, chlor_spec.table, "92", "bilder", &json!([]), &json!([-2, 4])).await.unwrap();
            assert!(take_pending(&db, chlor_spec.table).await.unwrap().is_empty());
            remap_pending_references(&db, &["titelBild", "pruefbericht"], true, -2, 300).await.unwrap();
            assert_eq!(take_pending(&db, chlor_spec.table).await.unwrap()[0]["patch"][0]["new"], json!([4, 300]));
        });
    }

    #[test]
    fn everything_created_offline_reaches_the_server_in_order() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            let stelle = create_stelle(&db, "Pfeiler 1").await;
            let form = create_form(&db, stelle).await;
            let photo = add_photo(&db, form, "a").await;
            repo::update(&db, spec(), form, json!({"titelBild": photo})).await.unwrap();

            // The form waits for its Stelle, the photo for its form.
            assert!(take_creates(&db, spec()).await.unwrap().is_empty());
            assert!(take_uploads(&db).await.unwrap().is_empty());

            let sent = take_creates(&db, stelle_spec()).await.unwrap();
            assert_eq!(sent.len(), 1);
            assert!(sent[0].1.get("media").is_none());
            apply_creates(&db, stelle_spec(), &[stelle], "OK",
                &[json!({"id": 70, "version": 1, "name": "Pfeiler 1"})], None).await.unwrap();
            assert_eq!(status_of(&db, STELLE, 70).await.as_deref(), Some("synced"));

            let sent = take_creates(&db, spec()).await.unwrap();
            assert_eq!(sent[0].1["untersuchungsstelle"], json!(70));
            assert!(sent[0].1.get("titelBild").is_none() && sent[0].1.get("bilder").is_none());
            apply_creates(&db, spec(), &[form], "OK", &[json!({"id": 50, "version": 1,
                "datum": "2026-11-22", "hammertyp": "N", "schlagrichtung": "horizontal", "sort_order": 1,
                "untersuchungsstelle": 70, "titelBild": null, "bilder": []})], None).await.unwrap();
            // The title picture is not uploaded yet: kept locally, not sent.
            assert_eq!(repo::get(&db, spec(), 50).await.unwrap()["titelBild"], json!(photo));
            assert_eq!(status_of(&db, TABLE, 50).await.as_deref(), Some("pending"));
            assert!(take_pending(&db, TABLE).await.unwrap().is_empty());

            let uploads = take_uploads(&db).await.unwrap();
            assert_eq!(uploads.len(), 1);
            assert_eq!(uploads[0]["linkField"], json!("bilder"));
            assert_eq!(uploads[0]["record"]["model_pk"], json!(50));
            assert!(uploads[0]["clientUuid"].is_string());
            apply_creates(&db, media_spec(), &[photo], "OK", &[json!({"id": 300, "version": 1,
                "name": "a", "datei": "/media/a.jpg", "media_type": "image",
                "model_name": "Rueckprallhammer", "model_pk": 50})], None).await.unwrap();

            let media = repo::get(&db, media_spec(), 300).await.unwrap();
            assert_eq!(media["datei"], json!("local-media/a.jpg"));
            let row = repo::get(&db, spec(), 50).await.unwrap();
            assert_eq!((&row["bilder"], &row["titelBild"]), (&json!([300]), &json!(300)));
            assert_eq!(take_pending(&db, TABLE).await.unwrap(), vec![json!({"id": 50, "patch": [
                {"field": "titelBild", "base": null, "new": 300}]})]);
            assert!(take_uploads(&db).await.unwrap().is_empty());
        });
    }

    #[test]
    fn failed_upload_is_repeated_with_the_same_uuid_and_others_stay_untouched() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed_server(&db).await;
            let (a, b) = (add_photo(&db, 5, "a").await, add_photo(&db, 5, "b").await);
            let first = take_uploads(&db).await.unwrap();
            assert_eq!(first.len(), 2);
            apply_creates(&db, media_spec(), &[a], "FAILED", &[], Some("HTTP 500".into())).await.unwrap();
            apply_creates(&db, media_spec(), &[b], "OK",
                &[json!({"id": 31, "version": 1, "name": "b"})], None).await.unwrap();
            let again = take_uploads(&db).await.unwrap();
            assert_eq!(again.len(), 1);
            assert_eq!(again[0]["clientUuid"], first[0]["clientUuid"]);
            // A download of the form keeps the photo that is not uploaded yet.
            let mut row = server_row("vom Server", 4);
            row["bilder"] = json!([30, 31]);
            repo::mirror(&db, spec(), vec![row], false).await.unwrap();
            let mut ids: Vec<i64> = repo::get(&db, spec(), 5).await.unwrap()["bilder"].as_array().unwrap()
                .iter().filter_map(Value::as_i64).collect();
            ids.sort();
            assert_eq!(ids, vec![a, 30, 31]);
        });
    }

    #[test]
    fn upload_finished_on_the_server_and_downloaded_before_the_retry_is_stored_once() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed_server(&db).await;
            let a = add_photo(&db, 5, "a").await;
            take_uploads(&db).await.unwrap();
            let row = json!({"id": 31, "version": 1, "name": "a", "datei": "/media/a.jpg",
                "beschreibung": "", "hochgeladen_von": "", "hochgeladen_am": "2026-11-22T10:00:00Z",
                "zuletzt_geaendert_am": "2026-11-22T10:00:00Z", "model_name": "Rueckprallhammer",
                "model_pk": 5, "media_type": "image"});
            repo::mirror(&db, media_spec(), vec![row.clone()], false).await.unwrap();
            apply_creates(&db, media_spec(), &[a], "OK", &[row], None).await.unwrap();
            assert_eq!(repo::get(&db, media_spec(), 31).await.unwrap()["datei"], json!("local-media/a.jpg"));
            assert_eq!(repo::list(&db, media_spec(), Default::default()).await.unwrap().len(), 2);
        });
    }

    #[test]
    fn stelle_and_media_edits_are_sent_as_patches() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed_server(&db).await;
            repo::update(&db, stelle_spec(), 7, json!({"name": "Pfeiler 2"})).await.unwrap();
            repo::update(&db, media_spec(), 30, json!({"beschreibung": "Riss"})).await.unwrap();
            assert_eq!(take_pending(&db, STELLE).await.unwrap(), vec![json!({"id": 7, "patch": [
                {"field": "name", "base": "Pfeiler 1", "new": "Pfeiler 2"}]})]);
            let patch = take_pending(&db, MEDIA).await.unwrap();
            assert_eq!(patch[0]["patch"][0]["field"], json!("beschreibung"));
            // Downloads keep both.
            let result = repo::mirror(&db, stelle_spec(), vec![json!({"id": 7, "name": "X", "version": 3})], false).await.unwrap();
            assert_eq!(result.skipped.len(), 1);
            let result = repo::mirror(&db, media_spec(), vec![json!({"id": 30, "name": "X", "version": 3})], false).await.unwrap();
            assert_eq!(result.skipped.len(), 1);
        });
    }

    #[test]
    fn media_deleted_offline_is_hidden_until_the_server_deleted_it() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed_server(&db).await;
            assert!(repo::delete_media_offline(&db, 30).await.unwrap().is_empty());
            let row = repo::get(&db, spec(), 5).await.unwrap();
            assert_eq!((&row["bilder"], &row["titelBild"]), (&json!([]), &Value::Null));
            assert!(repo::list(&db, media_spec(), Default::default()).await.unwrap().is_empty());
            // The server clears the title picture itself when it deletes the photo.
            assert!(rows(&db).await.is_empty());
            assert_eq!(pending_deletes(&db, MEDIA).await.unwrap(), vec![30]);
            // A download does not bring it back.
            let result = repo::mirror(&db, media_spec(), vec![json!({"id": 30, "name": "Foto"})], false).await.unwrap();
            assert_eq!(result.written, 0);
            let mut server = server_row("Messstelle 1", 3);
            server["bilder"] = json!([30]);
            server["titelBild"] = json!(30);
            repo::mirror(&db, spec(), vec![server], false).await.unwrap();
            let row = repo::get(&db, spec(), 5).await.unwrap();
            assert_eq!((&row["bilder"], &row["titelBild"]), (&json!([]), &Value::Null));
            // After the server deleted it.
            assert_eq!(repo::delete(&db, media_spec(), 30).await.unwrap(), vec!["/media/foto.jpg".to_string()]);
            assert!(pending_deletes(&db, MEDIA).await.unwrap().is_empty());
            assert_eq!(status_of(&db, MEDIA, 30).await, None);
        });
    }

    #[test]
    fn unsent_title_picture_change_to_a_deleted_photo_is_dropped() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed_server(&db).await;
            let a = add_photo(&db, 5, "a").await;
            edit(&db, json!({"titelBild": a})).await;
            assert!(take_pending(&db, TABLE).await.unwrap().is_empty());
            let files = repo::delete_media_offline(&db, a).await.unwrap();
            assert_eq!(files, vec!["local-media/a.jpg".to_string()]);
            assert_eq!(rows(&db).await, vec![("titelBild".into(), json!(30), Value::Null)]);
            // Photo 30 goes too: nothing is left to change once the server deleted it.
            repo::delete_media_offline(&db, 30).await.unwrap();
            repo::delete(&db, media_spec(), 30).await.unwrap();
            assert!(rows(&db).await.is_empty());
            assert_eq!(record_state(&db).await.sync_status, "synced");
            // Temporary ids are not used again.
            assert_eq!(add_photo(&db, 5, "b").await, a - 1);
        });
    }

    #[test]
    fn stelle_deleted_offline_takes_its_investigations_along() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed_server(&db).await;
            let new_form = create_form(&db, 7).await;
            let photo = add_photo(&db, new_form, "a").await;
            let files = repo::soft_delete(&db, stelle_spec(), 7).await.unwrap();
            assert_eq!(files, vec!["local-media/a.jpg".to_string()]);
            assert!(repo::list(&db, stelle_spec(), Default::default()).await.unwrap().is_empty());
            assert!(repo::list(&db, spec(), Default::default()).await.unwrap().is_empty());
            assert!(repo::get(&db, media_spec(), photo).await.is_err());
            assert!(take_creates(&db, spec()).await.unwrap().is_empty());
            let op = json!([{"field": "is_deleted", "base": false, "new": true}]);
            assert_eq!(take_pending(&db, TABLE).await.unwrap(), vec![json!({"id": 5, "patch": op})]);
            assert_eq!(take_pending(&db, STELLE).await.unwrap(), vec![json!({"id": 7, "patch": op})]);
        });
    }

    #[test]
    fn deleting_an_unsent_stelle_removes_everything_at_it() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed_server(&db).await;
            let stelle = create_stelle(&db, "neu").await;
            create_form(&db, stelle).await;
            // Record 5 is on the server; it was moved to the new Stelle and deleted.
            edit(&db, json!({"untersuchungsstelle": stelle})).await;
            assert!(take_pending(&db, TABLE).await.unwrap().is_empty());
            repo::soft_delete(&db, stelle_spec(), stelle).await.unwrap();
            assert!(repo::get(&db, stelle_spec(), stelle).await.is_err());
            assert!(take_creates(&db, stelle_spec()).await.unwrap().is_empty());
            assert!(take_creates(&db, spec()).await.unwrap().is_empty());
            assert_eq!(take_pending(&db, TABLE).await.unwrap(), vec![json!({"id": 5, "patch": [
                {"field": "is_deleted", "base": false, "new": true}]})]);
        });
    }

    #[test]
    fn stelle_deleted_online_is_removed_with_its_investigations() {
        tauri::async_runtime::block_on(async {
            let db = test_db().await;
            seed_server(&db).await;
            repo::delete(&db, stelle_spec(), 7).await.unwrap();
            assert!(repo::get(&db, stelle_spec(), 7).await.is_err());
            assert!(repo::get(&db, spec(), 5).await.is_err());
        });
    }
}
