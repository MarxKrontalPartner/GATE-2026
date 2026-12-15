/**
 * Sends the changes made offline to the server: Untersuchungsstellen, the five
 * investigation types and their photos/files.
 *
 * Field changes:
 * 1. `sync_take_pending` (Rust) builds `[{id, patch}]` from the client_sync_changes table.
 * 2. PATCH it to the Django sync endpoint (200, 409 and 404 are expected answers).
 * 3. `sync_apply` (Rust) stores the answer: saved rows, conflicts, failures.
 *    Changes wait in the client_sync_changes table until they are saved on the server.
 *
 * Order of a run (`syncAll`): a record is created before the records that refer
 * to its id (Stelle → investigations → photos), then field changes are sent, and
 * photos are deleted last, when no field refers to them any more.
 */
import { invoke, isTauri } from '@tauri-apps/api/core';
import { API_BASE_URL } from '@/config/apiBase';
import { deleteLocal, localMediaFile, type LocalRecord } from '@/repositories/localDomainRepository';
import { markServerUnreachable } from '@/services/connectivity';

/** The investigation types. */
export const FORM_RESOURCES = [
  'Rueckprallhammer', 'Kernbohrung', 'Rissbreitenmessung', 'Chloridanalyse', 'Druckfestigkeitspruefung',
];

const CHILD_RESOURCES = ['Bohrkern', 'Probe'];
export const SYNCED_RESOURCES = ['Untersuchungsstelle', ...CHILD_RESOURCES, ...FORM_RESOURCES, 'Media'];
const scopeArgs = (bauwerkId?: number) => bauwerkId === undefined ? {} : { bauwerkId };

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
async function syncCreates(resource: string, headers: Record<string, string>, bauwerkId?: number): Promise<number> {
  const { endpoint, localIds, records } = await invoke<{ endpoint: string; localIds: number[]; records: unknown[] }>(
    'sync_take_creates', { resource, ...scopeArgs(bauwerkId) });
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

interface MediaUpload {
  localId: number;
  /** Lets the server recognize an upload whose answer got lost. */
  clientUuid: string | null;
  linkField: string | null;
  record: LocalRecord;
}

/** Media fields sent with the file; the rest is set by the server. */
const MEDIA_UPLOAD_FIELDS = ['name', 'beschreibung', 'local_id', 'model_name', 'model_pk', 'bauwerk'];

async function uploadForm({ localId, clientUuid, linkField, record }: MediaUpload): Promise<FormData> {
  const { blob, extension } = await localMediaFile(localId);
  const form = new FormData();
  for (const field of MEDIA_UPLOAD_FIELDS) {
    const value = record[field];
    if (value !== null && value !== undefined && value !== '') form.append(field, String(value));
  }
  if (record.media_type && record.media_type !== 'media') form.append('media_type', record.media_type);
  if (clientUuid) form.append('client_uuid', clientUuid);
  if (linkField) form.append('link_field', linkField);
  const name = String(record.name || 'datei');
  const suffix = `.${extension}`;
  form.append('datei', blob, name.toLowerCase().endsWith(suffix) ? name : name + suffix);
  return form;
}

/** Uploads the photos and files added offline one by one; a failed one is sent again next time. */
async function syncUploads(headers: Record<string, string>, bauwerkId?: number): Promise<Pick<SyncResult, 'created' | 'failed'>> {
  const result = { created: 0, failed: false };
  const uploads = await invoke<MediaUpload[]>('sync_take_uploads', scopeArgs(bauwerkId));
  for (const upload of uploads) {
    const store = (status: 'OK' | 'FAILED', created: unknown[], error: string | null) => invoke('sync_apply_creates', {
      resource: 'Media', localIds: [upload.localId], status, created, error });
    let body: FormData;
    try {
      body = await uploadForm(upload);
    } catch (e) {
      await store('FAILED', [], `Datei nicht lesbar: ${String(e)}`);
      result.failed = true;
      continue;
    }
    let response: Response;
    try {
      response = await window.fetch(`${API_BASE_URL}/bwd/Media/`, { method: 'POST', headers, body });
    } catch {
      markServerUnreachable();
      await store('FAILED', [], 'Keine Verbindung zum Server');
      return { ...result, failed: true };
    }
    if (response.status !== 201) {
      await store('FAILED', [], `HTTP ${response.status}: ${(await response.text()).slice(0, 500)}`);
      result.failed = true;
      continue;
    }
    let row;
    try { row = await response.json(); } catch { row = null; }
    if (!row || !Number.isSafeInteger(row.id) || row.id <= 0) {
      await store('FAILED', [], 'Ungültige Serverantwort für Datei');
      result.failed = true;
      continue;
    }
    await store('OK', [row], null);
    result.created++;
  }
  return result;
}

/** Deletes the photos and files on the server that were deleted offline. */
async function syncMediaDeletes(headers: Record<string, string>, bauwerkId?: number): Promise<Pick<SyncResult, 'sent' | 'saved' | 'failed'>> {
  const result = { sent: 0, saved: 0, failed: false };
  for (const id of await invoke<number[]>('sync_media_deletes', scopeArgs(bauwerkId))) {
    result.sent++;
    let response: Response;
    try {
      response = await window.fetch(`${API_BASE_URL}/bwd/Media/${id}/`, { method: 'DELETE', headers });
    } catch {
      markServerUnreachable();
      return { ...result, failed: true };
    }
    // 404: somebody else deleted it already.
    if (response.ok || response.status === 404) {
      await deleteLocal('Media', id);
      result.saved++;
    } else {
      result.failed = true;
    }
  }
  return result;
}

/**
 * Sends the field changes of one type (or of one record, when `id` is set)
 * through PATCH <type>/sync/ and stores the answer.
 */
async function sendPatches(resource: string, headers: Record<string, string>, id?: number, bauwerkId?: number)
  : Promise<Pick<SyncResult, 'sent' | 'saved' | 'conflicts' | 'failed'>> {
  const result = { sent: 0, saved: 0, conflicts: 0, failed: false };
  const { endpoint, body } = await invoke<{ endpoint: string; body: unknown[] }>(
    'sync_take_pending', { resource, id: id ?? null, ...scopeArgs(bauwerkId) });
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
  let answer;
  try { answer = await response.json(); } catch {
    await invoke('sync_apply', { resource, status: 'FAILED', body: {}, sent: body });
    return { ...result, failed: true };
  }
  if (!answer || !['OK', 'CONFLICT', 'NOT_FOUND'].includes(answer.status) ||
      (answer.status === 'NOT_FOUND' ? !Array.isArray(answer.ids) :
        !Array.isArray(answer.saved) || !Array.isArray(answer.conflicts))) {
    await invoke('sync_apply', { resource, status: 'FAILED', body: {}, sent: body });
    return { ...result, failed: true };
  }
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

async function runSync(headers: Record<string, string>, bauwerkId?: number): Promise<SyncResult[]> {
  const results = new Map<string, SyncResult>();
  const add = (resource: string, part: Partial<Omit<SyncResult, 'resource'>>) => {
    const r = results.get(resource) ?? { resource, created: 0, sent: 0, saved: 0, conflicts: 0, failed: false };
    results.set(resource, {
      resource,
      created: r.created + (part.created ?? 0),
      sent: r.sent + (part.sent ?? 0),
      saved: r.saved + (part.saved ?? 0),
      conflicts: r.conflicts + (part.conflicts ?? 0),
      failed: r.failed || (part.failed ?? false),
    });
  };
  for (const resource of ['Untersuchungsstelle', ...CHILD_RESOURCES, ...FORM_RESOURCES]) {
    const created = await syncCreates(resource, headers, bauwerkId);
    add(resource, created < 0 ? { failed: true } : { created });
    // One rejected bulk create must not block unrelated resource uploads or
    // field-level conflict detection. Rust still defers unresolved owners.
  }
  add('Media', await syncUploads(headers, bauwerkId));
  // Investigations before their Stelle: one that was moved away from a deleted
  // Stelle must not be deleted with it.
  for (const resource of [...CHILD_RESOURCES, ...FORM_RESOURCES, 'Untersuchungsstelle', 'Media']) {
    add(resource, await sendPatches(resource, headers, undefined, bauwerkId));
  }
  // Do not delete media until preceding transfers are successful. In particular,
  // a failed or conflicting field patch may still reference the media.
  if (![...results.values()].some(r => r.failed || r.conflicts > 0)) {
    // Do not delete files while a dependency upload or update is deferred.
    if (bauwerkId === undefined || (await pendingForBuilding(bauwerkId, true)) === 0) {
      add('Media', await syncMediaDeletes(headers, bauwerkId));
    }
  }
  return [...results.values()];
}

/** Explicit synchronization for a single resource; shared operation queue. */
export function syncResource(resource: string, headers: Record<string, string> = {}): Promise<SyncResult> {
  return enqueueOperation(async () => {
    const result: SyncResult = { resource, created: 0, sent: 0, saved: 0, conflicts: 0, failed: false };
    if (!isTauri()) return result;
    if (resource.toLowerCase() === 'media') {
      const uploads = await syncUploads(headers);
      if (uploads.failed) return { ...result, ...uploads };
      const patches = await sendPatches(resource, headers);
      if (patches.failed) return { ...result, ...uploads, ...patches };
      const deletes = await syncMediaDeletes(headers);
      return { ...result, ...uploads, sent: patches.sent + deletes.sent, saved: patches.saved + deletes.saved,
        conflicts: patches.conflicts, failed: deletes.failed };
    }
    const created = await syncCreates(resource, headers);
    if (created < 0) return { ...result, failed: true };
    return { ...result, created, ...await sendPatches(resource, headers) };
  });
}

let running: Promise<SyncResult[]> | null = null;

/** Sends all pending changes. Concurrent calls share one run. */
export function syncAll(headers: Record<string, string> = {}): Promise<SyncResult[]> {
  if (!isTauri()) return Promise.resolve([]);
  running ??= enqueueOperation(() => runSync(headers)).finally(() => { running = null; });
  return running;
}

/** Selected Bauwerk only; shares the queue with conflict resolution and global sync. */
export function syncBuilding(bauwerkId: number, headers: Record<string, string> = {}): Promise<SyncResult[]> {
  if (!isTauri() || !Number.isSafeInteger(bauwerkId) || bauwerkId <= 0) return Promise.reject(new Error('Ungültiges Bauwerk'));
  return enqueueOperation(() => runSync(headers, bauwerkId));
}
export const pendingForBuilding = (bauwerkId: number, ignoreMediaDeletes = false) => invoke<number>('sync_pending_count', { bauwerkId, ignoreMediaDeletes });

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
