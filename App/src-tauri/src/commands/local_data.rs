//! Tauri IPC boundary: no database SQL or business rules here.
use serde_json::Value;
use tauri::{State, Manager};
use crate::{db::ClientDb, repositories::domain_repository as repo, services::{domain_service, media_service}};

#[tauri::command]
pub async fn local_list(db: State<'_, ClientDb>, resource: String, filters: Option<Value>) -> Result<Vec<Value>,String> {
    let spec = domain_service::resource(&resource)?;
    let mut where_fields = Vec::new();
    if let Some(Value::Object(map)) = filters {
        for (name, val) in map {
            if val.is_null() { continue; }
            let column = if resource.eq_ignore_ascii_case("Probe") && name == "bauwerk" { "bauwerk_id_id".to_string() }
                else if resource.eq_ignore_ascii_case("Probe") && name == "projekt" { "projekt_id_id".to_string() }
                else if name.ends_with("_id") { name } else { format!("{name}_id") };
            where_fields.push((column, val));
        }
    }
    repo::list(&db.0, spec, where_fields).await
}
#[tauri::command]
pub async fn local_get(db: State<'_, ClientDb>, resource: String, id: i64) -> Result<Value,String> {
    repo::get(&db.0, domain_service::resource(&resource)?, id).await
}
#[tauri::command]
pub async fn local_create(db: State<'_, ClientDb>, resource: String, data: Value) -> Result<Value,String> {
    let spec = domain_service::resource(&resource)?;
    let validated = domain_service::prepare_for_save(&db.0, spec, data, true).await?;
    repo::create(&db.0, spec, validated).await
}
#[tauri::command]
pub async fn local_update(db: State<'_, ClientDb>, resource: String, id: i64, data: Value) -> Result<Value,String> {
    let spec = domain_service::resource(&resource)?;
    let validated = domain_service::prepare_for_save(&db.0, spec, data, false).await?;
    repo::update(&db.0, spec, id, validated).await
}
#[tauri::command]
pub async fn local_delete(app: tauri::AppHandle, db: State<'_, ClientDb>, resource: String, id: i64) -> Result<(),String> {
    let files = repo::delete(&db.0, domain_service::resource(&resource)?, id).await?;
    media_service::remove_files(&app, &files);
    Ok(())
}
/// Offline delete of a synchronized record, sent with the next sync.
#[tauri::command]
pub async fn local_soft_delete(app: tauri::AppHandle, db: State<'_, ClientDb>, resource: String, id: i64) -> Result<(),String> {
    let spec = domain_service::resource(&resource)?;
    let files = if spec.table == domain_service::MEDIA_TABLE { repo::delete_media_offline(&db.0, id).await? }
        else { repo::soft_delete(&db.0, spec, id).await? };
    media_service::remove_files(&app, &files);
    Ok(())
}
#[tauri::command]
pub async fn local_import(db: State<'_, ClientDb>, resource: String, records: Vec<Value>) -> Result<usize,String> {
    repo::import(&db.0, domain_service::resource(&resource)?, records).await
}
/// Saves records returned by the server into the app database.
/// `online_save`: true after the user saved online (overwrite, clear unsent changes),
/// false for downloads (records with unsent changes or a conflict are kept).
#[tauri::command]
pub async fn local_mirror(app: tauri::AppHandle, db: State<'_, ClientDb>, resource: String, records: Vec<Value>,
    online_save: Option<bool>, strict_create: Option<bool>, recover_collision: Option<bool>) -> Result<repo::MirrorResult,String> {
    let spec = domain_service::resource(&resource)?;
    if let Some(creating) = strict_create {
        if creating && recover_collision.unwrap_or(false) && matches!(spec.table, "bauwerksdiagnostik_bohrkern" | "bauwerksdiagnostik_probe" | "bauwerksdiagnostik_material") {
            let archive = app.path().app_data_dir().map_err(|e| e.to_string())?.join("id-collision-backups");
            return repo::mirror_diagnostic_save_recovering(&db.0, spec, records, true, Some(&archive)).await;
        }
        return repo::mirror_diagnostic_save(&db.0, spec, records, creating).await;
    }
    repo::mirror(&db.0, spec, records, online_save.unwrap_or(false)).await
}
#[tauri::command]
pub async fn local_import_links(db: State<'_, ClientDb>, resource: String, records: Vec<Value>) -> Result<(),String> {
    repo::import_links(&db.0, domain_service::resource(&resource)?, records).await
}
#[tauri::command]
pub async fn local_save_media(app: tauri::AppHandle, db: State<'_, ClientDb>, metadata: Value, content_base64: String, mime: String) -> Result<Value,String> {
    media_service::save(&app, &db, metadata, content_base64, mime).await
}
#[tauri::command]
pub async fn local_attach_media(app: tauri::AppHandle, db: State<'_, ClientDb>, id: i64, content_base64: String, mime: String) -> Result<(),String> {
    media_service::attach(&app, &db, id, content_base64, mime).await
}
#[tauri::command]
pub async fn local_read_media(app: tauri::AppHandle, db: State<'_, ClientDb>, id: i64) -> Result<String,String> {
    media_service::read(&app, &db, id).await
}

/// Creates a Bohrkern and links it to a Kernbohrung atomically.
/// Passing an existing Bohrkern ID can recover a previously orphaned local record.
#[tauri::command]
pub async fn local_create_or_link_bohrkern(
    db: State<'_, ClientDb>,
    kernbohrung_id: i64,
    name: String,
    existing_bohrkern_id: Option<i64>,
) -> Result<Value, String> {
    crate::repositories::kernbohrung_repository::create_or_link(
        &db.0, kernbohrung_id, &name, existing_bohrkern_id
    ).await
}

/// Check whether a local record has edits that must be synchronized first.
#[tauri::command]
pub async fn local_pending_reason(db: State<'_, ClientDb>, resource: String, id: i64) -> Result<Option<String>, String> {
    let spec = domain_service::resource(&resource)?;
    Ok(crate::repositories::sync_repository::keep_local_reason(&db.0, spec.table, id).await?.map(str::to_owned))
}
