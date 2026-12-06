//! SeaORM entity for SQLite table `client_sync_change_log` (migration 0011).
//! One row per field change the server accepted during a sync.
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "client_sync_change_log")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub log_id: i64,
    pub table_name: String,
    pub row_pk: String,
    pub column_name: String,
    pub base_value: Json,
    pub new_value: Json,
    pub server_version: Option<String>,
    pub synced_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
}

impl ActiveModelBehavior for ActiveModel {}
