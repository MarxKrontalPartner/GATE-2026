//! SeaORM Entity-first persistence for the whitelisted client domain.
//!
//! Ordinary CRUD and M:N relationships use generated SeaORM entities, not
//! hand-written SELECT/INSERT/UPDATE/DELETE statements. JSON is translated at
//! the IPC boundary; adding a column to a migration and entity does not require
//! maintaining per-table SQL projection or update strings.
//!
//! Two deliberate SQLite-specific exceptions remain:
//! - PRAGMA table_info retrieves column defaults needed by the existing Django
//!   compatible generic form API, without a hardcoded list of fields.
//! - Media deletion nulls polymorphic references which are not modeled as
//!   regular foreign-key relations in the server-derived schema.

use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DbBackend,
    EntityTrait, IdenStatic, IntoActiveModel, Iterable, QueryFilter, QueryOrder,
    Statement, TransactionTrait, TryIntoModel, Value as DbValue,
};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::{entities, services::domain_service::{
    api_to_column_value, column_to_api, json_field, media_model_name, resource, sync_spec,
    DomainResource, Relation, FORM_RESOURCES, MEDIA_FOREIGN_KEYS, MEDIA_LINK_TABLES, MEDIA_TABLE, STELLE_TABLE}};

/// Subtype tables of media; they share the id of the media row.
const MEDIA_CHILD_TABLES: &[&str] = &[
    "bauwerksdiagnostik_imagemedia", "bauwerksdiagnostik_documentmedia", "bauwerksdiagnostik_messdateimedia",
];

#[derive(Clone)]
struct ColumnInfo {
    name: String,
    sql_type: String,
    not_null: bool,
    has_default: bool,
    primary_key: bool,
}

fn quote(s: &str) -> String { format!("\"{}\"", s.replace('"', "\"\"")) }
fn stmt(sql: String, args: Vec<DbValue>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Sqlite, sql, args)
}

// Schema introspection only. The field list is not maintained by developers.
async fn columns<C: ConnectionTrait>(conn: &C, table: &str) -> Result<Vec<ColumnInfo>, String> {
    let rows = conn.query_all_raw(Statement::from_string(
        DbBackend::Sqlite, format!("PRAGMA table_info({})", quote(table))
    )).await.map_err(|e| e.to_string())?;
    rows.iter().map(|row| Ok(ColumnInfo {
        name: row.try_get("", "name").map_err(|e| e.to_string())?,
        sql_type: row.try_get("", "type").map_err(|e| e.to_string())?,
        not_null: row.try_get::<i64>("", "notnull").map_err(|e| e.to_string())? != 0,
        has_default: row.try_get::<Option<String>>("", "dflt_value")
            .map_err(|e| e.to_string())?.is_some(),
        primary_key: row.try_get::<i64>("", "pk").map_err(|e| e.to_string())? != 0,
    })).collect()
}

fn default_value(col: &ColumnInfo) -> Option<Value> {
    if col.primary_key || !col.not_null || col.has_default { return None; }
    if col.name.ends_with("_id") || col.name.ends_with("_id_id") { return None; }
    if col.name == "datum" {
        return Some(Value::String(chrono::Utc::now().format("%Y-%m-%d").to_string()));
    }
    if matches!(col.name.as_str(), "hochgeladen_am" | "zuletzt_geaendert_am") {
        return Some(Value::String(chrono::Utc::now().naive_utc()
            .format("%Y-%m-%dT%H:%M:%S%.f").to_string()));
    }
    let t = col.sql_type.to_uppercase();
    if t.contains("BOOL") { Some(Value::Bool(false)) }
    else if t.contains("INT") { Some(Value::from(0)) }
    else if t.contains("REAL") || t.contains("FLOAT") { Some(Value::from(0.0)) }
    else { Some(Value::String(String::new())) }
}

// Empty Django FileFields are serialized as null. Only explicitly blankable
// text fields on Media/DocumentMedia may be converted to an empty string.
fn normalize_media_blank(table: &str, column: &str, value: Value) -> Value {
    if value.is_null() && (matches!((table, column),
        ("bauwerksdiagnostik_documentmedia", "preview" | "preview_image" | "file_format") |
        ("bauwerksdiagnostik_media", "beschreibung" | "hochgeladen_von"))) {
        Value::String(String::new())
    } else { value }
}

fn normalize(value: Value, col: &ColumnInfo) -> Result<Value, String> {
    if json_field(&col.name) { return Ok(value); }
    let t = col.sql_type.to_uppercase();
    // Django commonly sends timezone-qualified timestamps; SeaORM's DateTime
    // entity fields use chrono::NaiveDateTime (UTC without an offset).
    if t.contains("DATETIME") {
        if let Value::String(text) = &value {
            if let Ok(timestamp) = chrono::DateTime::parse_from_rfc3339(text) {
                return Ok(Value::String(timestamp.naive_utc()
                    .format("%Y-%m-%dT%H:%M:%S%.f").to_string()));
            }
        }
    }
    if value == "" && (t.contains("INT") || t.contains("REAL") || t.contains("FLOAT")) {
        return Ok(Value::Null);
    }
    if t.contains("BOOL") {
        if let Some(n) = value.as_i64() { return Ok(Value::Bool(n != 0)); }
    }
    if value.is_array() || value.is_object() {
        return Err(format!("Unsupported complex value for {}", col.name));
    }
    Ok(value)
}

// Converts Django's FK names and actual SQLite names to the model's serde keys.
// No per-entity column mapping is maintained: Column::iter() supplies the list.
async fn active_input<E, C>(conn: &C, table: &str, payload: &Map<String, Value>,
    creating: bool, importing: bool) -> Result<Value, String>
where E: EntityTrait, C: ConnectionTrait {
    let cols = columns(conn, table).await?;
    let mut out = Map::new();
    for col in E::Column::iter() {
        let db_name = col.as_str();
        let Some(info) = cols.iter().find(|c| c.name == db_name) else {
            return Err(format!("Entity/schema mismatch: {table}.{db_name}"));
        };
        if info.primary_key && creating && !importing { continue; }
        let supplied = api_to_column_value(payload, db_name).cloned()
            .or_else(|| if creating && !importing { default_value(info) } else { None });
        if let Some(v) = supplied {
            out.insert(col.json_key().to_owned(), normalize(normalize_media_blank(table, db_name, v), info)?);
        }
    }
    Ok(Value::Object(out))
}

fn entity_column<E: EntityTrait>(name: &str) -> Result<E::Column, String> {
    E::Column::iter().find(|col| col.as_str() == name)
        .ok_or_else(|| format!("Invalid entity column: {name}"))
}

fn entity_json<E: EntityTrait>(model: &E::Model) -> Result<Value, String>
where E::Model: Serialize {
    let data = serde_json::to_value(model).map_err(|e| e.to_string())?;
    let fields = data.as_object().ok_or("SeaORM model must serialize to an object")?;
    let mut out = Map::new();
    for col in E::Column::iter() {
        let val = fields.get(col.json_key()).cloned().unwrap_or(Value::Null);
        out.insert(column_to_api(col.as_str()), val);
    }
    Ok(Value::Object(out))
}

async fn find_rows<E, C>(conn: &C, filters: &[(String, Value)]) -> Result<Vec<Value>, String>
where E: EntityTrait, E::Model: Serialize, C: ConnectionTrait {
    let mut finder = E::find();
    for (name, val) in filters {
        // In a generic API the caller must not be allowed to inject a column.
        let col = entity_column::<E>(name)?;
        let arg: DbValue = match val {
            Value::Bool(v) => (*v).into(),
            Value::Number(n) => if let Some(v) = n.as_i64() { v.into() }
                else { n.as_f64().ok_or("Invalid filter number")?.into() },
            Value::String(v) => v.clone().into(),
            Value::Null => DbValue::String(None),
            _ => return Err(format!("Invalid filter value for {name}")),
        };
        finder = finder.filter(col.eq(arg));
    }
    // Soft-deleted records (offline delete, or deleted on the server) are hidden.
    if let Ok(deleted) = entity_column::<E>("is_deleted") {
        finder = finder.filter(deleted.eq(false));
    }
    if let Ok(order) = entity_column::<E>("sort_order") {
        finder = finder.order_by_asc(order);
    }
    finder = finder.order_by_asc(entity_column::<E>("id")?);
    finder.all(conn).await.map_err(|e| e.to_string())?
        .iter().map(entity_json::<E>).collect()
}

async fn find_one<E, C>(conn: &C, id: i64) -> Result<Option<Value>, String>
where E: EntityTrait, E::Model: Serialize, C: ConnectionTrait {
    let record = E::find().filter(entity_column::<E>("id")?.eq(id))
        .one(conn).await.map_err(|e| e.to_string())?;
    record.as_ref().map(entity_json::<E>).transpose()
}

// SeaORM 2.0.4's generated-ID retrieval can panic on a negative SQLite
// last_insert_rowid. We already own these primary keys, so only check the
// affected row count. The caller reads the saved record by its signed ID.
async fn insert_known_id<E, C>(conn: &C, active: E::ActiveModel) -> Result<(), String>
where E: EntityTrait, C: ConnectionTrait {
    let affected = E::insert(active).exec_without_returning(conn)
        .await.map_err(|e| e.to_string())?;
    if affected != 1 { return Err(format!("Expected one inserted row, got {affected}")); }
    Ok(())
}

async fn write_row<E, C>(conn: &C, spec: DomainResource, payload: &Value,
    update_id: Option<i64>, importing: bool) -> Result<i64, String>
where E: EntityTrait, C: ConnectionTrait,
      E::Model: Serialize + serde::de::DeserializeOwned + IntoActiveModel<E::ActiveModel>,
      E::ActiveModel: TryIntoModel<E::Model> + Send {
    let map = payload.as_object().ok_or("Expected object payload")?;
    let id_col = entity_column::<E>("id")?;
    if let Some(id) = update_id {
        let Some(existing) = E::find().filter(id_col.eq(id)).one(conn).await.map_err(|e| e.to_string())? else {
            return Err(format!("Record {id} not found"));
        };
        let provided = active_input::<E, C>(conn, spec.table, map, false, false).await?;
        if provided.as_object().is_some_and(|m| m.is_empty()) { return Ok(id); }
        // A partial update (only changed fields) is laid over the current row:
        // a SeaORM model cannot be built when a required column (e.g. `datum`)
        // is missing from the input.
        let mut merged = entity_json::<E>(&existing)?.as_object().cloned().unwrap_or_default();
        for (key, value) in map { merged.insert(key.clone(), value.clone()); }
        let fields = active_input::<E, C>(conn, spec.table, &merged, false, false).await?;
        let mut active = E::ActiveModel::from_json(fields).map_err(|e| format!("{} metadata: {e}", spec.table))?;
        active.try_set(id_col, id.into()).map_err(|e| e.to_string())?;
        active.update(conn).await.map_err(|e| e.to_string())?;
        Ok(id)
    } else {
        let explicit_id = if importing {
            Some(map.get("id").and_then(Value::as_i64).ok_or("Import requires an id")?)
        } else { None };
        if let Some(id) = explicit_id {
            // Preserve locally edited records during one-way initial import.
            if E::find().filter(id_col.eq(id)).one(conn).await.map_err(|e| e.to_string())?.is_some() {
                return Ok(id);
            }
        }
        let fields = active_input::<E, C>(conn, spec.table, map, true, importing).await?;
        let active = E::ActiveModel::from_json(fields).map_err(|e| format!("{} metadata: {e}", spec.table))?;
        if let Some(id) = explicit_id.filter(|id| *id < 0) {
            insert_known_id::<E, C>(conn, active).await?;
            return Ok(id);
        }
        let saved = active.insert(conn).await.map_err(|e| e.to_string())?;
        let id = entity_json::<E>(&saved)?["id"].as_i64().ok_or("Saved record lacks id")?;
        Ok(id)
    }
}

async fn delete_row<E, C>(conn: &C, id: i64) -> Result<(), String>
where E: EntityTrait, C: ConnectionTrait {
    let result = E::delete_many().filter(entity_column::<E>("id")?.eq(id))
        .exec(conn).await.map_err(|e| e.to_string())?;
    if result.rows_affected == 0 { return Err(format!("Record {id} not found")); }
    Ok(())
}

async fn link_ids<E, C>(conn: &C, rel: &Relation, owner_id: i64) -> Result<Vec<Value>, String>
where E: EntityTrait, E::Model: Serialize, C: ConnectionTrait {
    let list = E::find().filter(entity_column::<E>(rel.parent_key)?.eq(owner_id))
        .all(conn).await.map_err(|e| e.to_string())?;
    let target_col = entity_column::<E>(rel.target_key)?;
    list.iter().map(|item| {
        let row = serde_json::to_value(item).map_err(|e| e.to_string())?;
        row.get(target_col.json_key()).cloned().ok_or_else(|| "Missing linked target".to_owned())
    }).collect()
}

async fn write_links<E, C>(conn: &C, rel: &Relation, owner_id: i64,
    ids: &[Value], replace: bool) -> Result<(), String>
where E: EntityTrait, C: ConnectionTrait,
      E::Model: Serialize + serde::de::DeserializeOwned + IntoActiveModel<E::ActiveModel>,
      E::ActiveModel: TryIntoModel<E::Model> + Send {
    let owner_col = entity_column::<E>(rel.parent_key)?;
    let target_col = entity_column::<E>(rel.target_key)?;
    if replace {
        E::delete_many().filter(owner_col.eq(owner_id)).exec(conn)
            .await.map_err(|e| e.to_string())?;
    }
    for item in ids {
        let other_id = item.as_i64().ok_or("Expected numeric foreign key")?;
        // Avoid duplicate M:N rows, especially during repeated initial imports.
        let exists = E::find().filter(owner_col.eq(owner_id)).filter(target_col.eq(other_id))
            .one(conn).await.map_err(|e| e.to_string())?.is_some();
        if !exists {
            let mut obj = Map::new();
            obj.insert(owner_col.json_key().to_string(), Value::from(owner_id));
            obj.insert(target_col.json_key().to_string(), Value::from(other_id));
            E::ActiveModel::from_json(Value::Object(obj)).map_err(|e| e.to_string())?
                .insert(conn).await.map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

async fn delete_media_links<E, C>(conn: &C, id: i64) -> Result<(), String>
where E: EntityTrait, C: ConnectionTrait {
    E::delete_many().filter(entity_column::<E>("media_id")?.eq(id))
        .exec(conn).await.map_err(|e| e.to_string())?;
    Ok(())
}

macro_rules! with_domain {
    ($table:expr, $function:ident, $($args:expr),*) => {{
        match $table {
            "assetverwaltung_bauwerk" => $function::<entities::assetverwaltung_bauwerk::Entity, _>($($args),*).await,
            "assetverwaltung_projekt" => $function::<entities::assetverwaltung_projekt::Entity, _>($($args),*).await,
            "assetverwaltung_person" => $function::<entities::assetverwaltung_person::Entity, _>($($args),*).await,
            "assetverwaltung_firma" => $function::<entities::assetverwaltung_firma::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_untersuchungsstelle" => $function::<entities::bauwerksdiagnostik_untersuchungsstelle::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_bohrkern" => $function::<entities::bauwerksdiagnostik_bohrkern::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_probe" => $function::<entities::bauwerksdiagnostik_probe::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_material" => $function::<entities::bauwerksdiagnostik_material::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_media" => $function::<entities::bauwerksdiagnostik_media::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_rissbreitenmessung" => $function::<entities::bauwerksdiagnostik_rissbreitenmessung::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_rueckprallhammer" => $function::<entities::bauwerksdiagnostik_rueckprallhammer::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_kernbohrung" => $function::<entities::bauwerksdiagnostik_kernbohrung::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_chloridanalyse" => $function::<entities::bauwerksdiagnostik_chloridanalyse::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_druckfestigkeitspruefung" => $function::<entities::bauwerksdiagnostik_druckfestigkeitspruefung::Entity, _>($($args),*).await,
            _ => Err(format!("Unsupported domain entity {table}", table=$table)),
        }
    }};
}

macro_rules! with_join {
    ($table:expr, $function:ident, $($args:expr),*) => {{
        match $table {
            "assetverwaltung_bauwerk_projekt" => $function::<entities::assetverwaltung_bauwerk_projekt::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_untersuchungsstelle_media" => $function::<entities::bauwerksdiagnostik_untersuchungsstelle_media::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_bohrkern_fotos" => $function::<entities::bauwerksdiagnostik_bohrkern_fotos::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_bohrkern_material" => $function::<entities::bauwerksdiagnostik_bohrkern_material::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_probe_foto" => $function::<entities::bauwerksdiagnostik_probe_foto::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_probe_material" => $function::<entities::bauwerksdiagnostik_probe_material::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_rissbreitenmessung_bearbeiter" => $function::<entities::bauwerksdiagnostik_rissbreitenmessung_bearbeiter::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_rissbreitenmessung_bilder" => $function::<entities::bauwerksdiagnostik_rissbreitenmessung_bilder::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_rueckprallhammer_bearbeiter" => $function::<entities::bauwerksdiagnostik_rueckprallhammer_bearbeiter::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_rueckprallhammer_bilder" => $function::<entities::bauwerksdiagnostik_rueckprallhammer_bilder::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_rueckprallhammer_messprotokolle" => $function::<entities::bauwerksdiagnostik_rueckprallhammer_messprotokolle::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_kernbohrung_bearbeiter" => $function::<entities::bauwerksdiagnostik_kernbohrung_bearbeiter::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_kernbohrung_bilder" => $function::<entities::bauwerksdiagnostik_kernbohrung_bilder::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_chloridanalyse_bearbeiter" => $function::<entities::bauwerksdiagnostik_chloridanalyse_bearbeiter::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_chloridanalyse_bilder" => $function::<entities::bauwerksdiagnostik_chloridanalyse_bilder::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_chloridanalyse_pruefberichte" => $function::<entities::bauwerksdiagnostik_chloridanalyse_pruefberichte::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_druckfestigkeitspruefung_bearbeiter" => $function::<entities::bauwerksdiagnostik_druckfestigkeitspruefung_bearbeiter::Entity, _>($($args),*).await,
            "bauwerksdiagnostik_druckfestigkeitspruefung_bilder" => $function::<entities::bauwerksdiagnostik_druckfestigkeitspruefung_bilder::Entity, _>($($args),*).await,
            _ => Err(format!("Unsupported junction entity {table}", table=$table)),
        }
    }};
}

async fn attach_links<C: ConnectionTrait>(conn: &C, spec: DomainResource, row: &mut Value)
    -> Result<(), String> {
    let Some(id) = row.get("id").and_then(Value::as_i64) else { return Ok(()); };
    for rel in spec.relations {
        let mut ids = with_join!(rel.table, link_ids, conn, rel, id)?;
        ids.sort_by_key(|v| v.as_i64());
        if rel.target_key == "media_id" { hide_deleted_media(conn, &mut ids).await?; }
        row.as_object_mut().ok_or("Row must be object")?
            .insert(rel.property.into(), Value::Array(ids));
    }
    Ok(())
}

/// Media deleted offline stay in the table until the server deleted them.
async fn hide_deleted_media<C: ConnectionTrait>(conn: &C, ids: &mut Vec<Value>) -> Result<(), String> {
    use entities::bauwerksdiagnostik_media as media;
    if ids.is_empty() { return Ok(()); }
    let deleted: Vec<i64> = media::Entity::find()
        .filter(media::Column::IsDeleted.eq(true))
        .filter(media::Column::Id.is_in(ids.iter().filter_map(Value::as_i64)))
        .all(conn).await.map_err(|e| e.to_string())?
        .into_iter().map(|m| m.id).collect();
    ids.retain(|id| !id.as_i64().is_some_and(|id| deleted.contains(&id)));
    Ok(())
}

/// Takes over the links the server returned. Media that were added offline and
/// are not uploaded yet (temporary negative id) stay linked.
async fn set_server_links<C: ConnectionTrait>(conn: &C, spec: DomainResource, id: i64,
    input: &Map<String, Value>) -> Result<(), String> {
    let mut links = input.clone();
    for rel in spec.relations.iter().filter(|rel| rel.target_key == "media_id") {
        if let Some(Value::Array(ids)) = links.get_mut(rel.property) {
            let local = with_join!(rel.table, link_ids, conn, rel, id)?;
            ids.extend(local.into_iter().filter(|v| v.as_i64().is_some_and(|v| v < 0)));
        }
    }
    set_links(conn, spec, id, &links, true).await
}

/// Adds a media record to a media field (e.g. `bilder`) of the record it belongs to.
async fn link_media<C: ConnectionTrait>(conn: &C, owner: DomainResource, owner_id: i64,
    field: &str, media_id: i64) -> Result<(), String> {
    let rel = owner.relations.iter()
        .find(|rel| rel.property == field && rel.target_key == "media_id")
        .ok_or_else(|| format!("{field} is no media field of {}", owner.table))?;
    with_join!(rel.table, write_links, conn, rel, owner_id, &[Value::from(media_id)], false)
}

/// The media field of `owner` that contains the media record, if any.
pub(crate) async fn media_link_field<C: ConnectionTrait>(conn: &C, owner: DomainResource,
    owner_id: i64, media_id: i64) -> Result<Option<&'static str>, String> {
    for rel in owner.relations.iter().filter(|rel| rel.target_key == "media_id") {
        let ids = with_join!(rel.table, link_ids, conn, rel, owner_id)?;
        if ids.iter().any(|id| id.as_i64() == Some(media_id)) { return Ok(Some(rel.property)); }
    }
    Ok(None)
}

pub(crate) async fn set_links<C: ConnectionTrait>(conn: &C, spec: DomainResource, id: i64,
    input: &Map<String, Value>, replace: bool) -> Result<(), String> {
    for rel in spec.relations {
        if let Some(value) = input.get(rel.property) {
            let ids = value.as_array().ok_or_else(|| format!("{} must be an array", rel.property))?;
            with_join!(rel.table, write_links, conn, rel, id, ids, replace)?;
        }
    }
    Ok(())
}

async fn media_child_exists<C: ConnectionTrait>(conn: &C, id: i64, kind: &str) -> Result<bool, String> {
    let exists = match kind {
        "image" => entities::bauwerksdiagnostik_imagemedia::Entity::find()
            .filter(entities::bauwerksdiagnostik_imagemedia::Column::MediaPtrId.eq(id))
            .one(conn).await.map_err(|e| e.to_string())?.is_some(),
        "document" => entities::bauwerksdiagnostik_documentmedia::Entity::find()
            .filter(entities::bauwerksdiagnostik_documentmedia::Column::MediaPtrId.eq(id))
            .one(conn).await.map_err(|e| e.to_string())?.is_some(),
        "messdatei" => entities::bauwerksdiagnostik_messdateimedia::Entity::find()
            .filter(entities::bauwerksdiagnostik_messdateimedia::Column::MediaPtrId.eq(id))
            .one(conn).await.map_err(|e| e.to_string())?.is_some(),
        _ => false,
    };
    Ok(exists)
}

async fn load_child<E, C>(conn: &C, id: i64) -> Result<Option<Value>, String>
where E: EntityTrait, E::Model: Serialize, C: ConnectionTrait {
    let col = entity_column::<E>("media_ptr_id")?;
    let row = E::find().filter(col.eq(id)).one(conn)
        .await.map_err(|e| e.to_string())?;
    row.as_ref().map(entity_json::<E>).transpose()
}

async fn save_child<E, C>(conn: &C, id: i64, payload: &Value, kind: &str) -> Result<(), String>
where E: EntityTrait, C: ConnectionTrait,
      E::Model: Serialize + serde::de::DeserializeOwned + IntoActiveModel<E::ActiveModel>,
      E::ActiveModel: TryIntoModel<E::Model> + Send {
    let map = payload.as_object().ok_or("Expected media object")?;
    let table = match kind {
        "image" => "bauwerksdiagnostik_imagemedia",
        "document" => "bauwerksdiagnostik_documentmedia",
        _ => "bauwerksdiagnostik_messdateimedia",
    };
    let mut fields = active_input::<E, C>(conn, table, map, false, false).await?;
    // When imported server media lacks fields, honor the same local defaults.
    let has_row = E::find().filter(entity_column::<E>("media_ptr_id")?.eq(id))
        .one(conn).await.map_err(|e| e.to_string())?.is_some();
    let mut data = fields.as_object_mut().ok_or("Media fields must be an object")?.clone();
    data.insert(entity_column::<E>("media_ptr_id")?.json_key().into(), Value::from(id));
    if !has_row {
        let schema = columns(conn, table).await?;
        for column in E::Column::iter() {
            if let Some(info) = schema.iter().find(|col| col.name == column.as_str()) {
                if !data.contains_key(column.json_key()) {
                    if let Some(default) = default_value(info) {
                        data.insert(column.json_key().into(), default);
                    }
                }
            }
        }
        let active = E::ActiveModel::from_json(Value::Object(data))
            .map_err(|e| format!("{table} metadata: {e}"))?;
        if id < 0 {
            insert_known_id::<E, C>(conn, active).await?;
        } else {
            active.insert(conn).await.map_err(|e| e.to_string())?;
        }
    } else if data.len() > 1 {
        let active = E::ActiveModel::from_json(Value::Object(data))
            .map_err(|e| format!("{table} metadata: {e}"))?;
        active.update(conn).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn media_child_load<C: ConnectionTrait>(conn: &C, id: i64, row: &mut Value) -> Result<(), String> {
    for (kind, child) in [
        ("image", load_child::<entities::bauwerksdiagnostik_imagemedia::Entity, C>(conn, id).await?),
        ("document", load_child::<entities::bauwerksdiagnostik_documentmedia::Entity, C>(conn, id).await?),
        ("messdatei", load_child::<entities::bauwerksdiagnostik_messdateimedia::Entity, C>(conn, id).await?),
    ] {
        if let Some(Value::Object(data)) = child {
            let obj = row.as_object_mut().ok_or("Row must be object")?;
            for (key, val) in data { if key != "media_ptr" && key != "media_ptr_id" { obj.insert(key, val); } }
            obj.insert("media_type".into(), Value::String(kind.into()));
            return Ok(());
        }
    }
    row.as_object_mut().ok_or("Row must be object")?
        .insert("media_type".into(), Value::String("media".into()));
    Ok(())
}

async fn media_child_save<C: ConnectionTrait>(conn: &C, id: i64, payload: &Value) -> Result<(), String> {
    let kind = payload.get("media_type").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let chosen = if matches!(kind.as_str(), "image" | "document" | "messdatei") { kind }
        else {
            let mut existing = None;
            for candidate in ["image", "document", "messdatei"] {
                if media_child_exists(conn, id, candidate).await? { existing = Some(candidate.to_string()); break; }
            }
            let Some(kind) = existing else { return Ok(()); };
            kind
        };
    match chosen.as_str() {
        "image" => save_child::<entities::bauwerksdiagnostik_imagemedia::Entity, C>(conn,id,payload,"image").await,
        "document" => save_child::<entities::bauwerksdiagnostik_documentmedia::Entity, C>(conn,id,payload,"document").await,
        _ => save_child::<entities::bauwerksdiagnostik_messdateimedia::Entity, C>(conn,id,payload,"messdatei").await,
    }
}

pub async fn list(db: &DatabaseConnection, spec: DomainResource,
    filters: Vec<(String, Value)>) -> Result<Vec<Value>, String> {
    let mut rows = with_domain!(spec.table, find_rows, db, &filters)?;
    for row in &mut rows {
        attach_links(db, spec, row).await?;
        if spec.table == "bauwerksdiagnostik_media" {
            if let Some(id) = row.get("id").and_then(Value::as_i64) {
                media_child_load(db, id, row).await?;
            }
        }
    }
    Ok(rows)
}

pub async fn get<C: ConnectionTrait>(db: &C, spec: DomainResource, id: i64)
    -> Result<Value, String> {
    let mut row = with_domain!(spec.table, find_one, db, id)?
        .ok_or_else(|| format!("Record {id} not found"))?;
    attach_links(db, spec, &mut row).await?;
    if spec.table == "bauwerksdiagnostik_media" { media_child_load(db, id, &mut row).await?; }
    Ok(row)
}

pub(crate) async fn find<C: ConnectionTrait>(conn: &C, spec: DomainResource, id: i64)
    -> Result<Option<Value>, String> {
    with_domain!(spec.table, find_one, conn, id)
}

pub async fn create(db: &DatabaseConnection, spec: DomainResource, payload: Value)
    -> Result<Value, String> {
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let id = create_in(&txn, spec, &payload).await?;
    txn.commit().await.map_err(|e| e.to_string())?;
    get(db, spec, id).await
}

/// Media added offline, linked to its record through the payload's `link_field`.
pub async fn create_media(db: &DatabaseConnection, payload: Value) -> Result<Value, String> {
    let spec = resource("Media")?;
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let id = create_in(&txn, spec, &payload).await?;
    if let Some(field) = payload["link_field"].as_str() {
        let owner = resource(payload["model_name"].as_str().unwrap_or_default())?;
        let owner_id = payload["model_pk"].as_i64().ok_or("Media requires model_pk")?;
        link_media(&txn, owner, owner_id, field, id).await?;
    }
    txn.commit().await.map_err(|e| e.to_string())?;
    get(db, spec, id).await
}

/// Saves a local attachment, subtype, parent relationship and pending state together.
/// The file service writes the bytes first and removes them if this transaction fails.
pub async fn create_investigation_attachment(db: &DatabaseConnection, mut payload: Value,
    field: &str) -> Result<Value, String> {
    use crate::{services::domain_service as domain, repositories::sync_repository as sync};
    use entities::bauwerksdiagnostik_media as media;
    let model = payload.get("model_name").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let kind = payload.get("media_type").and_then(Value::as_str).unwrap_or("");
    if !matches!((model.as_str(), field, kind),
        ("kernbohrung", "bilder", "image") | ("chloridanalyse", "bilder", "image") |
        ("chloridanalyse", "pruefberichte", "document")) {
        return Err("Unsupported investigation attachment".into());
    }
    let parent_id = payload.get("model_pk").and_then(Value::as_i64).filter(|id| *id != 0)
        .ok_or("Missing investigation ID")?;
    let spec = domain::resource(&model)?;
    eprintln!("[GATE media] local transaction: begin");
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let mut before = with_domain!(spec.table, find_one, &txn, parent_id)?
        .ok_or("Untersuchung nicht lokal verfügbar")?;
    if sync::keep_local_reason(&txn, spec.table, parent_id).await? == Some("conflict") {
        return Err("Bitte zuerst den Konflikt der Untersuchung lösen".into());
    }
    attach_links(&txn, spec, &mut before).await?;
    let building = before.get("bauwerk").and_then(Value::as_i64).filter(|id| *id > 0)
        .ok_or("Untersuchung hat kein Bauwerk")?;
    let data = payload.as_object_mut().ok_or("Expected media object")?;
    data.insert("bauwerk".into(), Value::from(building));
    data.insert("model_name".into(), Value::String(model));
    let id = next_temp_id(&txn, domain::MEDIA_TABLE).await?;
    let fields = active_input::<media::Entity, _>(&txn, domain::MEDIA_TABLE, data, true, false).await?;
    let mut active = media::ActiveModel::from_json(fields).map_err(|e| format!("Media metadata: {e}"))?;
    active.id = sea_orm::Set(id);
    insert_known_id::<media::Entity, _>(&txn, active).await?;
    eprintln!("[GATE media] local transaction: media inserted, saving subtype");
    media_child_save(&txn, id, &payload).await.map_err(|e| format!("Media subtype: {e}"))?;
    let rel = spec.relations.iter().find(|r| r.property == field).ok_or("Missing relation")?;
    with_join!(rel.table, write_links, &txn, rel, parent_id, &[Value::from(id)], false)?;
    eprintln!("[GATE media] local transaction: linked, recording pending changes");
    sync::record_create(&txn, domain::MEDIA_TABLE, id).await?;
    let mut after = before.clone();
    attach_links(&txn, spec, &mut after).await?;
    sync::record_update(&txn, spec.table, parent_id, domain::local_change_fields(spec.table)
        .ok_or("Missing local tracking fields")?, &before, &after).await?;
    // Read the result before committing, so a failed read cannot leave a committed row without bytes.
    let mut saved = find_one::<media::Entity, _>(&txn, id).await?.ok_or("Media not found")?;
    media_child_load(&txn, id, &mut saved).await?;
    eprintln!("[GATE media] local transaction: commit");
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(saved)
}

async fn create_in<C: ConnectionTrait>(txn: &C, spec: DomainResource, payload: &Value)
    -> Result<i64, String> {
    if matches!(spec.table, STELLE_TABLE | crate::services::domain_service::BOHRKERN_TABLE | crate::services::domain_service::PROBE_TABLE | MEDIA_TABLE) {
        macro_rules! insert_temporary {
            ($entity:ident) => {{
                use entities::$entity as entity;
                let id = next_temp_id(txn, spec.table).await?;
                let obj = payload.as_object().ok_or("Expected object")?;
                let fields = active_input::<entity::Entity, _>(txn, spec.table, obj, true, false).await?;
                let mut active = entity::ActiveModel::from_json(fields).map_err(|e| e.to_string())?;
                active.id = sea_orm::Set(id);
                insert_known_id::<entity::Entity, _>(txn, active).await?;
                if spec.table == MEDIA_TABLE { media_child_save(txn, id, payload).await?; }
                set_links(txn, spec, id, obj, true).await?;
                crate::repositories::sync_repository::record_create(txn, spec.table, id).await?;
                id
            }};
        }
        let id = match spec.table {
            STELLE_TABLE => insert_temporary!(bauwerksdiagnostik_untersuchungsstelle),
            crate::services::domain_service::BOHRKERN_TABLE => insert_temporary!(bauwerksdiagnostik_bohrkern),
            crate::services::domain_service::PROBE_TABLE => insert_temporary!(bauwerksdiagnostik_probe),
            _ => insert_temporary!(bauwerksdiagnostik_media),
        };
        return Ok(id);
    }
    let mut id = with_domain!(spec.table, write_row, txn, spec, payload, None, false)?;
    if spec.table == "bauwerksdiagnostik_media" { media_child_save(txn, id, payload).await?; }
    set_links(txn, spec, id, payload.as_object().ok_or("Expected object")?, true).await?;
    // Synced tables are only created locally when offline: the record gets a
    // temporary negative id (the server assigns the real one), the status "new"
    // and a "create" row in client_sync_outbox.
    if crate::services::domain_service::local_change_fields(spec.table).is_some() {
        let temp = next_temp_id(txn, spec.table).await?;
        remap_id(txn, spec, id, temp).await?;
        crate::repositories::sync_repository::record_create(txn, spec.table, temp).await?;
        id = temp;
    }
    Ok(id)
}

/// Next temporary id for a record created offline: -1, -2, … (never used by the
/// server, and never used twice on this device, see `client_temp_ids`).
async fn next_temp_id<C: ConnectionTrait>(conn: &C, table: &str) -> Result<i64, String> {
    let row = conn.query_one_raw(stmt(format!(
        "SELECT MIN(COALESCE((SELECT MIN(id) FROM {}), 0), \
         COALESCE((SELECT last_id FROM client_temp_ids WHERE table_name = ?), 0), 0) AS lowest",
        quote(table)), vec![table.into()])).await.map_err(|e| e.to_string())?
        .ok_or("No temporary id")?;
    let next = row.try_get::<i64>("", "lowest").map_err(|e| e.to_string())? - 1;
    conn.execute_raw(stmt("INSERT INTO client_temp_ids (table_name, last_id) VALUES (?, ?) \
        ON CONFLICT(table_name) DO UPDATE SET last_id = excluded.last_id".into(),
        vec![table.into(), next.into()])).await.map_err(|e| e.to_string())?;
    Ok(next)
}

/// Changes a record's id: the record itself, its link tables and the sync tables
/// (references from other records: `remap_references`). Used for temporary ids of offline-created
/// records (local → temporary, temporary → server id).
pub(crate) async fn remap_id<C: ConnectionTrait>(conn: &C, spec: DomainResource, from: i64, to: i64)
    -> Result<(), String> {
    if from == to { return Ok(()); }
    let exec = |sql: String, args: Vec<DbValue>| conn.execute_raw(stmt(sql, args));
    exec(format!("UPDATE {} SET \"id\" = ? WHERE \"id\" = ?", quote(spec.table)),
        vec![to.into(), from.into()]).await.map_err(|e| e.to_string())?;
    for rel in spec.relations {
        exec(format!("UPDATE {} SET {} = ? WHERE {} = ?", quote(rel.table), quote(rel.parent_key), quote(rel.parent_key)),
            vec![to.into(), from.into()]).await.map_err(|e| e.to_string())?;
    }
    if spec.table == MEDIA_TABLE {
        for child in MEDIA_CHILD_TABLES {
            exec(format!("UPDATE {child} SET media_ptr_id = ? WHERE media_ptr_id = ?"),
                vec![to.into(), from.into()]).await.map_err(|e| e.to_string())?;
        }
    }
    let (to_pk, from_pk) = (to.to_string(), from.to_string());
    for (table, pk_col, table_col) in [
        ("client_record_state", "local_pk", "entity_table"),
        ("client_sync_outbox", "local_pk", "entity_table"),
        ("client_sync_changes", "row_pk", "table_name"),
        ("client_sync_conflicts", "local_pk", "entity_table"),
    ] {
        exec(format!("UPDATE {} SET {} = ? WHERE {} = ? AND {} = ?", quote(table), quote(pk_col), quote(table_col), quote(pk_col)),
            vec![to_pk.clone().into(), spec.table.into(), from_pk.clone().into()]).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A record created offline got its server id: everything that refers to its
/// temporary id (`from`) now refers to `to`, including unsent changes.
pub(crate) async fn remap_references<C: ConnectionTrait>(conn: &C, table: &str, from: i64, to: i64)
    -> Result<(), String> {
    let mut columns: Vec<(&str, &str)> = Vec::new();
    let mut fields: &[&str] = &[];
    if table == MEDIA_TABLE {
        columns.extend(MEDIA_LINK_TABLES.iter().map(|t| (*t, "media_id")));
        columns.extend(MEDIA_FOREIGN_KEYS.iter().map(|(t, column, _)| (*t, *column)));
        fields = &["titelBild", "pruefbericht"];
    } else {
        if table == STELLE_TABLE {
            for name in FORM_RESOURCES { columns.push((resource(name)?.table, "untersuchungsstelle_id")); }
            fields = &["untersuchungsstelle"];
        } else if table == crate::services::domain_service::BOHRKERN_TABLE {
            columns.extend([("bauwerksdiagnostik_kernbohrung", "bohrkern_id"),
                            ("bauwerksdiagnostik_probe", "bohrkern_id")]);
            fields = &["bohrkern"];
        } else if table == crate::services::domain_service::PROBE_TABLE {
            columns.extend([("bauwerksdiagnostik_chloridanalyse", "probe_id"),
                            ("bauwerksdiagnostik_druckfestigkeitspruefung", "probe_id")]);
            fields = &["probe"];
        }
        conn.execute_raw(stmt(format!("UPDATE {MEDIA_TABLE} SET model_pk = ? \
            WHERE model_pk = ? AND LOWER(model_name) = ?"),
            vec![to.into(), from.into(), media_model_name(table).into()]))
            .await.map_err(|e| e.to_string())?;
    }
    for (table, column) in columns {
        conn.execute_raw(stmt(format!("UPDATE {} SET {} = ? WHERE {} = ?",
            quote(table), quote(column), quote(column)), vec![to.into(), from.into()]))
            .await.map_err(|e| e.to_string())?;
    }
    crate::repositories::sync_repository::remap_pending_references(conn, fields,
        table == MEDIA_TABLE, from, to).await?;
    Ok(())
}

pub async fn update(db: &DatabaseConnection, spec: DomainResource, id: i64, payload: Value)
    -> Result<Value, String> {
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    update_in(&txn, spec, id, payload).await?;
    txn.commit().await.map_err(|e| e.to_string())?;
    get(db, spec, id).await
}

async fn update_in<C: ConnectionTrait>(txn: &C, spec: DomainResource, id: i64, payload: Value)
    -> Result<(), String> {
    let sync = crate::services::domain_service::local_change_fields(spec.table);
    let mut before = match sync {
        Some(_) => with_domain!(spec.table, find_one, txn, id)?,
        None => None,
    };
    if let Some(row) = before.as_mut() { attach_links(txn, spec, row).await?; }
    with_domain!(spec.table, write_row, txn, spec, &payload, Some(id), false)?;
    if spec.table == "bauwerksdiagnostik_media" { media_child_save(txn, id, &payload).await?; }
    set_links(txn, spec, id, payload.as_object().ok_or("Expected object")?, true).await?;
    // Record the changed sync fields in the outbox, in the same transaction.
    if let (Some(sync), Some(before)) = (sync, before) {
        let mut after = with_domain!(spec.table, find_one, txn, id)?
            .ok_or_else(|| format!("Record {id} not found"))?;
        attach_links(txn, spec, &mut after).await?;
        crate::repositories::sync_repository::record_update(
            txn, spec.table, id, sync, &before, &after).await?;
    }
    Ok(())
}

/// Writes server data into an existing local row without recording an
/// outbox entry. Only columns of the table are taken from `row`.
/// The values are laid over the current local row, because a partial
/// ActiveModel cannot be built when a required column (e.g. `datum`) is missing.
pub(crate) async fn apply_server_row<C: ConnectionTrait>(conn: &C, spec: DomainResource,
    id: i64, row: &Value) -> Result<(), String> {
    let mut full = with_domain!(spec.table, find_one, conn, id)?
        .ok_or_else(|| format!("Record {id} not found"))?;
    let target = full.as_object_mut().ok_or("Expected object row")?;
    for (key, value) in row.as_object().ok_or("Expected object payload")? {
        // The local path of a media file is kept; the server sends its own URL.
        if spec.table == MEDIA_TABLE && key == "datei" { continue; }
        if target.contains_key(key) {
            target.insert(key.clone(), value.clone());
        }
    }
    with_domain!(spec.table, write_row, conn, spec, &full, Some(id), false)?;
    if spec.table == MEDIA_TABLE { media_child_save(conn, id, row).await?; }
    Ok(())
}

/// Result of `mirror`: records written, and records kept as they are locally.
#[derive(Serialize, Default, Debug)]
pub struct MirrorResult {
    pub written: usize,
    /// `{ "id": 1, "reason": "changes" | "conflict" }` for every record not overwritten.
    pub skipped: Vec<Value>,
}

/// Saves records the server returned into the local database, so the app
/// reads them locally. Never records change rows. Links (Bilder, Bearbeiter, …)
/// are saved when all their targets exist locally.
///
/// - Download (`online_save = false`): records with unsent offline changes or
///   an open conflict are not overwritten; they are reported in `skipped`.
/// - Online save (`online_save = true`): the user just saved this record on the
///   server, so the local copy is overwritten and its unsent changes removed.
pub async fn mirror(db: &DatabaseConnection, spec: DomainResource, records: Vec<Value>,
    online_save: bool) -> Result<MirrorResult, String> {
    use crate::repositories::sync_repository;
    let mut result = MirrorResult::default();
    let synced = crate::services::domain_service::local_change_fields(spec.table).is_some();
    for record in &records {
        let id = record.get("id").and_then(Value::as_i64).ok_or("Mirror requires an id")?;
        let txn = db.begin().await.map_err(|e| e.to_string())?;
        if synced && (!online_save || matches!(spec.table, STELLE_TABLE | MEDIA_TABLE)) {
            if let Some(reason) = sync_repository::keep_local_reason(&txn, spec.table, id).await? {
                txn.rollback().await.map_err(|e| e.to_string())?;
                result.skipped.push(serde_json::json!({ "id": id, "reason": reason }));
                continue;
            }
        }
        if with_domain!(spec.table, find_one, &txn, id)?.is_some() {
            apply_server_row(&txn, spec, id, record).await?;
        } else {
            with_domain!(spec.table, write_row, &txn, spec, record, None, true)?;
            // The file itself is stored separately (`media_service::attach`).
            if spec.table == MEDIA_TABLE { media_child_save(&txn, id, record).await?; }
        }
        // A photo deleted offline does not come back as title picture or report.
        for (table, column, _) in MEDIA_FOREIGN_KEYS.iter().filter(|(table, _, _)| *table == spec.table) {
            txn.execute_raw(stmt(format!("UPDATE {table} SET {column} = NULL WHERE id = ? \
                AND {column} IN (SELECT id FROM {MEDIA_TABLE} WHERE is_deleted = 1)"), vec![id.into()]))
                .await.map_err(|e| e.to_string())?;
        }
        if synced {
            if online_save {
                sync_repository::clear_changes(&txn, spec.table, id).await?;
                sync_repository::resolve_conflicts_by_online_save(&txn, spec.table, id).await?;
            }
            sync_repository::settle_after_server_write(
                &txn, spec.table, id, record.get("version").and_then(Value::as_i64)).await?;
        }
        txn.commit().await.map_err(|e| e.to_string())?;
        result.written += 1;

        // Separate transaction: a link to a record that is not in the local
        // database must not undo the saved row itself.
        if let Some(obj) = record.as_object() {
            let txn = db.begin().await.map_err(|e| e.to_string())?;
            match set_server_links(&txn, spec, id, obj).await {
                Ok(()) => { let _ = txn.commit().await; }
                Err(_) => { let _ = txn.rollback().await; }
            }
        }
    }
    Ok(result)
}

/// Strict server-first mirror for a diagnostic save. The record, links and
/// sync metadata are one transaction. Unlike downloads, partial link copies
/// are failures; a server-assigned create ID may never replace a local row.
pub async fn mirror_diagnostic_save(db: &DatabaseConnection, spec: DomainResource,
    records: Vec<Value>, creating: bool) -> Result<MirrorResult, String> {
    mirror_diagnostic_save_recovering(db, spec, records, creating, None).await
}

/// Only child/reference rows can be reconciled on an occupied create ID. A
/// different row is never replaced if it has relationships or pending state.
fn recoverable_child(table: &str) -> bool {
    matches!(table, "bauwerksdiagnostik_bohrkern" | "bauwerksdiagnostik_probe" | "bauwerksdiagnostik_material")
}
fn same_child_snapshot(local: &Value, server: &Value) -> bool {
    let (Some(a), Some(b)) = (local.as_object(), server.as_object()) else { return false; };
    a.iter().all(|(key, value)| {
        let Some(other) = b.get(key) else { return false; };
        match (value.as_array(), other.as_array()) {
            (Some(x), Some(y)) => {
                let mut x = x.clone(); let mut y = y.clone();
                x.sort_by_key(|v| v.as_i64()); y.sort_by_key(|v| v.as_i64()); x == y
            }
            _ if value.is_number() && other.is_number() => value.as_f64() == other.as_f64(),
            _ => value == other,
        }
    })
}
async fn archive_unreferenced_collision<C: ConnectionTrait>(conn: &C, spec: DomainResource,
    id: i64, old: &Value, directory: &std::path::Path) -> Result<(), String> {
    use crate::entities::{client_record_state as state, client_sync_outbox as outbox,
        client_sync_tombstones as tombstone, client_sync_conflicts as conflicts};
    let key = (spec.table.to_string(), id.to_string());
    let record_state = state::Entity::find_by_id(key.clone()).one(conn).await.map_err(|e| e.to_string())?;
    if record_state.as_ref().is_some_and(|s| s.sync_status != "synced" || s.deleted_at.is_some() || s.server_pk.as_ref().is_some_and(|pk| pk != &id.to_string())) ||
        tombstone::Entity::find_by_id(key).one(conn).await.map_err(|e| e.to_string())?.is_some() ||
        outbox::Entity::find().filter(outbox::Column::EntityTable.eq(spec.table))
            .filter(outbox::Column::LocalPk.eq(id.to_string())).one(conn).await.map_err(|e| e.to_string())?.is_some() ||
        conflicts::Entity::find().filter(conflicts::Column::EntityTable.eq(spec.table))
            .filter(conflicts::Column::LocalPk.eq(id.to_string())).one(conn).await.map_err(|e| e.to_string())?.is_some() {
        return Err("Lokale ID bereits belegt: Synchronisationsdaten müssen geprüft werden.".into());
    }
    // A locally removed link can still exist in a pending base value. Protect
    // it too; changing the identity would invalidate the future sync patch.
    let fields: &[(&str, &str)] = match spec.table {
        "bauwerksdiagnostik_material" => &[("bauwerksdiagnostik_bohrkern", "material"), ("bauwerksdiagnostik_probe", "material")],
        "bauwerksdiagnostik_bohrkern" => &[("bauwerksdiagnostik_kernbohrung", "bohrkern"), ("bauwerksdiagnostik_probe", "bohrkern")],
        "bauwerksdiagnostik_probe" => &[("bauwerksdiagnostik_chloridanalyse", "probe"), ("bauwerksdiagnostik_druckfestigkeitspruefung", "probe")],
        _ => return Err("Nicht unterstützte ID-Reparatur".into()),
    };
    fn contains_id(value: &Value, id: i64) -> bool {
        value.as_i64() == Some(id) || value.as_str().and_then(|s| s.parse::<i64>().ok()) == Some(id) ||
            value.as_array().is_some_and(|a| a.iter().any(|v| contains_id(v, id)))
    }
    use crate::entities::client_sync_changes as changes;
    for (table, field) in fields {
        let pending = changes::Entity::find().filter(changes::Column::TableName.eq(*table))
            .filter(changes::Column::ColumnName.eq(*field)).all(conn).await.map_err(|e| e.to_string())?;
        if pending.iter().any(|c| contains_id(&c.server_value, id) || contains_id(&c.new_value, id)) {
            return Err("Lokale ID bereits belegt: ausstehende Verknüpfungsänderungen bleiben erhalten.".into());
        }
        let related_conflicts = conflicts::Entity::find().filter(conflicts::Column::EntityTable.eq(*table))
            .filter(conflicts::Column::ColumnName.eq(*field)).all(conn).await.map_err(|e| e.to_string())?;
        if related_conflicts.iter().any(|c| contains_id(&c.server_value, id) || contains_id(&c.new_value, id)) {
            return Err(format!("Lokale ID bereits belegt: Konflikt in {table}.{field} verweist auf ID {id}."));
        }
        // Queued creates with no stored payload are built from the current
        // local row by sync_repository::take_creates. An unrelated, never-sent
        // create is not evidence of a reference to this particular child.
        // Actual current references are checked below in the same transaction.
        // Keep unknown payloads and in-flight/previously attempted operations
        // protected: their historical references may not be in the live row.
        let operations = outbox::Entity::find()
            .filter(outbox::Column::EntityTable.eq(*table))
            .all(conn).await.map_err(|e| e.to_string())?;
        for op in operations {
            if op.status == "acknowledged" { continue; }
            if op.operation == "create" && op.status == "pending" && op.attempt_count == 0
                && op.payload_json.is_none() && op.last_attempt_at.is_none() {
                if let Ok(pk) = op.local_pk.parse::<i64>() {
                    if pk < 0 && with_domain!(*table, find_one, conn, pk)?.is_some() {
                        continue;
                    }
                }
            }
            return Err(format!("Lokale ID bereits belegt: offene Synchronisationsoperation {table} ID {} ({}, {}). Bitte prüfen.", op.local_pk, op.operation, op.status));
        }
    }
    // All incoming physical relations in migration 0001 plus polymorphic media.
    let refs: &[(&str, &str, bool)] = match spec.table {
        "bauwerksdiagnostik_material" => &[("bauwerksdiagnostik_bohrkern_material", "material_id", true),
            ("bauwerksdiagnostik_probe_material", "material_id", true)],
        "bauwerksdiagnostik_bohrkern" => &[("bauwerksdiagnostik_kernbohrung", "bohrkern_id", false),
            ("bauwerksdiagnostik_probe", "bohrkern_id", false)],
        "bauwerksdiagnostik_probe" => &[("bauwerksdiagnostik_chloridanalyse", "probe_id", false),
            ("bauwerksdiagnostik_druckfestigkeitspruefung", "probe_id", false)],
        _ => return Err("Nicht unterstützte ID-Reparatur".into()),
    };
    // Use SeaORM entity finders, not handwritten SQL. Existing junction links
    // and own photos/materials are also protected (no silent reassignments).
    for (table, field, join) in refs {
        let filters = vec![(field.to_string(), Value::from(id))];
        let rows = if *join {
            match *table {
                "bauwerksdiagnostik_bohrkern_material" => find_rows::<entities::bauwerksdiagnostik_bohrkern_material::Entity, _>(conn, &filters).await?,
                "bauwerksdiagnostik_probe_material" => find_rows::<entities::bauwerksdiagnostik_probe_material::Entity, _>(conn, &filters).await?,
                _ => return Err("Unbekannte Verknüpfung".into()),
            }
        } else { with_domain!(*table, find_rows, conn, &filters)? };
        if !rows.is_empty() { return Err(format!("Lokale ID bereits belegt: {table} verweist auf ID {id}. Keine Daten überschrieben.")); }
    }
    if spec.relations.iter().any(|rel| old.get(rel.property).and_then(Value::as_array).is_some_and(|a| !a.is_empty())) ||
        (spec.table == "bauwerksdiagnostik_probe" && !old.get("bohrkern").unwrap_or(&Value::Null).is_null()) {
        return Err("Lokale ID bereits belegt: lokale Verknüpfungen bleiben erhalten.".into());
    }
    let model = spec.table.strip_prefix("bauwerksdiagnostik_").unwrap_or(spec.table);
    // model_name may use Django's class casing, so compare case-insensitively.
    let media = entities::bauwerksdiagnostik_media::Entity::find()
        .filter(entities::bauwerksdiagnostik_media::Column::ModelPk.eq(i32::try_from(id).map_err(|_| "Media-ID außerhalb des Bereichs")?))
        .all(conn).await.map_err(|e| e.to_string())?;
    if media.iter().any(|m| m.model_name.eq_ignore_ascii_case(model)) {
        return Err("Lokale ID bereits belegt: lokale Dateien bleiben erhalten.".into());
    }
    // A replacement is recoverable: archive old data before modifying SQLite.
    // If writing the archive fails, the transaction does not commit.
    use std::io::Write;
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let file = directory.join(format!("{}-{}-{}.json", spec.table, id, uuid::Uuid::new_v4()));
    let payload = serde_json::json!({"table":spec.table,"record":old,"record_state":record_state});
    let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(&file).map_err(|e| e.to_string())?;
    output.write_all(&serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    output.sync_all().map_err(|e| e.to_string())?;
    // A replacement is a different identity. Keep its old state in the
    // archive and let settle_after_server_write create a fresh state/UUID.
    state::Entity::delete_by_id((spec.table.to_string(), id.to_string()))
        .exec(conn).await.map_err(|e| e.to_string())?;
    eprintln!("[GATE mirror] Unreferenced local collision archived: {}", file.display());
    Ok(())
}

pub async fn mirror_diagnostic_save_recovering(db: &DatabaseConnection, spec: DomainResource,
    records: Vec<Value>, creating: bool, archive_dir: Option<&std::path::Path>) -> Result<MirrorResult, String> {
    use crate::{repositories::sync_repository, services::domain_service};
    let synced = domain_service::local_change_fields(spec.table).is_some();
    if !synced && !matches!(spec.table, "assetverwaltung_projekt" | "assetverwaltung_bauwerk" | "bauwerksdiagnostik_bohrkern" | "bauwerksdiagnostik_probe" | "bauwerksdiagnostik_material") {
        return Err("Strict online mirror requires a supported resource".into());
    }
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    for record in &records {
        let id = record.get("id").and_then(Value::as_i64).filter(|id| *id > 0)
            .ok_or("Diagnostic mirror requires a positive server ID")?;
        let existing = with_domain!(spec.table, find_one, &txn, id)?;
        if let Some(reason) = sync_repository::keep_local_reason(&txn, spec.table, id).await? {
            return Err(format!("Lokale Änderungen bleiben erhalten: {reason}"));
        }
        if creating {
            if let Some(mut old) = existing.clone() {
                if !recoverable_child(spec.table) { return Err("Lokale ID bereits belegt".into()); }
                attach_links(&txn, spec, &mut old).await?;
                if !same_child_snapshot(&old, record) {
                    if !old.as_object().is_some_and(|row| row.keys().all(|key| record.get(key).is_some())) {
                        return Err("Lokale ID bereits belegt: unvollständige Serverantwort".into());
                    }
                    let directory = archive_dir.ok_or("Lokale ID bereits belegt")?;
                    archive_unreferenced_collision(&txn, spec, id, &old, directory).await?;
                }
            }
        }
        if existing.is_some() {
            apply_server_row(&txn, spec, id, record).await?;
        } else {
            with_domain!(spec.table, write_row, &txn, spec, record, None, true)?;
        }
        // Missing FK targets or link failures roll back the entire local copy.
        set_links(&txn, spec, id, record.as_object().ok_or("Expected object")?, true).await?;
        if synced {
            sync_repository::settle_after_server_write(&txn, spec.table, id,
                record.get("version").and_then(Value::as_i64)).await?;
        }
    }
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(MirrorResult { written: records.len(), skipped: Vec::new() })
}

/// Files (`datei`) of local media that were removed; the caller deletes them
/// after the transaction.
pub type RemovedFiles = Vec<String>;

/// Offline delete of an investigation or Untersuchungsstelle.
/// - Record already on the server: soft delete (`is_deleted = true`). It is
///   recorded as a field change, so the next sync sends
///   `{"field": "is_deleted", "base": false, "new": true}` through `/sync/`.
/// - Record created offline (status "new"): it never reached the server, so it
///   is removed locally together with its pending create – nothing is sent.
/// - An Untersuchungsstelle takes its investigations along, like on the server.
pub async fn soft_delete(db: &DatabaseConnection, spec: DomainResource, id: i64)
    -> Result<RemovedFiles, String> {
    if !sync_spec(spec.table).is_some_and(|s| s.fields.contains(&"is_deleted")) {
        return Err(format!("{} cannot be deleted offline", spec.table));
    }
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for (form, form_id) in investigations_of(&txn, spec, id).await? {
        files.extend(soft_delete_in(&txn, form, form_id).await?);
    }
    files.extend(soft_delete_in(&txn, spec, id).await?);
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(files)
}

async fn soft_delete_in<C: ConnectionTrait>(txn: &C, spec: DomainResource, id: i64)
    -> Result<RemovedFiles, String> {
    use crate::repositories::sync_repository;
    if sync_repository::is_offline_create(txn, spec.table, id).await? {
        return delete_record(txn, spec, id).await;
    }
    let files = delete_unsent_media(txn, spec.table, id).await?;
    // Other unsent edits and old conflicts of this record are dropped, so the
    // sync sends only the delete and a conflict on another field cannot block it.
    sync_repository::discard_pending(txn, spec.table, id).await?;
    update_in(txn, spec, id, serde_json::json!({ "is_deleted": true })).await?;
    Ok(files)
}

/// The visible investigations of an Untersuchungsstelle (none for other records).
async fn investigations_of<C: ConnectionTrait>(conn: &C, spec: DomainResource, id: i64)
    -> Result<Vec<(DomainResource, i64)>, String> {
    let mut found = Vec::new();
    if spec.table != STELLE_TABLE { return Ok(found); }
    for name in FORM_RESOURCES {
        let form = resource(name)?;
        let filter = [("untersuchungsstelle_id".to_string(), Value::from(id))];
        let rows = with_domain!(form.table, find_rows, conn, &filter)?;
        found.extend(rows.iter().filter_map(|row| row["id"].as_i64()).map(|id| (form, id)));
    }
    Ok(found)
}

/// Removes the media of a record that were added offline and never uploaded.
async fn delete_unsent_media<C: ConnectionTrait>(txn: &C, owner_table: &str, owner_id: i64)
    -> Result<RemovedFiles, String> {
    let rows = txn.query_all_raw(stmt(format!("SELECT id, datei FROM {MEDIA_TABLE} \
        WHERE id < 0 AND model_pk = ? AND LOWER(model_name) = ?"),
        vec![owner_id.into(), media_model_name(owner_table).into()]))
        .await.map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for row in rows {
        let id: i64 = row.try_get("", "id").map_err(|e| e.to_string())?;
        files.push(row.try_get("", "datei").map_err(|e| e.to_string())?);
        delete_in(txn, resource("Media")?, id).await?;
        crate::repositories::sync_repository::forget_record(txn, MEDIA_TABLE, id).await?;
    }
    Ok(files)
}

/// Removes a local record with its unsent media and all its sync data.
pub(crate) async fn delete_record<C: ConnectionTrait>(txn: &C, spec: DomainResource, id: i64)
    -> Result<RemovedFiles, String> {
    let mut files = Vec::new();
    if spec.table == MEDIA_TABLE {
        if let Some(row) = with_domain!(spec.table, find_one, txn, id)? {
            files.extend(row["datei"].as_str().map(str::to_owned));
        }
    } else {
        files = delete_unsent_media(txn, spec.table, id).await?;
    }
    if spec.table == STELLE_TABLE {
        // Investigations that stay (soft-deleted ones) must not refer to a missing row.
        for name in FORM_RESOURCES {
            txn.execute_raw(stmt(format!("UPDATE {} SET untersuchungsstelle_id = NULL \
                WHERE untersuchungsstelle_id = ?", resource(name)?.table), vec![id.into()]))
                .await.map_err(|e| e.to_string())?;
        }
    }
    delete_in(txn, spec, id).await?;
    if sync_spec(spec.table).is_some() {
        crate::repositories::sync_repository::forget_record(txn, spec.table, id).await?;
    }
    Ok(files)
}

/// Offline delete of a photo or file.
/// - On the server: hidden and unlinked now, deleted there by the next sync.
/// - Added offline and never uploaded: removed locally, nothing is sent.
pub async fn delete_media_offline(db: &DatabaseConnection, id: i64) -> Result<RemovedFiles, String> {
    use crate::repositories::sync_repository;
    let spec = resource("Media")?;
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let files = if sync_repository::is_offline_create(&txn, spec.table, id).await? {
        delete_record(&txn, spec, id).await?
    } else {
        detach_media(&txn, id, false).await?;
        sync_repository::discard_pending(&txn, spec.table, id).await?;
        with_domain!(spec.table, write_row, &txn, spec, &serde_json::json!({ "is_deleted": true }), Some(id), false)?;
        sync_repository::record_delete(&txn, spec.table, id).await?;
        Vec::new()
    };
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(files)
}

/// Removes a record from the local database, e.g. after it was deleted on the server.
pub async fn delete(db: &DatabaseConnection, spec: DomainResource, id: i64)
    -> Result<RemovedFiles, String> {
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for (form, form_id) in investigations_of(&txn, spec, id).await? {
        files.extend(delete_record(&txn, form, form_id).await?);
    }
    files.extend(delete_record(&txn, spec, id).await?);
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(files)
}

/// Removes a media record from all link tables and title-picture/report fields.
/// `on_server`: the server no longer has it either (see `forget_media_reference`).
async fn detach_media<C: ConnectionTrait>(txn: &C, id: i64, on_server: bool) -> Result<(), String> {
    for table in MEDIA_LINK_TABLES {
        with_join!(*table, delete_media_links, txn, id)?;
    }
    // A few Django polymorphic references have no modeled relation in SeaORM.
    // Keep their nulling narrowly isolated; never expose user-provided SQL names.
    for (table, column, field) in MEDIA_FOREIGN_KEYS {
        txn.execute_raw(stmt(
            format!("UPDATE {table} SET {column}=NULL WHERE {column}=?"), vec![id.into()],
        )).await.map_err(|e| e.to_string())?;
        crate::repositories::sync_repository::forget_media_reference(txn, table, field, id, on_server).await?;
    }
    Ok(())
}

/// Hard delete of a local record and its links, inside the caller's transaction.
async fn delete_in<C: ConnectionTrait>(txn: &C, spec: DomainResource, id: i64)
    -> Result<(), String> {
    // Dashboard metadata references the domain Bauwerk. Remove its dependents
    // inside the same transaction before deleting the domain record.
    if spec.table == "assetverwaltung_bauwerk" {
        entities::client_dashboard_bauwerk_baseline::Entity::delete_by_id(id)
            .exec(txn).await.map_err(|e| e.to_string())?;
        entities::client_dashboard_recent_bauwerk::Entity::delete_by_id(id)
            .exec(txn).await.map_err(|e| e.to_string())?;
    }
    for rel in spec.relations {
        with_join!(rel.table, erase_parent_links, txn, rel, id)?;
    }
    if spec.table == MEDIA_TABLE {
        detach_media(txn, id, true).await?;
        for kind in ["image", "document", "messdatei"] {
            match kind {
                "image" => { entities::bauwerksdiagnostik_imagemedia::Entity::delete_many()
                    .filter(entities::bauwerksdiagnostik_imagemedia::Column::MediaPtrId.eq(id))
                    .exec(txn).await.map_err(|e| e.to_string())?; }
                "document" => { entities::bauwerksdiagnostik_documentmedia::Entity::delete_many()
                    .filter(entities::bauwerksdiagnostik_documentmedia::Column::MediaPtrId.eq(id))
                    .exec(txn).await.map_err(|e| e.to_string())?; }
                _ => { entities::bauwerksdiagnostik_messdateimedia::Entity::delete_many()
                    .filter(entities::bauwerksdiagnostik_messdateimedia::Column::MediaPtrId.eq(id))
                    .exec(txn).await.map_err(|e| e.to_string())?; }
            }
        }
    }
    with_domain!(spec.table, delete_row, txn, id)?;
    Ok(())
}

async fn erase_parent_links<E, C>(conn: &C, rel: &Relation, id: i64) -> Result<(), String>
where E: EntityTrait, C: ConnectionTrait {
    E::delete_many().filter(entity_column::<E>(rel.parent_key)?.eq(id))
        .exec(conn).await.map_err(|e| e.to_string())?;
    Ok(())
}

// One-way initial import: preserve local rows even when server IDs already exist.
pub async fn import(db: &DatabaseConnection, spec: DomainResource, records: Vec<Value>)
    -> Result<usize, String> {
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    for record in &records {
        // One-way preparation must never overwrite an existing local record,
        // including its media subtype/annotations. Check before insertion.
        let incoming_id = record.get("id").and_then(Value::as_i64)
            .ok_or("Import requires an id")?;
        if with_domain!(spec.table, find_one, &txn, incoming_id)?.is_some() {
            continue;
        }
        let id = with_domain!(spec.table, write_row, &txn, spec, record, None, true)?;
        if spec.table == "bauwerksdiagnostik_media" {
            media_child_save(&txn, id, record).await?;
        }
        // Remember the server version as the base for later sync patches.
        if crate::services::domain_service::local_change_fields(spec.table).is_some() {
            crate::repositories::sync_repository::mark_synced(
                &txn, spec.table, id, record.get("version").and_then(Value::as_i64)).await?;
        }
    }
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(records.len())
}

pub async fn import_links(db: &DatabaseConnection, spec: DomainResource, records: Vec<Value>)
    -> Result<(), String> {
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    for record in records {
        let obj = record.as_object().ok_or("Expected relation record")?;
        let id = obj.get("id").and_then(Value::as_i64)
            .ok_or("Relation import requires id")?;
        if crate::repositories::sync_repository::keep_local_reason(&txn, spec.table, id).await?.is_some() { continue; }
        set_links(&txn, spec, id, obj, false).await?;
    }
    txn.commit().await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entity_field_projection_uses_api_names() {
        let row = entities::bauwerksdiagnostik_untersuchungsstelle::Model {
            id: 1,
            name: "Stelle A".into(),
            bemerkung: String::new(),
            lagenbezug_hoehe: Some("Referenz".into()),
            hoehe: None,
            lagenbezug_abstand1: None,
            abstand1: None,
            lagenbezug_abstand2: None,
            abstand2: None,
            bauwerk_id: 10,
            projekt_id: Some(20),
            is_deleted: false,
        };
        let api = entity_json::<entities::bauwerksdiagnostik_untersuchungsstelle::Entity>(&row).unwrap();
        assert_eq!(api["bauwerk"], json!(10));
        assert_eq!(api["projekt"], json!(20));
        assert_eq!(api["lagenbezugHoehe"], json!("Referenz"));
    }

    #[test]
    fn partial_active_model_preserves_missing_columns() {
        let model = entities::assetverwaltung_bauwerk::ActiveModel::from_json(
            json!({"bezeichnung": "Brücke 1"})
        ).unwrap();
        assert!(model.is_not_set(entities::assetverwaltung_bauwerk::Column::Archived));
        assert!(model.is_not_set(entities::assetverwaltung_bauwerk::Column::Id));
    }

    #[test]
    fn entity_mapping_tracks_special_database_column_names() {
        let col = entity_column::<entities::bauwerksdiagnostik_rissbreitenmessung::Entity>("maxRissbreite")
            .unwrap();
        assert_eq!(col.as_str(), "maxRissbreite");
        assert_eq!(col.json_key(), "max_rissbreite");
        assert_eq!(column_to_api("bauwerk_id_id"), "bauwerk_id");
        assert_eq!(column_to_api("titelBild_id"), "titelBild");
    }

    #[test]
    fn json_fields_keep_structured_data() {
        let col = ColumnInfo {
            name: "risse".into(), sql_type: "TEXT".into(),
            not_null: false, has_default: false, primary_key: false,
        };
        assert_eq!(normalize(json!([{"measurement": 0.2}]), &col).unwrap(),
            json!([{"measurement": 0.2}]));
    }

    #[test]
    fn entity_crud_relations_and_import_on_real_sqlite() {
        // Tests the full SeaORM repository against the versioned Step 2 schema.
        // Single connection keeps the in-memory SQLite database stable.
        tauri::async_runtime::block_on(async {
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect("sqlite::memory:")
                .await
                .expect("SQLite in-memory pool");
            sqlx::migrate!("./migrations")
                .run(&pool)
                .await
                .expect("Step 2 migrations");
            let db = sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            let projekt_spec = crate::services::domain_service::resource("Projekt").unwrap();
            let bauwerk_spec = crate::services::domain_service::resource("Bauwerk").unwrap();

            let projekt = create(&db, projekt_spec, json!({
                "name": "Testprojekt", "projektnummer": "T-1", "bezeichnung": "Test"
            })).await.expect("ORM create project");
            let projekt_id = projekt["id"].as_i64().unwrap();
            let bauwerk = create(&db, bauwerk_spec, json!({
                "bezeichnung": "Testbauwerk", "projekt": [projekt_id]
            })).await.expect("ORM create Bauwerk with relation");
            let bauwerk_id = bauwerk["id"].as_i64().unwrap();
            assert_eq!(bauwerk["projekt"], json!([projekt_id]));
            assert_eq!(bauwerk["archived"], json!(false));

            update(&db, bauwerk_spec, bauwerk_id, json!({
                "beschreibung": "Offline edited"
            })).await.expect("ORM update Bauwerk");
            let current = get(&db, bauwerk_spec, bauwerk_id).await.unwrap();
            assert_eq!(current["beschreibung"], json!("Offline edited"));
            assert_eq!(current["projekt"], json!([projekt_id]));

            // Import must never overwrite changes already made offline.
            let imported = import(&db, bauwerk_spec, vec![json!({
                "id": bauwerk_id, "beschreibung": "Older server description"
            })]).await.expect("ORM import existing");
            assert_eq!(imported, 1);
            let preserved = get(&db, bauwerk_spec, bauwerk_id).await.unwrap();
            assert_eq!(preserved["beschreibung"], json!("Offline edited"));

            let filtered = list(&db, bauwerk_spec, vec![("id".into(), json!(bauwerk_id))])
                .await.expect("ORM filter by entity id");
            assert_eq!(filtered.len(), 1);
            delete(&db, bauwerk_spec, bauwerk_id).await.expect("ORM delete");
            assert!(get(&db, bauwerk_spec, bauwerk_id).await.is_err());
        });
    }

    #[test]
    fn material_links_are_tracked_and_preserved_on_download() {
        tauri::async_runtime::block_on(async {
            let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
                .connect("sqlite::memory:").await.unwrap();
            sqlx::migrate!("./migrations").run(&pool).await.unwrap();
            let db = sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            let material = crate::services::domain_service::resource("Material").unwrap();
            let core = crate::services::domain_service::resource("Bohrkern").unwrap();
            mirror_diagnostic_save(&db, material, vec![json!({"id": 1, "name": "Beton", "beschreibung": ""}),
                json!({"id": 2, "name": "Stahl", "beschreibung": ""})], true).await.unwrap();
            mirror_diagnostic_save(&db, core, vec![json!({"id": 10, "name": "BK", "anzahlProben": null, "material": [1]})], true).await.unwrap();
            let saved = update(&db, core, 10, json!({"material": [2]})).await.unwrap();
            assert_eq!(saved["material"], json!([2]));
            assert_eq!(crate::repositories::sync_repository::keep_local_reason(&db, core.table, 10).await.unwrap(), Some("changes"));
            let download = mirror(&db, core, vec![json!({"id": 10, "name": "BK", "material": [1]})], false).await.unwrap();
            assert_eq!(download.written, 0);
            assert_eq!(get(&db, core, 10).await.unwrap()["material"], json!([2]));
            update(&db, core, 10, json!({"material": []})).await.unwrap();
            assert_eq!(get(&db, core, 10).await.unwrap()["material"], json!([]));
            assert!(get(&db, material, 1).await.is_ok());
            assert!(get(&db, material, 2).await.is_ok());
            let created = create(&db, core, json!({"name": "Offline BK", "material": [1, 2]})).await.unwrap();
            assert!(created["id"].as_i64().unwrap() < 0);
            assert_eq!(created["material"], json!([1, 2]));
        });
    }

    #[test]
    fn online_child_collision_recovery_keeps_references_and_archives_orphans() {
        tauri::async_runtime::block_on(async {
            let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
                .connect("sqlite::memory:").await.unwrap();
            sqlx::migrate!("./migrations").run(&pool).await.unwrap();
            let db = sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            let material = crate::services::domain_service::resource("Material").unwrap();
            let core = crate::services::domain_service::resource("Bohrkern").unwrap();
            let archive = std::env::temp_dir().join(format!("gate-collision-test-{}", uuid::Uuid::new_v4()));
            let old = json!({"id":3,"name":"Legacy","beschreibung":"Old"});
            let new = json!({"id":3,"name":"Server","beschreibung":"New"});
            mirror_diagnostic_save(&db, material, vec![old.clone()], true).await.unwrap();
            assert!(mirror_diagnostic_save(&db, material, vec![new.clone()], true).await.is_err());
            mirror_diagnostic_save_recovering(&db, material, vec![new.clone()], true, Some(&archive)).await.unwrap();
            assert_eq!(get(&db, material, 3).await.unwrap(), new);
            let backup = std::fs::read_dir(&archive).unwrap().next().unwrap().unwrap().path();
            let saved: Value = serde_json::from_slice(&std::fs::read(backup).unwrap()).unwrap();
            assert_eq!(saved["record"], old);
            mirror_diagnostic_save(&db, material, vec![new.clone()], true).await.unwrap();
            assert_eq!(std::fs::read_dir(&archive).unwrap().count(), 1);
            let core_old = json!({"id":11,"name":"Legacy core","anzahlProben":null,"fotos":[],"material":[]});
            let core_new = json!({"id":11,"name":"Server core","anzahlProben":null,"fotos":[],"material":[3]});
            mirror_diagnostic_save(&db, core, vec![core_old], true).await.unwrap();
            mirror_diagnostic_save_recovering(&db, core, vec![core_new], true, Some(&archive)).await.unwrap();
            assert_eq!(get(&db, core, 11).await.unwrap()["material"], json!([3]));
            assert!(mirror_diagnostic_save_recovering(&db, material, vec![json!({"id":3,"name":"Other","beschreibung":""})], true, Some(&archive)).await.is_err());
            assert_eq!(get(&db, material, 3).await.unwrap(), new);
            update(&db, core, 11, json!({"name":"Pending offline edit"})).await.unwrap();
            assert!(mirror_diagnostic_save_recovering(&db, core, vec![json!({"id":11,"name":"Other","anzahlProben":null,"fotos":[],"material":[]})], true, Some(&archive)).await.is_err());
            assert_eq!(get(&db, core, 11).await.unwrap()["name"], json!("Pending offline edit"));
            std::fs::remove_dir_all(archive).unwrap();
        });
    }

    #[test]
    fn bohrkern_recovery_ignores_unrelated_queued_creates_but_protects_links() {
        tauri::async_runtime::block_on(async {
            use crate::{services::domain_service as domain, entities::client_sync_outbox as outbox};
            let options = sqlx::sqlite::SqliteConnectOptions::new().in_memory(true).foreign_keys(true);
            let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
                .connect_with(options).await.unwrap();
            sqlx::migrate!("./migrations").run(&pool).await.unwrap();
            let db = sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            let core = domain::resource("Bohrkern").unwrap();
            let drilling = domain::resource("Kernbohrung").unwrap();
            let probe = domain::resource("Probe").unwrap();
            let archive = std::env::temp_dir().join(format!("gate-core-recovery-{}", uuid::Uuid::new_v4()));
            let old = json!({"id":14,"name":"Legacy core","anzahlProben":null,"fotos":[],"material":[]});
            let new = json!({"id":14,"name":"Server core","anzahlProben":null,"fotos":[],"material":[]});
            mirror_diagnostic_save(&db, core, vec![old.clone()], true).await.unwrap();
            let unrelated = create(&db, drilling, json!({"datum":"2026-12-11","bemerkung":"Unrelated offline drilling"})).await.unwrap();
            let unrelated_probe = create(&db, probe, json!({"probenbezeichnung":"Unrelated offline probe"})).await.unwrap();
            let pending = outbox::Entity::find().all(&db).await.unwrap();
            assert_eq!(pending.len(), 2);
            assert!(pending.iter().all(|op| op.status == "pending" && op.attempt_count == 0 && op.payload_json.is_none()));
            mirror_diagnostic_save_recovering(&db, core, vec![new.clone()], true, Some(&archive)).await.unwrap();
            assert_eq!(get(&db, core, 14).await.unwrap()["name"], json!("Server core"));
            assert_eq!(get(&db, drilling, unrelated["id"].as_i64().unwrap()).await.unwrap(), unrelated);
            assert_eq!(get(&db, probe, unrelated_probe["id"].as_i64().unwrap()).await.unwrap(), unrelated_probe);
            assert_eq!(outbox::Entity::find().all(&db).await.unwrap().len(), pending.len());
            assert_eq!(std::fs::read_dir(&archive).unwrap().count(), 1);
            // A previously attempted create may contain a historical reference;
            // do not infer safety from its current row.
            let operation = pending.iter().find(|op| op.entity_table == drilling.table).unwrap().clone();
            let mut active = operation.clone().into_active_model();
            active.status = sea_orm::Set("sending".to_owned());
            active.attempt_count = sea_orm::Set(1);
            active.update(&db).await.unwrap();
            let blocked = mirror_diagnostic_save_recovering(&db, core, vec![old.clone()], true, Some(&archive)).await.unwrap_err();
            assert!(blocked.contains("offene Synchronisationsoperation"));
            let mut active = operation.into_active_model();
            active.status = sea_orm::Set("pending".to_owned());
            active.attempt_count = sea_orm::Set(0);
            active.update(&db).await.unwrap();
            // A removed online link still has its original ID in the pending field patch.
            let mut positive = unrelated.clone();
            positive["id"] = json!(90);
            positive["bohrkern"] = json!(14);
            mirror_diagnostic_save(&db, drilling, vec![positive], true).await.unwrap();
            update(&db, drilling, 90, json!({"bohrkern":null})).await.unwrap();
            let blocked = mirror_diagnostic_save_recovering(&db, core, vec![old.clone()], true, Some(&archive)).await.unwrap_err();
            assert!(blocked.contains("ausstehende Verknüpfungsänderungen"));
            // Return the positive record to its server value, then remove the
            // test fixture before the separate live-reference case.
            update(&db, drilling, 90, json!({"bohrkern":14})).await.unwrap();
            delete(&db, drilling, 90).await.unwrap();
            // Live references remain protected even for never-sent creates.
            let linked = create(&db, drilling, json!({"datum":"2026-12-11","bohrkern":14})).await.unwrap();
            let blocked = mirror_diagnostic_save_recovering(&db, core, vec![old], true, Some(&archive)).await.unwrap_err();
            assert!(blocked.contains("verweist auf ID 14"));
            assert_eq!(get(&db, drilling, linked["id"].as_i64().unwrap()).await.unwrap()["bohrkern"], json!(14));
            assert_eq!(get(&db, core, 14).await.unwrap()["name"], json!("Server core"));
            assert_eq!(std::fs::read_dir(&archive).unwrap().count(), 1);
            std::fs::remove_dir_all(archive).unwrap();
        });
    }

    #[test]
    fn diagnostic_online_mirror_is_atomic_and_refuses_id_collision() {
        tauri::async_runtime::block_on(async {
            let options = sqlx::sqlite::SqliteConnectOptions::new()
                .in_memory(true).foreign_keys(true);
            let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
                .connect_with(options).await.unwrap();
            sqlx::migrate!("./migrations").run(&pool).await.unwrap();
            let db = sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            let projekt = crate::services::domain_service::resource("Projekt").unwrap();
            let bauwerk = crate::services::domain_service::resource("Bauwerk").unwrap();
            let stelle = crate::services::domain_service::resource("Untersuchungsstelle").unwrap();
            let p = create(&db, projekt, json!({"name":"Testprojekt","projektnummer":"T-1","bezeichnung":"Test"})).await.unwrap();
            let b = create(&db, bauwerk, json!({"bezeichnung":"Testbauwerk","projekt":[p["id"]]})).await.unwrap();
            let row = json!({"id":42,"name":"Pfeiler","bemerkung":"","bauwerk":b["id"],"projekt":p["id"],"media":[]});
            assert_eq!(mirror_diagnostic_save(&db, stelle, vec![row.clone()], true).await.unwrap().written, 1);
            assert!(mirror_diagnostic_save(&db, stelle, vec![row.clone()], true).await.is_err());
            let mut bad = row.clone();
            bad["name"] = json!("Should roll back");
            bad["media"] = json!([999999]);
            assert!(mirror_diagnostic_save(&db, stelle, vec![bad], false).await.is_err());
            assert_eq!(get(&db, stelle, 42).await.unwrap()["name"], json!("Pfeiler"));
        });
    }

    #[test]
    fn offline_investigation_attachments_are_linked_and_tracked() {
        tauri::async_runtime::block_on(async {
            use crate::{services::domain_service as domain, repositories::sync_repository as sync};
            let options = sqlx::sqlite::SqliteConnectOptions::new().in_memory(true).foreign_keys(true);
            let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
                .connect_with(options).await.unwrap();
            sqlx::migrate!("./migrations").run(&pool).await.unwrap();
            let db = sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            let p = create(&db, domain::resource("Projekt").unwrap(), json!({"name":"P", "projektnummer":"P1", "bezeichnung":"P"})).await.unwrap();
            let b = create(&db, domain::resource("Bauwerk").unwrap(), json!({"bezeichnung":"B", "projekt":[p["id"]]})).await.unwrap();
            let stelle = create(&db, domain::resource("Untersuchungsstelle").unwrap(), json!({"name":"S", "bauwerk":b["id"], "projekt":p["id"]})).await.unwrap();
            let chloride = domain::resource("Chloridanalyse").unwrap();
            let drilling = domain::resource("Kernbohrung").unwrap();
            let local_chlor = create(&db, chloride, json!({"datum":"2026-12-10", "bauwerk":b["id"], "projekt":p["id"], "untersuchungsstelle":stelle["id"]})).await.unwrap();
            let local_core = create(&db, drilling, json!({"datum":"2026-12-10", "bauwerk":b["id"], "projekt":p["id"], "untersuchungsstelle":stelle["id"]})).await.unwrap();
            // Make a positive-ID, clean local snapshot as if downloaded from Django.
            let mut positive = local_chlor.clone(); positive["id"] = json!(9);
            import(&db, chloride, vec![positive.clone()]).await.unwrap();
            let report = create_investigation_attachment(&db, json!({"name":"Report", "datei":"local-media/test.pdf", "media_type":"document", "file_format":"pdf", "model_name":"chloridanalyse", "model_pk":9}), "pruefberichte").await.unwrap();
            let image = create_investigation_attachment(&db, json!({"name":"Photo", "datei":"local-media/test.jpg", "media_type":"image", "model_name":"kernbohrung", "model_pk":local_core["id"]}), "bilder").await.unwrap();
            let chloride_photo = create_investigation_attachment(&db, json!({"name":"Chloride photo", "datei":"local-media/chloride.png", "media_type":"image", "model_name":"chloridanalyse", "model_pk":9}), "bilder").await.unwrap();
            let report_id = report["id"].as_i64().unwrap();
            let image_id = image["id"].as_i64().unwrap();
            let chloride_photo_id = chloride_photo["id"].as_i64().unwrap();
            assert!(report_id < 0 && image_id < report_id && chloride_photo_id < image_id);
            assert_eq!(get(&db, chloride, 9).await.unwrap()["bilder"], json!([chloride_photo_id]));
            assert_eq!(get(&db, domain::resource("Media").unwrap(), chloride_photo_id).await.unwrap()["media_type"], json!("image"));
            assert_eq!(report["media_type"], json!("document"));
            assert_eq!(report["file_format"], json!("pdf"));
            assert_eq!(report["bauwerk"], b["id"]);
            assert_eq!(get(&db, chloride, 9).await.unwrap()["pruefberichte"], json!([report_id]));
            assert_eq!(get(&db, drilling, local_core["id"].as_i64().unwrap()).await.unwrap()["bilder"], json!([image_id]));
            assert_eq!(sync::keep_local_reason(&db, chloride.table, 9).await.unwrap(), Some("changes"));
            let unchanged = mirror(&db, chloride, vec![positive], false).await.unwrap();
            assert_eq!(unchanged.written, 0);
            assert_eq!(get(&db, chloride, 9).await.unwrap()["pruefberichte"], json!([report_id]));
            // Unlink preserves the physical media reference for recovery/synchronization.
            update(&db, chloride, 9, json!({"pruefberichte":[]})).await.unwrap();
            assert_eq!(get(&db, chloride, 9).await.unwrap()["pruefberichte"], json!([]));
            let media = domain::resource("Media").unwrap();
            assert_eq!(get(&db, media, report_id).await.unwrap()["datei"], json!("local-media/test.pdf"));
            let count = list(&db, media, vec![]).await.unwrap().len();
            assert!(create_investigation_attachment(&db, json!({"name":"Bad", "datei":"local-media/bad.jpg", "media_type":"image", "model_name":"kernbohrung", "model_pk":99999}), "bilder").await.is_err());
            assert_eq!(list(&db, media, vec![]).await.unwrap().len(), count);
        });
    }

    #[test]
    fn nullable_document_preview_is_imported_as_empty_string() {
        tauri::async_runtime::block_on(async {
            let options = sqlx::sqlite::SqliteConnectOptions::new().in_memory(true).foreign_keys(true);
            let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
                .connect_with(options).await.unwrap();
            sqlx::migrate!("./migrations").run(&pool).await.unwrap();
            let db = sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
            let media = crate::services::domain_service::resource("Media").unwrap();
            let row = json!({"id":28, "name":"Report", "beschreibung":null,
                "local_id":null, "datei":"http://localhost/report.pdf", "hochgeladen_von":null,
                "hochgeladen_am":"2026-12-10T12:00:00Z", "zuletzt_geaendert_am":"2026-12-10T12:00:00Z",
                "model_name":"chloridanalyse", "model_pk":9, "bauwerk":null,
                "media_type":"document", "file_format":"pdf", "preview":"", "preview_image":null});
            import(&db, media, vec![row]).await.unwrap();
            let saved = get(&db, media, 28).await.unwrap();
            assert_eq!(saved["preview_image"], json!(""));
            assert_eq!(saved["beschreibung"], json!(""));
            assert_eq!(saved["hochgeladen_von"], json!(""));
            assert_eq!(saved["file_format"], json!("pdf"));
            assert!(saved["local_id"].is_null());
            assert!(saved["bauwerk"].is_null());
            assert_eq!(normalize_media_blank("bauwerksdiagnostik_media", "name", Value::Null), Value::Null);
        });
    }

    #[test]
    fn datetime_from_django_becomes_naive_utc() {
        let col = ColumnInfo {
            name: "hochgeladen_am".to_string(), sql_type: "datetime".into(),
            not_null: true, has_default: false, primary_key: false,
        };
        assert_eq!(normalize(json!("2026-11-15T10:00:00+02:00"), &col).unwrap(),
            json!("2026-11-15T08:00:00"));
    }
}
