-- Soft delete for the five synchronized investigation tables (mirrors the
-- server's is_deleted field). Deleting a record offline sets is_deleted = 1;
-- the change is sent with the next sync as {"field": "is_deleted", "base": false,
-- "new": true}. Local lists hide rows with is_deleted = 1.
ALTER TABLE "bauwerksdiagnostik_kernbohrung" ADD COLUMN "is_deleted" bool NOT NULL DEFAULT 0;
ALTER TABLE "bauwerksdiagnostik_rueckprallhammer" ADD COLUMN "is_deleted" bool NOT NULL DEFAULT 0;
ALTER TABLE "bauwerksdiagnostik_rissbreitenmessung" ADD COLUMN "is_deleted" bool NOT NULL DEFAULT 0;
ALTER TABLE "bauwerksdiagnostik_chloridanalyse" ADD COLUMN "is_deleted" bool NOT NULL DEFAULT 0;
ALTER TABLE "bauwerksdiagnostik_druckfestigkeitspruefung" ADD COLUMN "is_deleted" bool NOT NULL DEFAULT 0;
