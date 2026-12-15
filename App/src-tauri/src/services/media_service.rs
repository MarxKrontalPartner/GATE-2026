//! Local file bytes are stored beside SQLite in Tauri's application-data folder.
//! Files added offline are uploaded by the app's syncService.
use std::{fs, path::{Path, PathBuf}};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::Value;
use tauri::Manager;
use uuid::Uuid;
use crate::{db::ClientDb, repositories::domain_repository, services::domain_service};

fn media_dir(app: &tauri::AppHandle) -> Result<PathBuf,String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let dir = base.join("local-media");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}
fn decode(text: &str) -> Result<Vec<u8>, String> {
    // Avoid accidental multi-gigabyte allocations through the Tauri command.
    if text.len() > 128 * 1024 * 1024 { return Err("File exceeds the 96 MB local transfer limit".into()); }
    STANDARD.decode(text).map_err(|e| e.to_string())
}
fn extension(mime: &str) -> &'static str {
    match mime { "image/jpeg" => "jpg", "image/png" => "png", "image/webp" => "webp", "image/gif" => "gif", "image/bmp" => "bmp", "image/heic" | "image/heif" => "heic", "image/tiff" => "tiff", "application/pdf" => "pdf", "video/mp4" => "mp4", "text/plain" => "txt", _ => "bin" }
}

/// Keeps the extension of the original file name (docx, csv, … have no entry in
/// `extension`); it decides how the file is shown and uploaded later.
fn file_extension(name: Option<&str>, mime: &str) -> String {
    name.and_then(|n| Path::new(n).extension()).and_then(|e| e.to_str())
        .filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map_or_else(|| extension(mime).to_owned(), str::to_lowercase)
}

/// Deletes files of removed media records. A file that cannot be deleted is only
/// reported: the records are already gone.
pub fn remove_files(app: &tauri::AppHandle, files: &[String]) {
    let Ok(dir) = media_dir(app) else { return };
    for name in files.iter().filter_map(|file| file.strip_prefix("local-media/")) {
        if name.contains('/') || name.contains('\\') || name.contains("..") { continue; }
        if let Err(e) = fs::remove_file(dir.join(name)) { eprintln!("[GATE] {name} not deleted: {e}"); }
    }
}

/// Saves a photo or file added offline. `metadata`: the media fields plus
/// `dateiname` (original file name) and `link_field` (field of the record given by
/// model_name/model_pk it is added to, e.g. "bilder").
pub async fn save(app: &tauri::AppHandle, db: &ClientDb, metadata: Value, content_base64: String, mime: String) -> Result<Value,String> {
    let mut data = metadata.as_object().ok_or("Expected media metadata object")?.clone();
    let attachment = data.remove("attachment_field").and_then(|v| v.as_str().map(str::to_owned));
    eprintln!("[GATE media] Rust local_save_media: decode");
    let bytes = decode(&content_base64)?;
    if bytes.is_empty() { return Err("Datei ist leer".into()); }
    let filename = format!("{}.{}", Uuid::new_v4(), file_extension(data.get("dateiname").and_then(Value::as_str), &mime));
    let filepath = media_dir(app)?.join(&filename);
    fs::write(&filepath, &bytes).map_err(|e| format!("Lokale Datei: {e}"))?;
    eprintln!("[GATE media] Rust local_save_media: bytes written, saving database");
    data.insert("datei".into(), Value::String(format!("local-media/{filename}")));
    data.entry("hochgeladen_von").or_insert(Value::String("Offline client".into()));
    let result = if let Some(field) = attachment {
        domain_repository::create_investigation_attachment(&db.0, Value::Object(data), &field).await
    } else {
        domain_repository::create_media(&db.0, Value::Object(data)).await
    };
    if result.is_err() { let _ = fs::remove_file(&filepath); }
    eprintln!("[GATE media] Rust local_save_media: database {}", if result.is_ok() { "done" } else { "failed" });
    result
}

pub async fn attach(app: &tauri::AppHandle, db: &ClientDb, id: i64, content_base64: String, mime: String) -> Result<(),String> {
    // Re-running the initial download must not replace an existing local file.
    let old = domain_repository::get(&db.0, domain_service::resource("Media")?, id).await?;
    if let Some(file) = old.get("datei").and_then(Value::as_str).and_then(|s|s.strip_prefix("local-media/")) {
        if !file.contains('/') && !file.contains('\\') && media_dir(app)?.join(file).exists() { return Ok(()); }
    }
    let bytes = decode(&content_base64)?;
    let server_path = old.get("datei").and_then(Value::as_str);
    let filename = format!("{}.{}", Uuid::new_v4(), file_extension(server_path, &mime));
    let filepath = media_dir(app)?.join(&filename);
    fs::write(&filepath, &bytes).map_err(|e| e.to_string())?;
    let data = serde_json::json!({"datei": format!("local-media/{filename}")});
    let res = domain_repository::update(&db.0, domain_service::resource("Media")?, id, data).await;
    if res.is_err() { let _ = fs::remove_file(&filepath); }
    res.map(|_| ())
}

pub async fn read(app: &tauri::AppHandle, db: &ClientDb, id: i64) -> Result<String,String> {
    let row = domain_repository::get(&db.0, domain_service::resource("Media")?, id).await?;
    let relative = row.get("datei").and_then(Value::as_str).ok_or("Media has no local file")?;
    let filename = relative.strip_prefix("local-media/").ok_or("This media file has not been downloaded for offline use")?;
    // Files are random UUIDs in one directory; refuse user-controlled path components.
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") { return Err("Invalid local media path".into()); }
    let bytes = fs::read(media_dir(app)?.join(filename)).map_err(|e| e.to_string())?;
    Ok(STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::file_extension;

    #[test]
    fn original_extension_is_kept_when_it_is_safe() {
        assert_eq!(file_extension(Some("Prüfbericht 1.DOCX"), "application/octet-stream"), "docx");
        assert_eq!(file_extension(Some("foto"), "image/jpeg"), "jpg");
        assert_eq!(file_extension(Some("x.../../a b"), "image/png"), "png");
        assert_eq!(file_extension(None, ""), "bin");
    }
}
