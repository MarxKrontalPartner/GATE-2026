-- Log tables for finished sync work. Rows are moved here so that
-- client_sync_changes and client_sync_conflicts only hold open work.
--
-- client_sync_change_log: one row per field change the server accepted
-- (copied when the change leaves client_sync_changes after a successful sync).
CREATE TABLE IF NOT EXISTS client_sync_change_log (
    log_id INTEGER PRIMARY KEY AUTOINCREMENT,
    table_name TEXT NOT NULL,
    row_pk TEXT NOT NULL,
    column_name TEXT NOT NULL,
    base_value TEXT NOT NULL CHECK(json_valid(base_value)),
    new_value TEXT NOT NULL CHECK(json_valid(new_value)),
    server_version TEXT,
    synced_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_client_change_log_record
    ON client_sync_change_log(table_name, row_pk);

-- client_sync_conflict_log: resolved conflicts, moved here once their record
-- is synced (no unsent changes and no open conflict left).
CREATE TABLE IF NOT EXISTS client_sync_conflict_log (
    conflict_id TEXT PRIMARY KEY NOT NULL,
    entity_table TEXT NOT NULL,
    local_pk TEXT NOT NULL,
    column_name TEXT NOT NULL,
    server_value TEXT NOT NULL CHECK(json_valid(server_value)),
    new_value TEXT NOT NULL CHECK(json_valid(new_value)),
    server_revision TEXT,
    status TEXT NOT NULL,
    created_at TEXT NOT NULL,
    archived_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_client_conflict_log_record
    ON client_sync_conflict_log(entity_table, local_pk);

-- Resolved conflicts of records that are already synced move now.
INSERT INTO client_sync_conflict_log
    (conflict_id, entity_table, local_pk, column_name, server_value, new_value,
     server_revision, status, created_at, archived_at)
SELECT c.conflict_id, c.entity_table, c.local_pk, c.column_name, c.server_value, c.new_value,
       c.server_revision, c.status, c.created_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
FROM client_sync_conflicts c
JOIN client_record_state s ON s.entity_table = c.entity_table AND s.local_pk = c.local_pk
WHERE c.status <> 'unresolved' AND s.sync_status = 'synced';

DELETE FROM client_sync_conflicts
WHERE status <> 'unresolved'
  AND EXISTS (SELECT 1 FROM client_record_state s
              WHERE s.entity_table = client_sync_conflicts.entity_table
                AND s.local_pk = client_sync_conflicts.local_pk
                AND s.sync_status = 'synced');
