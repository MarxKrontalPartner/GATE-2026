/**
 * Sends Rückprallhammer changes made offline to the server.
 *
 * 1. `sync_take_pending` (Rust) builds `[{id, patch}]` from the client_sync_changes table.
 * 2. PATCH it to the Django sync endpoint (200, 409 and 404 are expected answers).
 * 3. `sync_apply` (Rust) stores the answer: saved rows, conflicts, failures.
 *    Changes wait in the client_sync_changes table until they are saved on the server.
 */
import { invoke, isTauri } from '@tauri-apps/api/core';
import { API_BASE_URL } from '@/config/apiBase';
import { markServerUnreachable } from '@/services/connectivity';

export const SYNCED_RESOURCES = [
  'Rueckprallhammer', 'Kernbohrung', 'Rissbreitenmessung', 'Chloridanalyse', 'Druckfestigkeitspruefung',
];

export interface SyncResult {
  resource: string;
  /** Records created offline that the server created (status "new" → "synced"). */
  created: number;
  sent: number;
  saved: number;
  conflicts: number;
  failed: boolean;
}

/**
 * Sends the records created offline as one bulk list (POST, without local ids).
 * The server answers with the created records in the same order; their ids
 * replace the temporary local ids. Returns the number created, or -1 on failure.
 */
async function syncCreates(resource: string, headers: Record<string, string>): Promise<number> {
  const { endpoint, localIds, records } = await invoke<{ endpoint: string; localIds: number[]; records: unknown[] }>(
    'sync_take_creates', { resource });
  if (!records.length) return 0;
  let response: Response;
  try {
    response = await window.fetch(`${API_BASE_URL}/${endpoint}`, {
      method: 'POST',
      headers: { ...headers, 'Content-Type': 'application/json' },
      body: JSON.stringify(records),
    });
  } catch {
    markServerUnreachable();
    await invoke('sync_apply_creates', { resource, localIds, status: 'FAILED', created: [], error: 'Keine Verbindung zum Server' });
    return -1;
  }
  if (response.status !== 201) {
    const error = `HTTP ${response.status}: ${(await response.text()).slice(0, 500)}`;
    await invoke('sync_apply_creates', { resource, localIds, status: 'FAILED', created: [], error });
    return -1;
  }
  // HTTP 201 alone is not proof that every offline record was created.
  // The Rust acknowledgement is positional, so a partial/malformed response
  // must leave all creates pending instead of reporting a false success.
  let created: unknown;
  try {
    created = await response.json();
  } catch {
    const error = 'Server returned invalid JSON after creating records';
    await invoke('sync_apply_creates', { resource, localIds, status: 'FAILED', created: [], error });
    return -1;
  }
  if (!Array.isArray(created) || created.length !== localIds.length ||
      created.some((row) => !row || typeof row !== 'object' ||
        !Number.isSafeInteger(row.id) || row.id <= 0)) {
    const error = 'Server returned an incomplete or invalid created-record list';
    await invoke('sync_apply_creates', { resource, localIds, status: 'FAILED', created: [], error });
    return -1;
  }
  await invoke('sync_apply_creates', { resource, localIds, status: 'OK', created, error: null });
  return localIds.length;
}

async function syncResourceInternal(resource: string, headers: Record<string, string> = {}): Promise<SyncResult> {
  const result: SyncResult = { resource, created: 0, sent: 0, saved: 0, conflicts: 0, failed: false };
  if (!isTauri()) return result;
  // 1. Records created offline, so later changes refer to their server ids.
  const created = await syncCreates(resource, headers);
  if (created < 0) {
    // Do not upload patches while offline-created parents may still have
    // temporary IDs; let the next sync retry creation first.
    result.failed = true;
    return result;
  }
  result.created = created;
  // 2. Changes of existing records.
  const patches = await sendPatches(resource, headers);
  return { ...result, ...patches, failed: result.failed || patches.failed };
}

/**
 * Sends the field changes of one type (or of one record, when `id` is set)
 * through PATCH <type>/sync/ and stores the answer.
 */
async function sendPatches(resource: string, headers: Record<string, string>, id?: number)
  : Promise<Pick<SyncResult, 'sent' | 'saved' | 'conflicts' | 'failed'>> {
  const result = { sent: 0, saved: 0, conflicts: 0, failed: false };
  const { endpoint, body } = await invoke<{ endpoint: string; body: unknown[] }>(
    'sync_take_pending', { resource, id: id ?? null });
  result.sent = body.length;
  if (!body.length) return result;

  let response: Response;
  try {
    response = await window.fetch(`${API_BASE_URL}/${endpoint}`, {
      method: 'PATCH',
      headers: { ...headers, 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
  } catch {
    markServerUnreachable();
    await invoke('sync_apply', { resource, status: 'FAILED', body: {}, sent: body });
    result.failed = true;
    return result;
  }
  if (![200, 404, 409].includes(response.status)) {
    await invoke('sync_apply', { resource, status: 'FAILED', body: {}, sent: body });
    result.failed = true;
    return result;
  }
  const answer = await response.json();
  await invoke('sync_apply', { resource, status: answer.status, body: answer, sent: body });
  result.saved = Array.isArray(answer.saved) ? answer.saved.length : 0;
  result.conflicts = Array.isArray(answer.conflicts) ? answer.conflicts.length : 0;
  result.failed = result.failed || answer.status === 'NOT_FOUND';
  return result;
}

// Serialize synchronization and conflict resolution in this frontend instance.
let operationTail: Promise<void> = Promise.resolve();
function enqueueOperation<T>(operation: () => Promise<T>): Promise<T> {
  const result = operationTail.then(operation);
  operationTail = result.then(() => undefined, () => undefined);
  return result;
}

export function syncResource(resource: string, headers: Record<string, string> = {}): Promise<SyncResult> {
  return enqueueOperation(() => syncResourceInternal(resource, headers));
}

let running: Promise<SyncResult[]> | null = null;

/** Sends all pending changes. Concurrent calls share one run. */
export function syncAll(headers: Record<string, string> = {}): Promise<SyncResult[]> {
  running ??= enqueueOperation(async () => {
    try {
      const results: SyncResult[] = [];
      for (const resource of SYNCED_RESOURCES) results.push(await syncResourceInternal(resource, headers));
      return results;
    } finally {
      running = null;
    }
  });
  return running;
}

/** Stored unresolved field conflicts. */
export interface SyncConflict {
    conflictId: string;
    table: string;
    id: number;
    field: string;
    serverValue: unknown;
    newValue: unknown;
    serverVersion: number | null;
    createdAt: string;
}

export type ConflictChoice = 'local' | 'server';

export const listConflicts = () =>
    invoke<SyncConflict[]>('sync_list_conflicts');

export const resolveConflict = (
    conflict: SyncConflict,
    choice: ConflictChoice
): Promise<void> => {
    const conflictId = conflict.conflictId;
    // Capture the displayed snapshot before waiting for any ongoing sync.
    const expected = JSON.parse(JSON.stringify({
        serverValue: conflict.serverValue,
        newValue: conflict.newValue,
        serverVersion: conflict.serverVersion,
    }));
    return enqueueOperation(() => invoke<void>('sync_resolve_conflict_checked', {
        conflictId,
        choice,
        expected,
    }));
};

/** Team API: check whether a record has pending local work. */
export async function hasUnsynced(resource: string, id: number): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>('sync_has_unsynced', { resource, id });
}

export async function syncRecord(resource: string, id: number, headers: Record<string, string> = {})
  : Promise<Pick<SyncResult, 'sent' | 'saved' | 'conflicts' | 'failed'>> {
  if (!isTauri() || id <= 0) return { sent: 0, saved: 0, conflicts: 0, failed: false };
  return enqueueOperation(() => sendPatches(resource, headers, id));
}

/** Team's original rebase command; existing UI uses checked resolution above. */
export const resolveConflictBase = (conflictId: string) =>
  enqueueOperation(() => invoke<boolean>('sync_resolve_conflict', { conflictId }));
