//! SeaORM entity for SQLite table `client_sync_conflict_log` (migration 0011).
//! Resolved conflicts, moved here once their record is synced.
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "client_sync_conflict_log")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub conflict_id: String,
    pub entity_table: String,
    pub local_pk: String,
    pub column_name: String,
    pub server_value: Json,
    pub new_value: Json,
    pub server_revision: Option<String>,
    pub status: String,
    pub created_at: String,
    pub archived_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
}

impl ActiveModelBehavior for ActiveModel {}
