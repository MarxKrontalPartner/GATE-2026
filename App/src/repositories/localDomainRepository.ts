/** Tauri-only, strongly bounded IPC API for the offline SQLite domain repository. */
import { invoke, isTauri } from '@tauri-apps/api/core';
import { mediaStage } from '@/utils/mediaUploadDiagnostics';

export type LocalRecord = Record<string, any>;

export function localMode(): boolean {
  // The local-first diagnostic policy rejects writes in browser preview.
  return isTauri();
}

function ensureNative() {
  if (!localMode()) throw new Error('Local SQLite requires the Tauri application');
}
export async function listLocal<T = LocalRecord>(resource: string, filters?: Record<string, string | number>): Promise<T[]> {
  ensureNative();
  return invoke<T[]>('local_list', { resource, filters: filters ?? null });
}
export async function getLocal<T = LocalRecord>(resource: string, id: number | string): Promise<T> {
  ensureNative();
  return invoke<T>('local_get', { resource, id: Number(id) });
}
export async function createLocal<T = LocalRecord>(resource: string, data: object): Promise<T> {
  ensureNative();
  return invoke<T>('local_create', { resource, data });
}
export async function updateLocal<T = LocalRecord>(resource: string, id: number, data: object): Promise<T> {
  ensureNative();
  return invoke<T>('local_update', { resource, id, data });
}
export async function deleteLocal(resource: string, id: number): Promise<void> {
  ensureNative();
  await invoke('local_delete', { resource, id });
}
/**
 * Offline delete of a synchronized record, sent by the next "Synchronisieren":
 * investigations and Untersuchungsstellen (with their investigations) as soft
 * delete through the /sync/ patch, media as DELETE. A record created offline
 * is only removed locally.
 */
export async function softDeleteLocal(resource: string, id: number): Promise<void> {
  ensureNative();
  await invoke('local_soft_delete', { resource, id });
}
export async function importLocal(resource: string, records: LocalRecord[]): Promise<number> {
  ensureNative();
  return invoke<number>('local_import', { resource, records });
}
/** A record a download did not overwrite: unsent offline changes, or an open conflict. */
export interface KeptRecord { id: number; reason: 'changes' | 'conflict' }
export interface MirrorResult { written: number; skipped: KeptRecord[] }

/**
 * Saves records returned by the server into the app database.
 * `onlineSave`: true after the user saved online (overwrites the local copy and
 * clears its unsent changes); false for downloads (records with unsent changes
 * or a conflict are kept and returned in `skipped`).
 */
export async function mirrorLocal(resource: string, records: LocalRecord[], onlineSave = false, strictCreate?: boolean, recoverCollision = false): Promise<MirrorResult> {
  ensureNative();
  return invoke<MirrorResult>('local_mirror', { resource, records, onlineSave, strictCreate: strictCreate ?? null, recoverCollision });
}
export async function importLocalLinks(resource: string, records: LocalRecord[]): Promise<void> {
  ensureNative();
  await invoke('local_import_links', { resource, records });
}
async function fileToBase64(file: Blob): Promise<string> {
  return mediaStage('read selected file', () => new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    const timer = setTimeout(() => {
      reject(new Error('Datei konnte nicht innerhalb von 30 Sekunden gelesen werden. Bitte eine lokale Datei auswählen.'));
      reader.abort();
    }, 30_000);
    reader.onload = () => {
      clearTimeout(timer);
      const result = reader.result;
      if (typeof result !== 'string' || !result.includes(',')) return reject(new Error('Could not read media'));
      resolve(result.substring(result.indexOf(',') + 1));
    };
    reader.onerror = () => { clearTimeout(timer); reject(reader.error ?? new Error('Could not read media')); };
    reader.onabort = () => { clearTimeout(timer); reject(new Error('Lesen der Datei abgebrochen')); };
    try { reader.readAsDataURL(file); }
    catch (error) { clearTimeout(timer); reject(error); }
  }));
}
function mediaMime(file: Blob): string {
  const ext = ((file as File).name ?? '').split('.').pop()?.toLowerCase() ?? '';
  const known: Record<string, string> = { pdf: 'application/pdf', jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', webp: 'image/webp', gif: 'image/gif', bmp: 'image/bmp', heic: 'image/heic', tiff: 'image/tiff', tif: 'image/tiff' };
  return file.type && file.type !== 'application/octet-stream' ? file.type : known[ext] ?? 'application/octet-stream';
}
/**
 * Saves a photo or file added offline. `metadata.link_field` is the field of the
 * record (model_name/model_pk) it is added to, e.g. "bilder".
 */
export async function saveLocalMedia(metadata: LocalRecord, file: Blob): Promise<LocalRecord> {
  ensureNative();
  const contentBase64 = await fileToBase64(file);
  return mediaStage('Tauri local_save_media', () => invoke<LocalRecord>('local_save_media', {
    metadata: { ...metadata, datei: undefined, dateiname: (file as File).name ?? null },
    contentBase64,
    mime: mediaMime(file),
  }));
}
export async function attachLocalMedia(id: number, file: Blob): Promise<void> {
  ensureNative();
  const contentBase64 = await fileToBase64(file);
  await mediaStage('Tauri local_attach_media', () => invoke('local_attach_media', {
    id,
    contentBase64,
    mime: mediaMime(file),
  }));
}
/** Content of a local photo/file and the extension it is stored with. */
export async function localMediaFile(id: number): Promise<{ blob: Blob; extension: string }> {
  ensureNative();
  const content = await invoke<string>('local_read_media', { id });
  const binary = atob(content);
  const bytes = Uint8Array.from(binary, character => character.charCodeAt(0));
  const meta = await getLocal('Media', id);
  const ext = String(meta.datei ?? '').split('.').pop()?.toLowerCase() ?? '';
  const mime = ({jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', webp: 'image/webp', pdf: 'application/pdf', mp4: 'video/mp4', gif: 'image/gif', bmp: 'image/bmp', heic: 'image/heic', tiff: 'image/tiff'} as Record<string, string>)[ext] ?? 'application/octet-stream';
  return { blob: new Blob([bytes], { type: mime }), extension: ext };
}
export async function localMediaBlobUrl(id: number): Promise<string> {
  return URL.createObjectURL((await localMediaFile(id)).blob);
}

/** Read-only check of pending changes before a normal online PATCH. */
export async function localPendingReason(resource: string, id: number): Promise<string | null> {
  ensureNative();
  return invoke<string | null>('local_pending_reason', { resource, id });
}

/** Atomically create a local core and link it to its drilling. */
export async function createLocalBohrkern(kernbohrungId: number, name: string): Promise<LocalRecord> {
  ensureNative();
  return invoke<LocalRecord>('local_create_or_link_bohrkern', { kernbohrungId, name, existingBohrkernId: null });
}
