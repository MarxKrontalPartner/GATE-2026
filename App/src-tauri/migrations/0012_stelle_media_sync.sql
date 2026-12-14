-- Untersuchungsstelle and Media are synchronized like the five investigation
-- tables. is_deleted = 1 hides a record that was deleted offline:
-- - Untersuchungsstelle: sent as a field change, like the investigations.
-- - Media: the server has no soft delete; a "delete" row in client_sync_outbox
--   makes the next sync send DELETE, then the row and its file are removed.
ALTER TABLE "bauwerksdiagnostik_untersuchungsstelle" ADD COLUMN "is_deleted" bool NOT NULL DEFAULT 0;
ALTER TABLE "bauwerksdiagnostik_media" ADD COLUMN "is_deleted" bool NOT NULL DEFAULT 0;

-- Lowest temporary id ever used per table. Temporary ids are not used twice, so
-- a cached photo of an earlier record can never be shown for a new one.
CREATE TABLE IF NOT EXISTS client_temp_ids (
    table_name TEXT PRIMARY KEY NOT NULL,
    last_id INTEGER NOT NULL CHECK(last_id < 0)
);
