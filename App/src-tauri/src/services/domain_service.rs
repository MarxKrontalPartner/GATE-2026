//! Whitelisted domain resources and relationship definitions.
//! assetverwaltung provides references; diagnostic forms are our editing focus.

#[derive(Clone, Copy)]
pub struct Relation {
    pub property: &'static str,
    pub table: &'static str,
    pub parent_key: &'static str,
    pub target_key: &'static str,
}

#[derive(Clone, Copy)]
pub struct DomainResource {
    pub table: &'static str,
    pub relations: &'static [Relation],
}

const fn rel(property: &'static str, table: &'static str, parent: &'static str, target: &'static str) -> Relation {
    Relation { property, table, parent_key: parent, target_key: target }
}
const BAUWERK: &[Relation] = &[rel("projekt", "assetverwaltung_bauwerk_projekt", "bauwerk_id", "projekt_id")];
const STELLE: &[Relation] = &[rel("media", "bauwerksdiagnostik_untersuchungsstelle_media", "untersuchungsstelle_id", "media_id")];
const BOHRKERN: &[Relation] = &[
    rel("fotos", "bauwerksdiagnostik_bohrkern_fotos", "bohrkern_id", "media_id"),
    rel("material", "bauwerksdiagnostik_bohrkern_material", "bohrkern_id", "material_id"),
];
const PROBE: &[Relation] = &[
    rel("foto", "bauwerksdiagnostik_probe_foto", "probe_id", "media_id"),
    rel("material", "bauwerksdiagnostik_probe_material", "probe_id", "material_id"),
];
const RISS: &[Relation] = &[
    rel("bearbeiter", "bauwerksdiagnostik_rissbreitenmessung_bearbeiter", "rissbreitenmessung_id", "person_id"),
    rel("bilder", "bauwerksdiagnostik_rissbreitenmessung_bilder", "rissbreitenmessung_id", "media_id"),
];
const RUECK: &[Relation] = &[
    rel("bearbeiter", "bauwerksdiagnostik_rueckprallhammer_bearbeiter", "rueckprallhammer_id", "person_id"),
    rel("bilder", "bauwerksdiagnostik_rueckprallhammer_bilder", "rueckprallhammer_id", "media_id"),
    rel("messprotokolle", "bauwerksdiagnostik_rueckprallhammer_messprotokolle", "rueckprallhammer_id", "media_id"),
];
const KERN: &[Relation] = &[
    rel("bearbeiter", "bauwerksdiagnostik_kernbohrung_bearbeiter", "kernbohrung_id", "person_id"),
    rel("bilder", "bauwerksdiagnostik_kernbohrung_bilder", "kernbohrung_id", "media_id"),
];
const CHLOR: &[Relation] = &[
    rel("bearbeiter", "bauwerksdiagnostik_chloridanalyse_bearbeiter", "chloridanalyse_id", "person_id"),
    rel("bilder", "bauwerksdiagnostik_chloridanalyse_bilder", "chloridanalyse_id", "media_id"),
    rel("pruefberichte", "bauwerksdiagnostik_chloridanalyse_pruefberichte", "chloridanalyse_id", "media_id"),
];
const DRUCK: &[Relation] = &[
    rel("bearbeiter", "bauwerksdiagnostik_druckfestigkeitspruefung_bearbeiter", "druckfestigkeitspruefung_id", "person_id"),
    rel("bilder", "bauwerksdiagnostik_druckfestigkeitspruefung_bilder", "druckfestigkeitspruefung_id", "media_id"),
];

pub const STELLE_TABLE: &str = "bauwerksdiagnostik_untersuchungsstelle";
pub const MEDIA_TABLE: &str = "bauwerksdiagnostik_media";

/// The investigation tables; each has a foreign key to an Untersuchungsstelle.
pub const FORM_RESOURCES: &[&str] = &[
    "Rueckprallhammer", "Kernbohrung", "Rissbreitenmessung", "Chloridanalyse", "Druckfestigkeitspruefung",
];

/// Foreign keys from investigations to a single media record: (table, column, API field).
pub const MEDIA_FOREIGN_KEYS: &[(&str, &str, &str)] = &[
    ("bauwerksdiagnostik_rueckprallhammer", "titelBild_id", "titelBild"),
    ("bauwerksdiagnostik_kernbohrung", "titelBild_id", "titelBild"),
    ("bauwerksdiagnostik_rissbreitenmessung", "titelBild_id", "titelBild"),
    ("bauwerksdiagnostik_chloridanalyse", "titelBild_id", "titelBild"),
    ("bauwerksdiagnostik_druckfestigkeitspruefung", "titelBild_id", "titelBild"),
    ("bauwerksdiagnostik_druckfestigkeitspruefung", "pruefbericht_id", "pruefbericht"),
];

/// Link tables between records and their media.
pub const MEDIA_LINK_TABLES: &[&str] = &[
    "bauwerksdiagnostik_bohrkern_fotos",
    "bauwerksdiagnostik_chloridanalyse_bilder",
    "bauwerksdiagnostik_chloridanalyse_pruefberichte",
    "bauwerksdiagnostik_druckfestigkeitspruefung_bilder",
    "bauwerksdiagnostik_kernbohrung_bilder",
    "bauwerksdiagnostik_probe_foto",
    "bauwerksdiagnostik_rissbreitenmessung_bilder",
    "bauwerksdiagnostik_rueckprallhammer_bilder",
    "bauwerksdiagnostik_rueckprallhammer_messprotokolle",
    "bauwerksdiagnostik_untersuchungsstelle_media",
];

/// Synced fields that refer to another synchronized record. While that record
/// has a temporary (negative) id, the field cannot be sent.
pub const SYNCED_REFERENCES: &[&str] = &["untersuchungsstelle", "bohrkern", "probe", "titelBild", "pruefbericht"];
pub const SYNCED_MEDIA_ARRAYS: &[&str] = &["bilder", "pruefberichte", "foto", "fotos"];

/// `model_name` (lower case) of media that belong to a record of `table`.
pub fn media_model_name(table: &str) -> &str {
    table.strip_prefix("bauwerksdiagnostik_").unwrap_or(table)
}

pub fn resource(name: &str) -> Result<DomainResource, String> {
    let lowered = name.trim().to_lowercase();
    let (table, relations): (&'static str, &'static [Relation]) = match lowered.as_str() {
        "bauwerk" => ("assetverwaltung_bauwerk", BAUWERK),
        "projekt" => ("assetverwaltung_projekt", &[]),
        "person" | "bearbeiter" => ("assetverwaltung_person", &[]),
        "firma" => ("assetverwaltung_firma", &[]),
        "untersuchungsstelle" => ("bauwerksdiagnostik_untersuchungsstelle", STELLE),
        "bohrkern" => ("bauwerksdiagnostik_bohrkern", BOHRKERN),
        "probe" => ("bauwerksdiagnostik_probe", PROBE),
        "material" => ("bauwerksdiagnostik_material", &[]),
        "media" => ("bauwerksdiagnostik_media", &[]),
        "rissbreitenmessung" => ("bauwerksdiagnostik_rissbreitenmessung", RISS),
        "rueckprallhammer" => ("bauwerksdiagnostik_rueckprallhammer", RUECK),
        "kernbohrung" => ("bauwerksdiagnostik_kernbohrung", KERN),
        "chloridanalyse" => ("bauwerksdiagnostik_chloridanalyse", CHLOR),
        "druckfestigkeitspruefung" => ("bauwerksdiagnostik_druckfestigkeitspruefung", DRUCK),
        _ => return Err(format!("Unsupported local resource: {name}")),
    };
    Ok(DomainResource { table, relations })
}

/// Field-level sync configuration for one domain table.
/// `fields` must match the server model's `EDITABLE` list (API names).
#[derive(Clone, Copy)]
pub struct SyncSpec {
    /// Path of the Django sync action, relative to the API base URL.
    pub endpoint: &'static str,
    /// Path for creating records (POST, accepts a list), relative to the API base URL.
    pub create_endpoint: &'static str,
    pub fields: &'static [&'static str],
}

// Sync field lists: must match the server models' EDITABLE lists (API names,
// including the selected forms' M2M fields). Media links are also set when files are uploaded.
const RUECK_SYNC_FIELDS: &[&str] = &[
    "hammertyp", "schlagrichtung", "oberflaecheGeschliffen", "kalibriertAm",
    "messreihe", "medianRueckprallwert", "datum", "zeit", "bemerkung",
    "lufttemperatur", "luftfeuchte", "abgeschlossen", "is_deleted",
    "untersuchungsstelle", "projekt", "bauwerk", "titelBild",
];
const KERN_SYNC_FIELDS: &[&str] = &[
    "datum", "zeit", "bemerkung", "lufttemperatur", "luftfeuchte", "abgeschlossen", "is_deleted",
    "untersuchungsstelle", "projekt", "bauwerk", "titelBild",
    "durchmesser", "bohrlaenge", "neigungswinkel", "kuehlung", "verschlussmaterial",
    "bohrkern", "schichtaufbau", "bewehrungAngeschnitten", "kernVollstaendig", "bilder", "bearbeiter",
];
const RISS_SYNC_FIELDS: &[&str] = &[
    "datum", "zeit", "bemerkung", "lufttemperatur", "luftfeuchte", "abgeschlossen", "is_deleted",
    "untersuchungsstelle", "projekt", "bauwerk", "titelBild",
    "messmittel", "risse", "maxRissbreite", "monitoringEmpfohlen",
];
const CHLOR_SYNC_FIELDS: &[&str] = &[
    "datum", "zeit", "bemerkung", "lufttemperatur", "luftfeuchte", "abgeschlossen", "is_deleted",
    "untersuchungsstelle", "projekt", "bauwerk", "titelBild",
    "probe", "pruefstelle", "analyseverfahren", "chloridgehaltZement",
    "zementgehaltAnnahme", "grenzwertUeberschritten", "bilder", "pruefberichte", "bearbeiter",
];
const DRUCK_SYNC_FIELDS: &[&str] = &[
    "datum", "zeit", "bemerkung", "lufttemperatur", "luftfeuchte", "abgeschlossen", "is_deleted",
    "untersuchungsstelle", "projekt", "bauwerk", "titelBild",
    "probe", "pruefalter", "lagerung", "bruchlast", "druckfestigkeit", "bruchbild",
    "pruefbericht",
];
const STELLE_SYNC_FIELDS: &[&str] = &[
    "name", "bemerkung", "lagenbezugHoehe", "hoehe", "lagenbezugAbstand1", "abstand1",
    "lagenbezugAbstand2", "abstand2", "projekt", "bauwerk", "is_deleted",
];
// Offline deletes of media are sent with DELETE, not as a field.
const MEDIA_SYNC_FIELDS: &[&str] = &["name", "beschreibung", "local_id"];

/// All tables that are synchronized field by field (offline edit and create).
pub const SYNCED_TABLES: &[&str] = &[
    "bauwerksdiagnostik_rueckprallhammer",
    "bauwerksdiagnostik_kernbohrung",
    "bauwerksdiagnostik_rissbreitenmessung",
    "bauwerksdiagnostik_chloridanalyse",
    "bauwerksdiagnostik_druckfestigkeitspruefung",
    STELLE_TABLE,
    MEDIA_TABLE,
    BOHRKERN_TABLE,
    PROBE_TABLE,
];

/// Tables whose local edits are recorded in the outbox and sent as patches.
pub fn sync_spec(table: &str) -> Option<SyncSpec> {
    let (endpoint, create_endpoint, fields) = match table {
        "bauwerksdiagnostik_rueckprallhammer" =>
            ("bwd/RueckprallHammer/sync/", "bwd/RueckprallHammer/", RUECK_SYNC_FIELDS),
        "bauwerksdiagnostik_kernbohrung" =>
            ("bwd/Kernbohrung/sync/", "bwd/Kernbohrung/", KERN_SYNC_FIELDS),
        "bauwerksdiagnostik_rissbreitenmessung" =>
            ("bwd/Rissbreitenmessung/sync/", "bwd/Rissbreitenmessung/", RISS_SYNC_FIELDS),
        "bauwerksdiagnostik_chloridanalyse" =>
            ("bwd/Chloridanalyse/sync/", "bwd/Chloridanalyse/", CHLOR_SYNC_FIELDS),
        "bauwerksdiagnostik_druckfestigkeitspruefung" =>
            ("bwd/Druckfestigkeitspruefung/sync/", "bwd/Druckfestigkeitspruefung/", DRUCK_SYNC_FIELDS),
        STELLE_TABLE =>
            ("bwd/Untersuchungsstelle/sync/", "bwd/Untersuchungsstelle/", STELLE_SYNC_FIELDS),
        MEDIA_TABLE => ("bwd/Media/sync/", "bwd/Media/", MEDIA_SYNC_FIELDS),
        BOHRKERN_TABLE => ("bwd/Bohrkern/sync/", "bwd/Bohrkern/", BOHRKERN_LOCAL_FIELDS),
        PROBE_TABLE => ("bwd/Probe/sync/", "bwd/Probe/", PROBE_LOCAL_FIELDS),
        _ => return None,
    };
    Some(SyncSpec { endpoint, create_endpoint, fields })
}

/// Local-save tracking contract. A point can be queued safely before its
/// server synchronization endpoint and dependency remapping are implemented.
const STELLE_LOCAL_FIELDS: &[&str] = &[
    "name", "bemerkung", "lagenbezugHoehe", "hoehe", "lagenbezugAbstand1",
    "abstand1", "lagenbezugAbstand2", "abstand2", "bauwerk", "projekt", "is_deleted",
];
pub const BOHRKERN_TABLE: &str = "bauwerksdiagnostik_bohrkern";
pub const PROBE_TABLE: &str = "bauwerksdiagnostik_probe";
const BOHRKERN_LOCAL_FIELDS: &[&str] = &["name", "anzahlProben", "material", "fotos"];
const PROBE_LOCAL_FIELDS: &[&str] = &["probenbezeichnung", "bemerkung", "probendurchmesser", "probenlaenge",
    "entnahmetiefeVon", "entnahmetiefeBis", "bauwerk_id", "projekt_id", "bohrkern", "material", "foto"];
// Local tracking includes the selected forms' attachment fields. The sync
// repository defers references until their server IDs are available.
const KERN_LOCAL_FIELDS: &[&str] = &[
    "datum", "zeit", "bemerkung", "lufttemperatur", "luftfeuchte", "abgeschlossen", "is_deleted",
    "untersuchungsstelle", "projekt", "bauwerk", "durchmesser", "bohrlaenge", "neigungswinkel",
    "kuehlung", "verschlussmaterial", "bohrkern", "schichtaufbau", "bewehrungAngeschnitten",
    "kernVollstaendig", "bilder", "titelBild", "bearbeiter",
];
const CHLOR_LOCAL_FIELDS: &[&str] = &[
    "datum", "zeit", "bemerkung", "lufttemperatur", "luftfeuchte", "abgeschlossen", "is_deleted",
    "untersuchungsstelle", "projekt", "bauwerk", "probe", "pruefstelle", "analyseverfahren",
    "chloridgehaltZement", "zementgehaltAnnahme", "grenzwertUeberschritten",
    "bilder", "titelBild", "pruefberichte", "bearbeiter",
];
const MEDIA_LOCAL_FIELDS: &[&str] = &["name", "beschreibung", "local_id"];
pub fn local_change_fields(table: &str) -> Option<&'static [&'static str]> {
    if table == STELLE_TABLE { Some(STELLE_LOCAL_FIELDS) }
    else if table == BOHRKERN_TABLE { Some(BOHRKERN_LOCAL_FIELDS) }
    else if table == PROBE_TABLE { Some(PROBE_LOCAL_FIELDS) }
    else if table == "bauwerksdiagnostik_kernbohrung" { Some(KERN_LOCAL_FIELDS) }
    else if table == "bauwerksdiagnostik_chloridanalyse" { Some(CHLOR_LOCAL_FIELDS) }
    else if table == MEDIA_TABLE { Some(MEDIA_LOCAL_FIELDS) }
    else { sync_spec(table).map(|spec| spec.fields) }
}

pub fn json_field(name: &str) -> bool {
    matches!(name, "risse" | "messreihe" | "schichtaufbau" | "historie" | "drawing" | "exif" | "measurement_data")
}

pub fn column_to_api(name: &str) -> String {
    name.strip_suffix("_id").unwrap_or(name).to_owned()
}

pub fn api_to_column_value<'a>(payload: &'a serde_json::Map<String, serde_json::Value>, col: &str) -> Option<&'a serde_json::Value> {
    payload.get(col).or_else(|| col.strip_suffix("_id").and_then(|key| payload.get(key)))
}

/// Bauwerk data is authored on Django. Downloads and server mirrors bypass
/// this local user-write validation and remain available for offline reading.
pub fn ensure_local_write_allowed(spec: DomainResource) -> Result<(), String> {
    if spec.table == "assetverwaltung_bauwerk" {
        return Err("Bauwerke können nur online angelegt oder geändert werden.".into());
    }
    if spec.table == "assetverwaltung_projekt" {
        return Err("Projekte können nur online angelegt oder geändert werden.".into());
    }
    if spec.table == "bauwerksdiagnostik_material" {
        return Err("Materialstammdaten können nur online geändert werden.".into());
    }
    Ok(())
}

/// Business rules for existing diagnostic forms, separate from IPC and SQL.
/// These are local rules only: server authorization and cross-device checks
/// are deliberately outside the scope of this phase.
pub async fn prepare_for_save(
    db: &sea_orm::DatabaseConnection,
    spec: DomainResource,
    payload: serde_json::Value,
    creating: bool,
) -> Result<serde_json::Value, String> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
    use serde_json::Value;
    use crate::entities;
    ensure_local_write_allowed(spec)?;
    let mut data = payload.as_object().ok_or("Expected object")?.clone();
    let diagnostic = matches!(spec.table,
        "bauwerksdiagnostik_rissbreitenmessung" |
        "bauwerksdiagnostik_rueckprallhammer" |
        "bauwerksdiagnostik_kernbohrung" |
        "bauwerksdiagnostik_chloridanalyse" |
        "bauwerksdiagnostik_druckfestigkeitspruefung"
    );
    if creating && diagnostic {
        for key in ["bauwerk", "projekt", "untersuchungsstelle"] {
            if !data.get(key).and_then(Value::as_i64).is_some_and(|v| if key == "untersuchungsstelle" { v != 0 } else { v > 0 }) {
                return Err(format!("New diagnostic record requires {key}"));
            }
        }
        let parent = entities::bauwerksdiagnostik_untersuchungsstelle::Entity::find_by_id(
            data["untersuchungsstelle"].as_i64().unwrap())
            .one(db).await.map_err(|e| e.to_string())?.ok_or("Untersuchungsstelle nicht gefunden")?;
        if Some(parent.bauwerk_id) != data["bauwerk"].as_i64()
            || parent.projekt_id != data["projekt"].as_i64() {
            return Err("Untersuchungsstelle gehört nicht zu diesem Bauwerk/Projekt".into());
        }
        let order = data.get("sort_order").and_then(Value::as_i64).unwrap_or(0);
        if order <= 0 {
            let stelle_id = data["untersuchungsstelle"].as_i64().unwrap();
            let projekt_id = data["projekt"].as_i64().unwrap();
            // SeaORM finders use the entity fields. There is no SELECT string
            // to maintain when the database designer adds a new column.
            macro_rules! latest_order {
                ($name:ident) => {{
                    entities::$name::Entity::find()
                        .filter(entities::$name::Column::UntersuchungsstelleId.eq(stelle_id))
                        .filter(entities::$name::Column::ProjektId.eq(projekt_id))
                        .order_by_desc(entities::$name::Column::SortOrder)
                        .one(db)
                        .await
                        .map_err(|e| e.to_string())?
                        .map(|row| i64::from(row.sort_order))
                        .unwrap_or(0)
                }};
            }
            let max_order = [
                latest_order!(bauwerksdiagnostik_rissbreitenmessung),
                latest_order!(bauwerksdiagnostik_rueckprallhammer),
                latest_order!(bauwerksdiagnostik_kernbohrung),
                latest_order!(bauwerksdiagnostik_chloridanalyse),
                latest_order!(bauwerksdiagnostik_druckfestigkeitspruefung),
            ].into_iter().max().unwrap_or(0);
            data.insert("sort_order".into(), Value::from(max_order + 1));
        }
    }
    if spec.table == STELLE_TABLE && (creating || data.contains_key("name")) {
        if data.get("name").and_then(Value::as_str).unwrap_or("").trim().is_empty() {
            return Err("Untersuchungsstelle requires a name".into());
        }
        if creating && !data.get("bauwerk").and_then(Value::as_i64).is_some_and(|v|v>0) {
            return Err("Untersuchungsstelle requires a Bauwerk".into());
        }
    }
    if creating && spec.table == STELLE_TABLE {
        let bauwerk_id = data["bauwerk"].as_i64().ok_or("Ungültiges Bauwerk")?;
        if entities::assetverwaltung_bauwerk::Entity::find_by_id(bauwerk_id)
            .one(db).await.map_err(|e| e.to_string())?.is_none() {
            return Err("Bauwerk nicht lokal verfügbar".into());
        }
        if let Some(project) = data.get("projekt").filter(|v| !v.is_null()) {
            let id = project.as_i64().filter(|v| *v > 0).ok_or("Ungültiges Projekt")?;
            use entities::assetverwaltung_bauwerk_projekt as link;
            if link::Entity::find().filter(link::Column::BauwerkId.eq(bauwerk_id))
                .filter(link::Column::ProjektId.eq(id)).one(db).await.map_err(|e| e.to_string())?.is_none() {
                return Err("Projekt gehört nicht zu diesem Bauwerk".into());
            }
        }
    }
    if matches!(spec.table, BOHRKERN_TABLE | PROBE_TABLE) {
        let name_key = if spec.table == BOHRKERN_TABLE { "name" } else { "probenbezeichnung" };
        if (creating || data.contains_key(name_key)) && data.get(name_key).and_then(Value::as_str).unwrap_or("").trim().is_empty() {
            return Err("Bezeichnung darf nicht leer sein".into());
        }
        if let Some(materials) = data.get_mut("material") {
            let mut ids = materials.as_array().ok_or("Material muss eine Liste sein")?.iter()
                .map(|v| v.as_i64().filter(|id| *id > 0).ok_or("Ungültige Material-ID"))
                .collect::<Result<Vec<_>, _>>()?;
            ids.sort_unstable(); ids.dedup();
            for id in &ids {
                if entities::bauwerksdiagnostik_material::Entity::find_by_id(*id)
                    .one(db).await.map_err(|e| e.to_string())?.is_none() {
                    return Err(format!("Material {id} nicht lokal verfügbar"));
                }
            }
            *materials = serde_json::json!(ids);
        }
        if creating && spec.table == PROBE_TABLE {
            let building = data.get("bauwerk_id").and_then(Value::as_i64).filter(|id| *id > 0).ok_or("Bauwerk fehlt")?;
            let project = data.get("projekt_id").and_then(Value::as_i64).filter(|id| *id > 0).ok_or("Projekt fehlt")?;
            use entities::assetverwaltung_bauwerk_projekt as link;
            if link::Entity::find().filter(link::Column::BauwerkId.eq(building))
                .filter(link::Column::ProjektId.eq(project)).one(db).await.map_err(|e| e.to_string())?.is_none() {
                return Err("Projekt gehört nicht zu diesem Bauwerk".into());
            }
        }
    }
    Ok(Value::Object(data))
}

#[cfg(test)]
mod online_bauwerk_tests {
    use super::*;

    #[test]
    fn bauwerk_local_user_writes_are_rejected() {
        for name in ["Bauwerk", "bauwerk", " BAUWERK ", "Projekt", "projekt", "Material"] {
            assert!(ensure_local_write_allowed(resource(name).unwrap()).is_err());
        }
    }

    #[test]
    fn diagnostic_local_write_policy_is_unchanged() {
        for name in ["Untersuchungsstelle", "Kernbohrung", "Chloridanalyse", "Bohrkern"] {
            assert!(ensure_local_write_allowed(resource(name).unwrap()).is_ok());
        }
    }
}
