//! Dashboard projections through SeaORM entity finders.
//! This repository never modifies local domain records or performs synchronization.
use std::collections::{HashMap, HashSet};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait,
    IntoActiveModel, QueryFilter, Set, TransactionTrait,
};
use serde::Serialize;
use serde_json::{json, Map, Value};
use crate::entities::{
    assetverwaltung_bauwerk as bauwerk,
    assetverwaltung_bauwerk_projekt as bauwerk_projekt,
    client_record_state as record_state,
    client_sync_changes as changes,
    client_sync_conflicts as conflicts,
    client_dashboard_bauwerk_baseline as baseline,
    client_dashboard_available_bauwerk as available,
    client_dashboard_recent_bauwerk as recent,
    client_dashboard_meta as meta,
};

const BAUWERK_TABLE: &str = "assetverwaltung_bauwerk";
fn timestamp() -> String { chrono::Utc::now().to_rfc3339() }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardBauwerk {
    pub id: i64,
    pub bezeichnung: String,
    pub bauwerksnummer: String,
    pub archived: bool,
    pub projekt_ids: Vec<i64>,
    pub sync_status: String,
    pub server_update_available: bool,
    pub has_baseline: bool,
    pub last_opened_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableBauwerk {
    pub id: i64,
    pub bezeichnung: String,
    pub bauwerksnummer: String,
    pub archived: bool,
    pub projekt_ids: Vec<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSnapshot {
    pub bauwerke: Vec<DashboardBauwerk>,
    pub available: Vec<AvailableBauwerk>,
    pub last_server_check: Option<String>,
}

/// Compare only Bauwerk and project association fields supported by the current
/// Django response. Investigation revision tracking needs a future API contract.
fn server_snapshot(row: &Value) -> Result<String, String> {
    let record = row.as_object().ok_or("Bauwerk must be an object")?;
    let mut fields = Map::new();
    for name in ["bezeichnung", "archived", "beschreibung", "strasse", "bauweise",
                 "bauwerksnummer", "bauwerkstyp", "bemerkung"] {
        fields.insert(name.into(), record.get(name).cloned().unwrap_or(Value::Null));
    }
    let mut projects: Vec<i64> = record.get("projekt")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    projects.sort_unstable();
    projects.dedup();
    fields.insert("projekt".into(), json!(projects));
    serde_json::to_string(&fields).map_err(|e| e.to_string())
}

fn local_snapshot(item: &bauwerk::Model, projects: &[i64]) -> Result<String, String> {
    server_snapshot(&json!({
        "bezeichnung": item.bezeichnung, "archived": item.archived,
        "beschreibung": item.beschreibung, "strasse": item.strasse,
        "bauweise": item.bauweise, "bauwerksnummer": item.bauwerksnummer,
        "bauwerkstyp": item.bauwerkstyp, "bemerkung": item.bemerkung,
        "projekt": projects,
    }))
}

/// (record id, bauwerk id) of all records of a synced form table.
/// `table` comes from the fixed SYNCED_TABLES list, never from user input.
async fn record_bauwerke(db: &DatabaseConnection, table: &str) -> Result<Vec<(i64, i64)>, String> {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let rows = db.query_all_raw(Statement::from_string(DbBackend::Sqlite,
        format!("SELECT \"id\", \"bauwerk_id\" FROM \"{table}\" WHERE \"bauwerk_id\" IS NOT NULL")))
        .await.map_err(|e| e.to_string())?;
    rows.iter().map(|row| Ok((
        row.try_get::<i64>("", "id").map_err(|e| e.to_string())?,
        row.try_get::<i64>("", "bauwerk_id").map_err(|e| e.to_string())?,
    ))).collect()
}

/// Building ownership for queue selection; Bohrkern ownership is derived from its relations.
pub(crate) async fn sync_record_owners(db: &DatabaseConnection, table: &str) -> Result<Vec<(i64, i64)>, String> {
    if !crate::services::domain_service::SYNCED_TABLES.contains(&table) {
        return Err("Unsupported synchronization table".into());
    }
    let owners = if table == crate::services::domain_service::STELLE_TABLE {
            crate::entities::bauwerksdiagnostik_untersuchungsstelle::Entity::find()
                .all(db).await.map_err(|e| e.to_string())?.into_iter()
                .map(|row| (row.id, row.bauwerk_id)).collect::<Vec<_>>()
        } else if table == crate::services::domain_service::BOHRKERN_TABLE {
            use crate::entities::{bauwerksdiagnostik_kernbohrung as drilling, bauwerksdiagnostik_probe as probe};
            let mut pairs: Vec<(i64, i64)> = drilling::Entity::find().all(db).await.map_err(|e| e.to_string())?
                .into_iter().filter_map(|row| row.bohrkern_id.zip(row.bauwerk_id)).collect();
            pairs.extend(probe::Entity::find().all(db).await.map_err(|e| e.to_string())?
                .into_iter().filter_map(|row| row.bohrkern_id.zip(row.bauwerk_id_id)));
            pairs
        } else if table == crate::services::domain_service::PROBE_TABLE {
            use crate::entities::{bauwerksdiagnostik_probe as probe, bauwerksdiagnostik_chloridanalyse as chloride,
                bauwerksdiagnostik_druckfestigkeitspruefung as pressure};
            let mut pairs: Vec<(i64, i64)> = probe::Entity::find().all(db).await.map_err(|e| e.to_string())?
                .into_iter().filter_map(|row| row.bauwerk_id_id.map(|building| (row.id, building))).collect();
            pairs.extend(chloride::Entity::find().all(db).await.map_err(|e| e.to_string())?
                .into_iter().filter_map(|row| row.probe_id.zip(row.bauwerk_id)));
            pairs.extend(pressure::Entity::find().all(db).await.map_err(|e| e.to_string())?
                .into_iter().filter_map(|row| row.probe_id.zip(row.bauwerk_id)));
            pairs
        } else if table == crate::services::domain_service::MEDIA_TABLE {
            crate::entities::bauwerksdiagnostik_media::Entity::find().all(db).await.map_err(|e| e.to_string())?
                .into_iter().filter_map(|row| row.bauwerk_id.map(|building| (row.id, building))).collect()
        } else { record_bauwerke(db, table).await? };
    Ok(owners)
}

pub async fn snapshot(db: &DatabaseConnection) -> Result<DashboardSnapshot, String> {
    // Load complete entities: adding a field never requires adjusting SELECT lists.
    let items = bauwerk::Entity::find().all(db).await.map_err(|e| e.to_string())?;
    let links = bauwerk_projekt::Entity::find().all(db).await.map_err(|e| e.to_string())?;
    let states = record_state::Entity::find()
        .filter(record_state::Column::EntityTable.eq(BAUWERK_TABLE))
        .all(db).await.map_err(|e| e.to_string())?;
    let unresolved = conflicts::Entity::find()
        .filter(conflicts::Column::EntityTable.eq(BAUWERK_TABLE))
        .filter(conflicts::Column::Status.eq("unresolved"))
        .all(db).await.map_err(|e| e.to_string())?;
    let baselines = baseline::Entity::find().all(db).await.map_err(|e| e.to_string())?;
    let last_opened = recent::Entity::find().all(db).await.map_err(|e| e.to_string())?;
    let remote = available::Entity::find().all(db).await.map_err(|e| e.to_string())?;
    let last_server_check = meta::Entity::find_by_id("last_server_check".to_string())
        .one(db).await.map_err(|e| e.to_string())?.map(|item| item.value);
    // Per synced form table: Bauwerke with offline changes not yet sent
    // (client_sync_changes), records created or deleted offline (status "new"/"deleted"), or open
    // conflicts from the last sync.
    let mut offline_changed: HashSet<i64> = HashSet::new();
    let mut sync_conflicts: HashSet<i64> = HashSet::new();
    let local_tables = crate::services::domain_service::SYNCED_TABLES.iter().copied();
    for table in local_tables {
        let mut changed: HashSet<String> = changes::Entity::find()
            .filter(changes::Column::TableName.eq(table))
            .all(db).await.map_err(|e| e.to_string())?
            .into_iter().map(|row| row.row_pk).collect();
        changed.extend(record_state::Entity::find()
            .filter(record_state::Column::EntityTable.eq(table))
            .filter(record_state::Column::SyncStatus.is_in(["new", "deleted"]))
            .all(db).await.map_err(|e| e.to_string())?
            .into_iter().map(|row| row.local_pk));
        let conflicting: HashSet<String> = conflicts::Entity::find()
            .filter(conflicts::Column::EntityTable.eq(table))
            .filter(conflicts::Column::Status.eq("unresolved"))
            .all(db).await.map_err(|e| e.to_string())?
            .into_iter().map(|row| row.local_pk).collect();
        if changed.is_empty() && conflicting.is_empty() { continue; }
        let owners = sync_record_owners(db, table).await?;
        for (id, bauwerk_id) in owners {
            let pk = id.to_string();
            if changed.contains(&pk) { offline_changed.insert(bauwerk_id); }
            if conflicting.contains(&pk) { sync_conflicts.insert(bauwerk_id); }
        }
    }

    let mut projects: HashMap<i64, Vec<i64>> = HashMap::new();
    for link in links { projects.entry(link.bauwerk_id).or_default().push(link.projekt_id); }
    for ids in projects.values_mut() { ids.sort_unstable(); ids.dedup(); }
    let state_map: HashMap<String, record_state::Model> = states.into_iter()
        .map(|s| (s.local_pk.clone(), s)).collect();
    let conflict_ids: HashSet<String> = unresolved.into_iter().map(|c| c.local_pk).collect();
    let baseline_map: HashMap<i64, baseline::Model> = baselines.into_iter()
        .map(|b| (b.bauwerk_id, b)).collect();
    let recent_map: HashMap<i64, String> = last_opened.into_iter()
        .map(|b| (b.bauwerk_id, b.last_opened_at)).collect();

    let mut bauwerke = Vec::new();
    for item in items {
        let id = item.id;
        let saved = baseline_map.get(&id);
        let local_diff = saved.map(|b| local_snapshot(&item, projects.get(&id).map(Vec::as_slice).unwrap_or(&[]))
            .map(|current| current != b.server_snapshot_json)).transpose()?.unwrap_or(false);
        let pending = state_map.get(&id.to_string()).is_some_and(|s| s.sync_status != "synced")
            || offline_changed.contains(&id);
        let conflict = conflict_ids.contains(&id.to_string()) || sync_conflicts.contains(&id);
        let sync_status = if conflict { "conflict" }
            else if saved.is_none() || local_diff || pending { "unsynced" }
            else { "synced" };
        bauwerke.push(DashboardBauwerk {
            id, bezeichnung: item.bezeichnung, bauwerksnummer: item.bauwerksnummer,
            archived: item.archived, projekt_ids: projects.remove(&id).unwrap_or_default(),
            sync_status: sync_status.to_owned(),
            server_update_available: saved.is_some_and(|b| b.server_update_available),
            has_baseline: saved.is_some(),
            last_opened_at: recent_map.get(&id).cloned(),
        });
    }
    bauwerke.sort_by(|a, b| b.last_opened_at.cmp(&a.last_opened_at)
        .then_with(|| a.bezeichnung.to_lowercase().cmp(&b.bezeichnung.to_lowercase())));
    let mut available_rows = remote.into_iter().map(|r| AvailableBauwerk {
        id: r.bauwerk_id, bezeichnung: r.bezeichnung,
        bauwerksnummer: r.bauwerksnummer.unwrap_or_default(),
        archived: r.archived,
        projekt_ids: serde_json::from_str(&r.projekte_json).unwrap_or_default(),
    }).collect::<Vec<_>>();
    available_rows.sort_by(|a, b| a.bezeichnung.to_lowercase().cmp(&b.bezeichnung.to_lowercase()));
    Ok(DashboardSnapshot { bauwerke, available: available_rows, last_server_check })
}

/// Store a baseline only if the downloaded server data equals the local copy.
/// This prevents declaring an already locally edited Bauwerk "synced".
pub async fn record_baselines(db: &DatabaseConnection, incoming: Vec<Value>) -> Result<usize, String> {
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let mut recorded = 0;
    for obj in incoming {
        let id = obj["id"].as_i64().ok_or("Bauwerk missing id")?;
        let existing = baseline::Entity::find_by_id(id).one(&txn).await.map_err(|e| e.to_string())?;
        let Some(local) = bauwerk::Entity::find_by_id(id).one(&txn).await.map_err(|e| e.to_string())? else { continue; };
        let links = bauwerk_projekt::Entity::find()
            .filter(bauwerk_projekt::Column::BauwerkId.eq(id))
            .all(&txn).await.map_err(|e| e.to_string())?;
        let ids = links.iter().map(|l| l.projekt_id).collect::<Vec<_>>();
        if local_snapshot(&local, &ids)? != server_snapshot(&obj)? { continue; }
        // An existing record explicitly marked as pending must not be reclassified.
        if record_state::Entity::find_by_id((BAUWERK_TABLE.to_string(), id.to_string()))
            .one(&txn).await.map_err(|e| e.to_string())?
            .is_some_and(|s| s.sync_status != "synced") { continue; }
        if let Some(existing) = existing {
            // Downloaded again (e.g. after "Synchronisieren"): the local copy is the
            // current server state, so the stored baseline is refreshed.
            let mut active = existing.into_active_model();
            active.server_snapshot_json = Set(server_snapshot(&obj)?);
            active.downloaded_at = Set(timestamp());
            active.server_update_available = Set(false);
            active.seen_at = Set(Some(timestamp()));
            active.update(&txn).await.map_err(|e| e.to_string())?;
        } else {
            baseline::ActiveModel {
                bauwerk_id: Set(id), server_snapshot_json: Set(server_snapshot(&obj)?),
                downloaded_at: Set(timestamp()), last_checked_at: Set(None),
                server_update_available: Set(false), seen_at: Set(Some(timestamp())),
            }.insert(&txn).await.map_err(|e| e.to_string())?;
        }
        recorded += 1;
    }
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(recorded)
}

/// Compare server catalog to the last downloaded baseline; no domain writes.
pub async fn record_server_check(db: &DatabaseConnection, incoming: Vec<Value>) -> Result<(), String> {
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let local = bauwerk::Entity::find().all(&txn).await.map_err(|e| e.to_string())?;
    let local_ids: HashSet<i64> = local.into_iter().map(|r| r.id).collect();
    let baselines = baseline::Entity::find().all(&txn).await.map_err(|e| e.to_string())?;
    let baseline_map: HashMap<i64, baseline::Model> = baselines.into_iter()
        .map(|b| (b.bauwerk_id, b)).collect();
    // Rebuild server-only catalog, removing entries no longer returned by Django.
    available::Entity::delete_many().exec(&txn).await.map_err(|e| e.to_string())?;
    for obj in incoming {
        let id = obj["id"].as_i64().ok_or("Bauwerk missing id")?;
        if let Some(previous) = baseline_map.get(&id) {
            let mut update = previous.clone().into_active_model();
            update.server_update_available = Set(previous.server_snapshot_json != server_snapshot(&obj)?);
            update.last_checked_at = Set(Some(timestamp()));
            update.update(&txn).await.map_err(|e| e.to_string())?;
        } else if !local_ids.contains(&id) {
            let projects = obj.get("projekt").cloned().unwrap_or(json!([]));
            available::ActiveModel {
                bauwerk_id: Set(id),
                bezeichnung: Set(obj["bezeichnung"].as_str().unwrap_or("Ohne Bezeichnung").to_string()),
                bauwerksnummer: Set(obj["bauwerksnummer"].as_str().map(str::to_string)),
                archived: Set(obj["archived"].as_bool().unwrap_or(false)),
                projekte_json: Set(projects.to_string()),
                last_seen_at: Set(timestamp()),
            }.insert(&txn).await.map_err(|e| e.to_string())?;
        }
    }
    let now = timestamp();
    match meta::Entity::find_by_id("last_server_check".to_string())
        .one(&txn).await.map_err(|e| e.to_string())? {
        Some(existing) => {
            let mut update = existing.into_active_model();
            update.value = Set(now);
            update.update(&txn).await.map_err(|e| e.to_string())?;
        }
        None => {
            meta::ActiveModel { key: Set("last_server_check".to_string()), value: Set(now) }
                .insert(&txn).await.map_err(|e| e.to_string())?;
        }
    }
    txn.commit().await.map_err(|e| e.to_string())
}

pub async fn record_opened(db: &DatabaseConnection, id: i64) -> Result<(), String> {
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    if bauwerk::Entity::find_by_id(id).one(&txn).await.map_err(|e| e.to_string())?.is_none() {
        return Err(format!("Local Bauwerk {id} not found"));
    }
    match recent::Entity::find_by_id(id).one(&txn).await.map_err(|e| e.to_string())? {
        Some(existing) => {
            let mut update = existing.into_active_model();
            update.last_opened_at = Set(timestamp());
            update.update(&txn).await.map_err(|e| e.to_string())?;
        }
        None => {
            recent::ActiveModel { bauwerk_id: Set(id), last_opened_at: Set(timestamp()) }
                .insert(&txn).await.map_err(|e| e.to_string())?;
        }
    }
    txn.commit().await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use sea_orm::SqlxSqliteConnector;

    fn remote(id: i64, name: &str) -> Value {
        json!({
            "id": id, "bezeichnung": name, "archived": false,
            "beschreibung": "", "strasse": "", "bauweise": "Stahlbeton",
            "bauwerksnummer": "DEMO-01", "bauwerkstyp": null, "bemerkung": null,
            "projekt": [],
        })
    }

    #[test]
    fn snapshot_canonicalizes_project_order() {
        let mut original = remote(1, "Demo");
        original["projekt"] = json!([4, 1]);
        let mut reordered = original.clone();
        reordered["projekt"] = json!([1, 4]);
        assert_eq!(server_snapshot(&original).unwrap(), server_snapshot(&reordered).unwrap());
    }

    #[test]
    fn read_only_server_checks_preserve_local_bauwerke() {
        tauri::async_runtime::block_on(async {
            let pool = SqlitePoolOptions::new().max_connections(1)
                .connect_with(SqliteConnectOptions::new().in_memory(true))
                .await.expect("test sqlite");
            sqlx::migrate!("./migrations").run(&pool).await.expect("migrations");
            let db = SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            bauwerk::ActiveModel {
                id: Set(1), bezeichnung: Set("Demo".into()), archived: Set(false),
                beschreibung: Set("".into()), strasse: Set("".into()),
                bauweise: Set("Stahlbeton".into()), bauwerksnummer: Set("DEMO-01".into()),
                bauwerkstyp: Set(None), bemerkung: Set(None),
            }.insert(&db).await.expect("local Bauwerk");

            assert_eq!(record_baselines(&db, vec![remote(1, "Demo")]).await.unwrap(), 1);
            let first = snapshot(&db).await.unwrap();
            assert_eq!(first.bauwerke[0].sync_status, "synced");

            // Django now advertises a newer version plus another Bauwerk.
            record_server_check(&db, vec![remote(1, "Demo changed"), remote(2, "New remote")])
                .await.expect("comparison check");
            let second = snapshot(&db).await.unwrap();
            assert!(second.bauwerke[0].server_update_available);
            assert_eq!(second.available.len(), 1);
            assert_eq!(second.available[0].id, 2);
            let unchanged = bauwerk::Entity::find_by_id(1).one(&db).await.unwrap().unwrap();
            assert_eq!(unchanged.bezeichnung, "Demo");

            // Local edits remain distinguishable even when an update is available.
            let mut edited = unchanged.into_active_model();
            edited.bezeichnung = Set("Local edit".into());
            edited.update(&db).await.unwrap();
            let third = snapshot(&db).await.unwrap();
            assert_eq!(third.bauwerke[0].sync_status, "unsynced");
            assert!(third.bauwerke[0].server_update_available);

            record_opened(&db, 1).await.unwrap();
            assert!(snapshot(&db).await.unwrap().bauwerke[0].last_opened_at.is_some());
        });
    }

    #[test]
    fn downloading_again_refreshes_baseline() {
        tauri::async_runtime::block_on(async {
            let pool = SqlitePoolOptions::new().max_connections(1)
                .connect_with(SqliteConnectOptions::new().in_memory(true))
                .await.expect("test sqlite");
            sqlx::migrate!("./migrations").run(&pool).await.expect("migrations");
            let db = SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            bauwerk::ActiveModel {
                id: Set(1), bezeichnung: Set("Demo".into()), archived: Set(false),
                beschreibung: Set("".into()), strasse: Set("".into()),
                bauweise: Set("Stahlbeton".into()), bauwerksnummer: Set("DEMO-01".into()),
                bauwerkstyp: Set(None), bemerkung: Set(None),
            }.insert(&db).await.expect("local Bauwerk");
            record_baselines(&db, vec![remote(1, "Demo")]).await.unwrap();
            record_server_check(&db, vec![remote(1, "Neu")]).await.unwrap();
            assert!(snapshot(&db).await.unwrap().bauwerke[0].server_update_available);

            // The download wrote the new server values locally, then records the baseline again.
            let mut local = bauwerk::Entity::find_by_id(1).one(&db).await.unwrap().unwrap().into_active_model();
            local.bezeichnung = Set("Neu".into());
            local.update(&db).await.unwrap();
            assert_eq!(record_baselines(&db, vec![remote(1, "Neu")]).await.unwrap(), 1);
            let after = snapshot(&db).await.unwrap();
            assert!(!after.bauwerke[0].server_update_available);
            assert_eq!(after.bauwerke[0].sync_status, "synced");
        });
    }

    #[test]
    fn offline_rueckprallhammer_change_marks_bauwerk_unsynced() {
        tauri::async_runtime::block_on(async {
            let pool = SqlitePoolOptions::new().max_connections(1)
                .connect_with(SqliteConnectOptions::new().in_memory(true))
                .await.expect("test sqlite");
            sqlx::migrate!("./migrations").run(&pool).await.expect("migrations");
            let db = SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            bauwerk::ActiveModel {
                id: Set(1), bezeichnung: Set("Demo".into()), archived: Set(false),
                beschreibung: Set("".into()), strasse: Set("".into()),
                bauweise: Set("Stahlbeton".into()), bauwerksnummer: Set("DEMO-01".into()),
                bauwerkstyp: Set(None), bemerkung: Set(None),
            }.insert(&db).await.expect("local Bauwerk");
            record_baselines(&db, vec![remote(1, "Demo")]).await.unwrap();
            let spec = crate::services::domain_service::resource("Rueckprallhammer").unwrap();
            crate::repositories::domain_repository::import(&db, spec, vec![json!({
                "id": 7, "version": 1, "datum": "2026-10-31", "bemerkung": "alt", "sort_order": 1,
                "hammertyp": "N", "schlagrichtung": "horizontal", "bauwerk": 1,
            })]).await.unwrap();
            assert_eq!(snapshot(&db).await.unwrap().bauwerke[0].sync_status, "synced");

            let mut row = crate::repositories::domain_repository::get(&db, spec, 7).await.unwrap();
            row["bemerkung"] = json!("offline geändert");
            crate::repositories::domain_repository::update(&db, spec, 7, row).await.unwrap();
            assert_eq!(snapshot(&db).await.unwrap().bauwerke[0].sync_status, "unsynced");

            // The sync reports a conflict: the Bauwerk shows "Konflikt", not "synchronisiert".
            let sent = crate::repositories::sync_repository::take_pending(
                &db, "bauwerksdiagnostik_rueckprallhammer").await.unwrap();
            crate::repositories::sync_repository::apply_response(&db, spec, "CONFLICT", &json!({
                "status": "CONFLICT", "saved": [],
                "conflicts": [{"id": 7, "version": 2,
                    "conflicts": [{"field": "bemerkung", "server_value": "vom Server"}]}]}), &sent)
                .await.unwrap();
            assert_eq!(snapshot(&db).await.unwrap().bauwerke[0].sync_status, "conflict");
        });
    }

    #[test]
    fn offline_stelle_saving_keeps_parent_identity_and_dashboard_pending() {
        tauri::async_runtime::block_on(async {
            use crate::{repositories::domain_repository as domain, services::domain_service};
            use crate::entities::{client_sync_outbox as outbox, client_record_state as state};
            let pool = SqlitePoolOptions::new().max_connections(1)
                .connect_with(SqliteConnectOptions::new().in_memory(true).foreign_keys(true))
                .await.unwrap();
            sqlx::migrate!("./migrations").run(&pool).await.unwrap();
            let db = SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            let project_spec = domain_service::resource("Projekt").unwrap();
            let building_spec = domain_service::resource("Bauwerk").unwrap();
            let point = domain_service::resource("Untersuchungsstelle").unwrap();
            let method = domain_service::resource("Kernbohrung").unwrap();
            let project = domain::create(&db, project_spec, json!({
                "name":"Testprojekt","projektnummer":"T-1","bezeichnung":"Test"
            })).await.unwrap();
            let building = domain::create(&db, building_spec, json!({
                "bezeichnung":"Demo", "projekt":[project["id"]]
            })).await.unwrap();
            let b = building["id"].as_i64().unwrap();
            let p = project["id"].as_i64().unwrap();
            assert_eq!(record_baselines(&db, vec![building]).await.unwrap(), 1);
            let server = json!({"id":42,"name":"Serverpunkt","bemerkung":"", "bauwerk":b,"projekt":p,"media":[]});
            domain::mirror_diagnostic_save(&db, point, vec![server.clone()], true).await.unwrap();
            assert_eq!(snapshot(&db).await.unwrap().bauwerke[0].sync_status, "synced");
            domain::update(&db, point, 42, json!({"bemerkung":"offline bearbeitet"})).await.unwrap();
            assert_eq!(snapshot(&db).await.unwrap().bauwerke[0].sync_status, "unsynced");
            let mirrored = domain::mirror(&db, point, vec![server], false).await.unwrap();
            assert_eq!(mirrored.written, 0);
            assert_eq!(domain::get(&db, point, 42).await.unwrap()["bemerkung"], "offline bearbeitet");
            let payload = domain_service::prepare_for_save(&db, point,
                json!({"name":"Lokaler Punkt","bemerkung":"", "bauwerk":b,"projekt":p}), true).await.unwrap();
            let created = domain::create(&db, point, payload).await.unwrap();
            let local_id = created["id"].as_i64().unwrap();
            assert!(local_id < 0);
            assert_eq!(state::Entity::find_by_id((point.table.to_string(), local_id.to_string()))
                .one(&db).await.unwrap().unwrap().sync_status, "new");
            assert_eq!(outbox::Entity::find().filter(outbox::Column::EntityTable.eq(point.table))
                .all(&db).await.unwrap().len(), 1);
            domain::update(&db, point, local_id, json!({"name":"Neuer Name"})).await.unwrap();
            assert_eq!(domain::get(&db, point, local_id).await.unwrap()["name"], "Neuer Name");
            let payload = domain_service::prepare_for_save(&db, method, json!({
                "bauwerk":b, "projekt":p, "untersuchungsstelle":local_id,
                "datum":"2026-12-07","bemerkung":"Messung","kuehlung":"","verschlussmaterial":""
            }), true).await.unwrap();
            let child = domain::create(&db, method, payload).await.unwrap();
            assert!(child["id"].as_i64().unwrap() < 0);
            assert_eq!(child["untersuchungsstelle"], json!(local_id));
            assert_eq!(snapshot(&db).await.unwrap().bauwerke[0].sync_status, "unsynced");
            // Untersuchungsstelle now has a transport contract after the sync integration.
            let transport = domain_service::sync_spec(point.table).expect("Stelle sync must be supported");
            assert_eq!(transport.endpoint, "bwd/Untersuchungsstelle/sync/");
            assert_eq!(transport.create_endpoint, "bwd/Untersuchungsstelle/");
            assert!(transport.fields.contains(&"bemerkung"));
            let pending = crate::repositories::sync_repository::take_pending_for(&db, point.table, Some(42)).await.unwrap();
            assert_eq!(pending, vec![json!({"id":42, "patch":[
                {"field":"bemerkung", "base":"", "new":"offline bearbeitet"}
            ]})]);
        });
    }
}
