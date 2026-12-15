import { localPendingReason, listLocal, getLocal, createLocal, updateLocal, deleteLocal, saveLocalMedia, localMediaBlobUrl, localMode, mirrorLocal, importLocal, attachLocalMedia } from '@/repositories/localDomainRepository';
import { isLocalFirstDiagnostic, requireDiagnosticLocalRuntime, LOCAL_FIRST_DELETE_MESSAGE } from '@/utils/diagnosticSavingPolicy';
import { shouldSaveDiagnosticLocally } from '@/utils/kernbohrungSaveRouting';
import { getAllKnownMethods } from '@/utils/UntersuchungsverfahrenRegistry';
import { API_BASE_URL } from '@/config/apiBase';
import {
  isOfflineEditable, isServerOnline, markServerUnreachable, OfflineWriteError,
} from '@/services/connectivity';

import router from '@/router/index';
import { ServerSavedLocalMirrorError } from '@/utils/errors';
import { MEDIA_UPLOAD_BUILD, mediaRequest, mediaStage } from '@/utils/mediaUploadDiagnostics';
import { useBauwerkStore } from '@/store/BauwerkStore';
import type {
  IBauwerk,
  IFirma,
  IPerson,
  IProjekt,
} from '@/types/apiInterfaces';
import {
  ASSETVERWALTUNG_SUBPATH,
  BAUWERKE_ENDPOINT,
  FIRMEN_ENDPOINT,
  PERSONEN_ENDPOINT,
  PROJEKTE_ENDPOINT,
} from '@/config/endpoints';
import { getMethodApiName } from '@/utils/UntersuchungsverfahrenRegistry';

const DIAGNOSTIK_SUBPATH = 'bwd';

/* Tablet prototype: reads are local. Untersuchungsstelle, Kernbohrung,
 * Chloridanalyse and shared Bohrkern/Probe records are always written locally,
 * independent of connectivity. Only synchronization transfers those changes.
 * Server-managed reference data and other investigation types retain their routes.
 * Browser development has no local database: local-first writes are rejected.
 */

/** Requests in this file: a network error marks the server as unreachable. */
async function fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  try {
    return await window.fetch(input, init);
  } catch (error) {
    markServerUnreachable();
    throw error;
  }
}

/** The desktop app always reads from the app database, online and offline. */
async function readLocal(): Promise<boolean> {
  return localMode();
}

/** Legacy routing for resources outside the local-first prototype. */
function isDiagnosticWrite(resource: string): boolean {
  return resource.trim().toLowerCase() === 'untersuchungsstelle' || isOfflineEditable(resource);
}

/** These server-authored references must also be copied atomically. */
function isStrictOnlineMirror(resource: string): boolean {
  return isDiagnosticWrite(resource) || ['projekt', 'bohrkern', 'probe', 'material'].includes(resource.trim().toLowerCase());
}

/** A pending local record must not be overwritten by a normal online PATCH. */
type RelatedParent = { resource: string; id: number };
const recoverableChild = (resource: string) => ['bohrkern', 'probe', 'material'].includes(resource.trim().toLowerCase());
const hasMaterialLinks = (resource: string) => ['bohrkern', 'probe'].includes(resource.trim().toLowerCase());

async function writeLocal(resource: string, operation: 'create' | 'update' | 'delete', id?: number, data?: object, parent?: RelatedParent): Promise<boolean> {
  // This must run BEFORE connectivity, ID and mirror decisions. A positive
  // server ID is not a reason to bypass local-first saving.
  if (isLocalFirstDiagnostic(resource)) {
    requireDiagnosticLocalRuntime(localMode());
    if (operation === 'delete') throw new Error(LOCAL_FIRST_DELETE_MESSAGE);
    if (id !== undefined && await localPendingReason(resource, id) === 'conflict') {
      throw new Error('Bitte zuerst den Konflikt des Datensatzes lösen bzw. das Bauwerk synchronisieren.');
    }
    if (parent && await localPendingReason(parent.resource, parent.id) === 'conflict') {
      throw new Error('Bitte zuerst den Konflikt des übergeordneten Datensatzes lösen.');
    }
    const payload = data as Record<string, unknown> | undefined;
    for (const [field, target] of [['untersuchungsstelle', 'Untersuchungsstelle'], ['bohrkern', 'Bohrkern'], ['probe', 'Probe']] as const) {
      const ref = Number(payload?.[field]);
      if (Number.isSafeInteger(ref) && ref !== 0 && await localPendingReason(target, ref) === 'conflict') {
        throw new Error('Bitte zuerst den Konflikt des verknüpften Datensatzes lösen.');
      }
    }
    return true;
  }
  if (!localMode()) return false;
  if (resource.trim().toLowerCase() === "media") {
    const temporary = Number(id) < 0 || Number((data as Record<string, unknown> | undefined)?.model_pk) < 0;
    if (temporary && operation === "delete") throw new Error(LOCAL_FIRST_DELETE_MESSAGE);
    if (temporary) return true;
  }
  const diagnostic = isDiagnosticWrite(resource);
  const payload = data as Record<string, unknown> | undefined;
  const localParent = Number(payload?.untersuchungsstelle) < 0;
  if (operation !== 'delete' && diagnostic && parent && isOfflineEditable(resource)) {
    if (parent.id < 0) return true;
    const reason = await localPendingReason(parent.resource, parent.id);
    if (reason === 'conflict') throw new Error('Bitte zuerst den Konflikt des übergeordneten Datensatzes lösen.');
    if (reason) return true;
  }
  // Temporary child references and pending child edits must not be sent to Django.
  if (operation !== 'delete' && diagnostic && isOfflineEditable(resource)) {
    for (const [field, target] of [['bohrkern', 'Bohrkern'], ['probe', 'Probe']] as const) {
      const ref = Number(payload?.[field]);
      if (ref < 0) return true;
      if (ref > 0) {
        const reason = await localPendingReason(target, ref);
        if (reason === 'conflict') throw new Error('Bitte zuerst den Konflikt des verknüpften Datensatzes lösen.');
        if (reason) return true;
      }
    }
  }
  if (operation === 'update' && ['kernbohrung', 'chloridanalyse'].includes(resource.trim().toLowerCase()) && payload) {
    for (const field of ['bilder', 'pruefberichte']) {
      if (Array.isArray(payload[field]) && (payload[field] as unknown[]).some(ref => Number(ref) < 0)) return true;
    }
    if (Number(payload.titelBild) < 0) return true;
  }
  // A diagnostic whose parent only exists on this tablet cannot be posted to Django.
  if (operation !== 'delete' && diagnostic && isOfflineEditable(resource) && localParent) return true;
  if (operation === 'delete' && diagnostic && id !== undefined && id < 0) {
    throw new Error('Lokal angelegte Datensätze können in dieser Version noch nicht gelöscht werden.');
  }
  // Temporary IDs have no server counterpart; keep edits local until sync.
  if (operation === 'update' && diagnostic && id !== undefined && id < 0 && isOfflineEditable(resource)) return true;
  const online = await isServerOnline(isStrictOnlineMirror(resource) || resource.trim().toLowerCase() === BAUWERKE_ENDPOINT);
  if (online) {
    if (diagnostic && operation !== 'create' && id !== undefined) {
      const reason = await localPendingReason(resource, id);
      if (reason === 'changes' && operation === 'update' && ['bohrkern', 'probe', 'kernbohrung', 'chloridanalyse'].includes(resource.trim().toLowerCase())) return true;
      if (reason) throw new Error('Dieser Datensatz hat lokale Änderungen oder Konflikte. Bitte zuerst das Bauwerk synchronisieren.');
    }
    return false;
  }
  if (operation !== 'delete' && shouldSaveDiagnosticLocally(true, isOfflineEditable(resource), online, id)) return true;
  throw new OfflineWriteError(resource, operation);
}

/** Server success is distinct from a cache failure. Never retry a committed POST. */
async function mirrorDiagnostic<T>(resource: string, record: T, creating: boolean, recoverCollision = creating && recoverableChild(resource)): Promise<T> {
  if (!localMode()) return record;
  try {
    const row = record as Record<string, unknown>;
    if (!row || !Number.isSafeInteger(row.id) || Number(row.id) <= 0) throw new Error('Ungültige Server-ID');
    if (creating && !recoverableChild(resource) && (await listLocal(resource)).some(existing => Number(existing.id) === Number(row.id))) {
      throw new Error('Lokale ID bereits belegt');
    }
    // Do not clear pending edits or conflicts that appeared during the request.
    const result = recoverCollision ? await mirrorLocal(resource, [row], false, creating, true)
      : await mirrorLocal(resource, [row], false, creating);
    if (result.written !== 1 || result.skipped.length) throw new Error('Lokale Kopie wurde nicht aktualisiert');
    const saved = await getLocal<Record<string, unknown>>(resource, Number(row.id));
    for (const key of ['bauwerk', 'projekt', 'untersuchungsstelle', 'bauwerk_id', 'projekt_id', 'bohrkern', 'probe']) {
      if (key in row && saved[key] !== row[key]) throw new Error(`Lokale Zuordnung ${key} stimmt nicht überein`);
    }
    for (const key of ['bearbeiter', 'bilder', 'media', 'pruefberichte', 'messprotokolle', 'material', 'fotos', 'foto']) {
      const actual = saved[key], expected = row[key];
      if (Array.isArray(expected) && (!Array.isArray(actual) || JSON.stringify([...actual].sort()) !== JSON.stringify([...expected].sort()))) {
        throw new Error(`Lokale Verknüpfung ${key} unvollständig`);
      }
    }
  } catch (error) {
    console.warn('Server gespeichert; lokale Kopie unvollständig', error);
    throw new ServerSavedLocalMirrorError(resource, (record as Record<string, unknown>)?.id, error);
  }
  return record;
}

/** Saves a record returned by an online save into the app database (desktop app only). */
async function mirror<T>(resource: string, record: T): Promise<T> {
  if (localMode() && record && typeof record === 'object' && 'id' in (record as object)) {
    const row = record as Record<string, unknown>;
    // Media rows keep their file; only their details are updated.
    const saved = resource.trim().toLowerCase() === 'media'
      ? mirrorLocal('Media', [row], false)
      : mirrorLocal(resource, [row], true);
    await saved.catch((e) => console.warn(`Lokale Kopie von ${resource} nicht gespeichert`, e));
  }
  return record;
}

/** Copies a photo/file uploaded online, with its file, into the app database (desktop app only). */
async function mirrorUploadedMedia(record: Record<string, unknown>, file: unknown, strict = false): Promise<void> {
  if (!localMode()) return;
  try {
    const id = Number(record?.id);
    if (!Number.isSafeInteger(id) || id <= 0 || !(file instanceof Blob)) throw new Error('Ungültige Datei oder Server-ID');
    if (strict && (await listLocal('Media')).some(row => Number(row.id) === id)) throw new Error('Lokale Media-ID bereits belegt');
    // DRF serializes an empty FileField (notably DocumentMedia.preview_image)
    // as null, while the SQLite/SeaORM string column is non-nullable.
    const metadata = { ...record };
    for (const key of ['beschreibung', 'hochgeladen_von']) {
      if (metadata[key] === null) metadata[key] = '';
    }
    if (metadata.media_type === 'document') {
      for (const key of ['preview', 'preview_image', 'file_format']) {
        if (metadata[key] === null || metadata[key] === undefined) metadata[key] = '';
      }
    }
    await mediaStage('mirror media metadata', () => importLocal('Media', [metadata]));
    await mediaStage('mirror media binary', () => attachLocalMedia(id, file));
    const saved = await mediaStage('verify local media', () => getLocal('Media', id));
    if (!String(saved.datei ?? '').startsWith('local-media/')) throw new Error('Datei ist nicht lokal verfügbar');
  } catch (e) {
    if (strict) throw new ServerSavedLocalMirrorError('Media', record?.id, e);
    console.warn('Lokale Kopie der Datei nicht gespeichert', e);
  }
}

/** Relations the server requires in every update of a diagnostic record. */
const REQUIRED_RELATIONS = ['projekt', 'bauwerk', 'untersuchungsstelle'] as const;

/**
 * The Untersuchungsverfahren endpoint rejects updates without projekt, bauwerk and
 * untersuchungsstelle. Forms that send only changed fields get the missing ones
 * from the record's current server state.
 */
async function withRequiredRelations(utype: string, id: number | string, data: object, signal?: AbortSignal): Promise<object> {
  const payload = data as Record<string, unknown>;
  const missing = REQUIRED_RELATIONS.filter((f) => payload[f] === undefined || payload[f] === null || payload[f] === '');
  if (!missing.length) return data;
  const url = new URL(`${API_BASE_URL}/${DIAGNOSTIK_SUBPATH}/Untersuchungsverfahren/${id}/`);
  url.searchParams.append('Untersuchung', getMethodApiName(utype));
  const response = await fetch(url.toString(), signal ? { signal } : undefined);
  if (!response.ok) return data;
  const current = await response.json() as Record<string, unknown>;
  const completed: Record<string, unknown> = { ...payload };
  for (const field of missing) completed[field] = current[field];
  return completed;
}

/** Removes a record deleted on the server from the app database (desktop app only). */
async function mirrorDelete(resource: string, id: number): Promise<void> {
  if (localMode()) {
    await deleteLocal(resource, id).catch((e) => console.warn(`Lokale Kopie von ${resource} nicht gelöscht`, e));
  }
}

// ToDO might to put this in a proper class.
type IMapping = {
  [key: string]: string;
};
async function localUvGrouped(art: string, bauwerk?: string, projekt?: string, types?: string[]): Promise<any> {
  const methods = getAllKnownMethods().filter(method =>
    (art === 'all' || method.art === art) &&
    (!types?.length || types.some(t => getMethodApiName(t).toLowerCase() === method.apiName.toLowerCase()))
  );
  const byCategory: Record<string, Record<string, any[]>> = {};
  for (const method of methods) {
    const filters: Record<string, string> = {};
    if (bauwerk) filters.bauwerk = String(bauwerk);
    if (projekt) filters.projekt = String(projekt);
    const rows = await listLocal(method.apiName, filters);
    (byCategory[method.art] ??= {})[method.apiName] = rows;
  }
  return byCategory;
}

class ApiConnector {
  GET = 'GET';
  POST = 'POST';
  PATCH = 'PATCH';
  DELETE = 'DELETE';
  PUT = 'PUT';

  constructor() { }
  async getAuthHeaders(): Promise<IMapping> {
    // No authentication is used.
    return {};
  }
  async makeHeaders(additionalHeaders: IMapping = {}): Promise<IMapping> {
    // authHeaders are always needed but additional headers can be provided
    return { ...(await this.getAuthHeaders()), ...additionalHeaders };
  }
  getSelectedBauwerk(): IBauwerk | null {
    return useBauwerkStore().selectedBauwerk;
  }
  getActiveBauwerk(): IBauwerk {
    return useBauwerkStore().activeBauwerk;
  }

  handleError(error: any): any {
    console.log(error);
  }

  formatErrorPayload(errorPayload: unknown): string {
    if (errorPayload === null || errorPayload === undefined) {
      return '';
    }
    if (typeof errorPayload === 'string') {
      return errorPayload;
    }
    if (Array.isArray(errorPayload)) {
      return errorPayload
        .map((item) => this.formatErrorPayload(item))
        .filter(Boolean)
        .join(', ');
    }
    if (typeof errorPayload === 'object') {
      return Object.entries(errorPayload as Record<string, unknown>)
        .map(([key, value]) => {
          const formattedValue = this.formatErrorPayload(value);
          return formattedValue ? `${key}: ${formattedValue}` : key;
        })
        .filter(Boolean)
        .join(' | ');
    }
    return String(errorPayload);
  }

  async createHttpError(response: Response): Promise<Error> {
    const fallbackMessage = `request failed with status ${response.status}, reason: ${response.statusText}`;
    try {
      const contentType = response.headers.get('content-type') ?? '';
      if (contentType.includes('application/json')) {
        const errorPayload = await response.json();
        const formattedPayload = this.formatErrorPayload(errorPayload);
        if (formattedPayload) {
          return new Error(
            `request failed with status ${response.status}, reason: ${formattedPayload}`,
          );
        }
      }

      const errorText = (await response.text()).trim();
      if (errorText) {
        return new Error(
          `request failed with status ${response.status}, reason: ${errorText}`,
        );
      }
    } catch {
      // Fall back to the default message when the body cannot be parsed.
    }

    return new Error(fallbackMessage);
  }

  makeQueryParams(
    includeBauwerkQuery: boolean = false,
    params: IMapping = {},
  ): string {
    const queryies = [];
    // add provided query params
    for (const [key, value] of Object.entries(params)) {
      queryies.push(`${key}=${value}`);
    }
    // solves vite hmr issue where the router path is not set when reloading different files
    if (router.currentRoute.value.name === undefined) {
      router.push(window.location.pathname);
    }
    // include bauwerk_id in query if needed and when a bauwerk is selected
    if (includeBauwerkQuery) {
      if (router.currentRoute.value.params.bauwerkId) {
        queryies.push(
          `bauwerk_id=${router.currentRoute.value.params.bauwerkId}`,
        );
      }
    }
    // join queries and return
    return queryies.length > 0 ? `?${queryies.join('&')}` : '';
  }

  async getResourceList(
    resource: string,
    queryParams: IMapping = {},
  ): Promise<any[]> {
    if (await readLocal()) return listLocal(resource);
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${resource.toLowerCase()}/` +
      this.makeQueryParams(true, queryParams),
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    return await response.json();
  }
  async getXResourceList<T>(
    subpath: string,
    resource: string,
    projekt?: string,
    bauwerk?: string,
    extraParams: Record<
      string,
      string | number | boolean | null | undefined
    > = {},
  ): Promise<T[]> {
    if (await readLocal()) {
      if (resource === 'ImplementedUntersuchungsverfahren') {
        const methods = getAllKnownMethods();
        return {
          VorOrtUntersuchung: methods.filter(m => m.art === 'VorOrtUntersuchung').map(m => m.apiName),
          Laboruntersuchung: methods.filter(m => m.art === 'Laboruntersuchung').map(m => m.apiName),
        } as unknown as T[];
      }
      const filters: Record<string, string | number> = {};
      if (bauwerk) filters.bauwerk = bauwerk;
      if (projekt) filters.projekt = projekt;
      return listLocal<T>(resource, filters);
    }
    const queryParams: IMapping = {};

    if (projekt) {
      queryParams.projekt_id = projekt;
    }
    if (bauwerk) {
      queryParams.bauwerk_id = bauwerk; //TODO: check if this is correct
    }
    // merge extra params (skip null/undefined)
    for (const [k, v] of Object.entries(extraParams)) {
      if (v !== null && v !== undefined) {
        queryParams[k] = String(v);
      }
    }

    const response = await fetch(
      `${API_BASE_URL}/${subpath}/${resource}/` +
      this.makeQueryParams(!bauwerk, queryParams),
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );

    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }

    return await response.json();
  }
  /** Server catalogue only. Never return the union with stale local IDs online. */
  async getServerMaterials<T = Record<string, unknown>>(): Promise<T[]> {
    const response = await fetch(`${API_BASE_URL}/bwd/Material/`, { headers: await this.makeHeaders(), cache: 'no-store' });
    if (!response.ok) throw await this.createHttpError(response);
    const payload = await response.json();
    const rows = Array.isArray(payload) ? payload : payload?.results;
    if (!Array.isArray(rows) || payload?.next || !rows.every(row => Number.isSafeInteger(row?.id) && row.id > 0)) {
      throw new Error('Materialliste konnte nicht vollständig geladen werden.');
    }
    return rows as T[];
  }

  async refreshMaterialCatalogue<T>(onSkipped?: (ids: number[]) => void): Promise<T[]> {
    if (localMode() && !(await isServerOnline(true))) return listLocal<T>('Material');
    const rows = await this.getServerMaterials<Record<string, unknown>>();
    if (!localMode()) return rows as T[];
    const verified: Record<string, unknown>[] = [];
    const skipped: number[] = [];
    for (const row of rows) {
      try {
        // Transactional identity check. Unused legacy cache collisions are
        // not automatically repaired during catalogue refresh. Explicit recovery
        // checks and archives only unused rows.
        await mirrorDiagnostic('Material', row, true, false);
        verified.push(row);
      } catch (error) {
        skipped.push(Number(row.id));
        console.warn('[GATE material] Nicht auswählbar: Server-ID', row.id, error);
      }
    }
    onSkipped?.(skipped);
    return verified as T[];
  }

  /** Validate against Django immediately before a normal online child write.
   * A local-only material ID must never become a server FK (even after reconnect). */
  private async prepareOnlineMaterials(resource: string, data: object): Promise<void> {
    if (!hasMaterialLinks(resource)) return;
    const ids = (data as Record<string, unknown>).material;
    if (!Array.isArray(ids) || !ids.length) return;
    const rows = await this.getServerMaterials<Record<string, unknown>>();
    const selected = ids.map(id => rows.find(row => row.id === id));
    if (selected.some(row => !row)) throw new Error('Ein ausgewähltes Material existiert nicht auf dem Server. Bitte die Materialauswahl aktualisieren und erneut auswählen.');
    if (localMode()) {
      for (const row of selected) {
        // Never reinterpret a selected stale local ID as a different material.
        const local = (await listLocal('Material')).find(item => item.id === row!.id);
        if (local && (local.name !== row!.name || local.beschreibung !== row!.beschreibung)) {
          throw new Error(`Material-ID ${row!.id} hat unterschiedliche lokale und Serverdaten. Bitte Materialliste aktualisieren und bewusst neu auswählen.`);
        }
        try { await mirrorDiagnostic('Material', row!, true, false); }
        catch { throw new Error(`Material-ID ${row!.id} konnte lokal nicht bestätigt werden. Bitte Materialzuordnung prüfen.`); }
      }
    }
  }

  /** Explicit server read; unlike getXResource, never returns a stale local ID. */
  async getServerXResource<T>(subpath: string, resource: string, id: number): Promise<T> {
    if (!Number.isSafeInteger(id) || id <= 0) throw new Error('Ungültige Server-ID.');
    const response = await fetch(`${API_BASE_URL}/${subpath}/${resource}/${id}/`, { headers: await this.makeHeaders(), cache: 'no-store' });
    if (!response.ok) throw await this.createHttpError(response);
    return response.json();
  }

  /** Recover an already committed server record without issuing another POST. */
  async recoverServerChild<T>(resource: 'Bohrkern' | 'Probe' | 'Material', id: number,
    verify?: (record: T) => void): Promise<T> {
    if (isLocalFirstDiagnostic(resource)) throw new Error('Diagnosedaten werden ausschließlich über die Synchronisierung übernommen.');
    if (!(await isServerOnline(true))) throw new OfflineWriteError(resource, 'update');
    const record = await this.getServerXResource<T>('bwd', resource, id);
    if (Number((record as Record<string, unknown>).id) !== id) throw new Error('Unerwartete Server-ID.');
    verify?.(record);
    await this.prepareOnlineMaterials(resource, record as object);
    return mirrorDiagnostic(resource, record, true);
  }

  async getServerInvestigation(type: string, id: number): Promise<Record<string, unknown>> {
    if (!Number.isSafeInteger(id) || id <= 0) throw new Error('Ungültige Server-Untersuchungs-ID.');
    const url = new URL(`${API_BASE_URL}/bwd/Untersuchungsverfahren/${id}/`);
    url.searchParams.set('Untersuchung', getMethodApiName(type));
    const response = await fetch(url.toString(), { headers: await this.makeHeaders(), cache: 'no-store' });
    if (!response.ok) throw await this.createHttpError(response);
    return response.json();
  }

  /** Verify an existing child before PATCH: a reused positive local ID must
   * not silently edit an unrelated server record. */
  private async verifyOnlineChild(resource: string, id: number): Promise<void> {
    if (!localMode() || !hasMaterialLinks(resource)) return;
    const server = await this.getServerXResource<Record<string, unknown>>('bwd', resource, id);
    const cached = await getLocal<Record<string, unknown>>(resource, id);
    const same = Object.entries(cached).every(([key, value]) => {
      if (!(key in server)) return false;
      const other = server[key];
      return Array.isArray(value) && Array.isArray(other)
        ? JSON.stringify([...value].sort()) === JSON.stringify([...other].sort())
        : value === other;
    });
    if (!same) throw new Error(`${resource} ID ${id}: lokale und Serverdaten stimmen nicht überein. Bitte die Zuordnung prüfen; keine Serverdaten geändert.`);
  }
  async getXResource<T>(
    subpath: string,
    resource: string,
    id: number | string,
  ): Promise<T> {
    if (await readLocal()) return getLocal<T>(resource, id);
    const queryParams: IMapping = {};

    const response = await fetch(
      `${API_BASE_URL}/${subpath}/${resource}/${id}/` +
      this.makeQueryParams(true, queryParams),
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    return await response.json();
  }

  async getResource(resource: string, id: number | string): Promise<any> {
    if (await readLocal()) return getLocal(resource, id);
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${resource.toLowerCase()}/${id}/` +
      this.makeQueryParams(true),
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    return await response.json();
  }

  async getBauwerke(): Promise<IBauwerk[]> {
    if (await readLocal()) return listLocal<IBauwerk>('Bauwerk');
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${BAUWERKE_ENDPOINT}/`,
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    return await response.json();
  }

  async getProjekte(all = true): Promise<IProjekt[]> {
    if (await readLocal()) return listLocal<IProjekt>('Projekt');
    return this.getServerProjekte(all);
  }

  /** Fresh server choices for online-only Bauwerk creation, even in Tauri. */
  async getServerProjekte(all = true): Promise<IProjekt[]> {
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${PROJEKTE_ENDPOINT}/` +
      this.makeQueryParams(!all),
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    return await response.json();
  }

  async getPersonen(all = true): Promise<IPerson[]> {
    if (await readLocal()) return listLocal<IPerson>('Person');
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${PERSONEN_ENDPOINT}/` +
      this.makeQueryParams(!all),
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    return await response.json();
  }

  async getFirmen(all = true): Promise<IFirma[]> {
    if (await readLocal()) return listLocal<IFirma>('Firma');
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${FIRMEN_ENDPOINT}/` +
      this.makeQueryParams(!all),
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    return await response.json();
  }

  async postResource(resource: string, data: object): Promise<object> {
    if (await writeLocal(resource, 'create', undefined, data)) return createLocal(resource, data);
    const record = await this.postResourceOnServer(resource, data);
    return isStrictOnlineMirror(resource) ? mirrorDiagnostic(resource, record, true) : mirror(resource, record);
  }

  /** Server is authoritative for Bauwerk. The caller handles the local mirror
   * separately so a cache failure cannot be reported as a failed server POST. */
  async createBauwerkOnServer(data: Pick<IBauwerk, 'bezeichnung' | 'projekt'>): Promise<IBauwerk> {
    if (!(await isServerOnline(true))) throw new OfflineWriteError(BAUWERKE_ENDPOINT, 'create');
    return await this.postResourceOnServer(BAUWERKE_ENDPOINT, data) as IBauwerk;
  }

  async getServerBauwerk(id: number): Promise<IBauwerk> {
    return this.getServerXResource<IBauwerk>(ASSETVERWALTUNG_SUBPATH, BAUWERKE_ENDPOINT, id);
  }
  async updateBauwerkOnServer(id: number, data: object): Promise<IBauwerk> {
    if (!(await isServerOnline(true))) throw new OfflineWriteError(BAUWERKE_ENDPOINT, 'update');
    const response = await fetch(`${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${BAUWERKE_ENDPOINT}/${id}/`, {
      method: this.PATCH, body: JSON.stringify(data), headers: await this.makeHeaders({ 'Content-Type': 'application/json' }),
    });
    if (!response.ok) throw await this.createHttpError(response);
    return response.json();
  }

  private async postResourceOnServer(resource: string, data: object): Promise<object> {
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${resource.toLowerCase()}/`,
      {
        method: this.POST,
        body: JSON.stringify(data),
        headers: await this.makeHeaders({ 'Content-Type': 'application/json' }),
      },
    );
    // error if request failed
    if (response.status !== 201) {
      throw await this.createHttpError(response);
    }
    return await response.json();
  }
  async postxResource(
    sub_path: string,
    resource: string,
    data: object,
    headers: any | undefined = undefined,
    parent?: RelatedParent,
    requireOnline = false,
  ): Promise<any> {
    if (await writeLocal(resource, 'create', undefined, data, parent)) {
      if (requireOnline) throw new Error('Online-Speichern nicht möglich. Bitte Verbindung und lokale Änderungen prüfen.');
      return createLocal(resource, data);
    }
    await this.prepareOnlineMaterials(resource, data);
    if (headers === undefined) {
      headers = { 'Content-Type': 'application/json' };
    }
    const _headers = await this.makeHeaders(headers);
    const response = await fetch(`${API_BASE_URL}/${sub_path}/${resource}/`, {
      method: this.POST,
      body: JSON.stringify(data),
      headers: _headers, // await this.makeHeaders({ "Content-Type": 'application/json'})
    });
    // error if request failed
    if (response.status !== 201) {
      throw await this.createHttpError(response);
    }
    const record = await response.json();
    return isStrictOnlineMirror(resource) ? mirrorDiagnostic(resource, record, true) : mirror(resource, record);
  }

  async patchResource(
    resource: string,
    data: object,
    id: number,
  ): Promise<Response> {
    if (await writeLocal(resource, 'update', id, data)) return (await updateLocal(resource, id, data)) as unknown as Response;
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${resource.toLowerCase()}/${id}/`,
      {
        method: this.PATCH,
        body: JSON.stringify(data),
        headers: await this.makeHeaders({ 'Content-Type': 'application/json' }),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw await this.createHttpError(response);
    }
    const record = await response.json();
    return isStrictOnlineMirror(resource) ? mirrorDiagnostic(resource, record, false) : mirror(resource, record);
  }

  async patchxResource(
    subpath: string,
    resource: string,
    data: object,
    id: number,
    parent?: RelatedParent,
  ): Promise<object> {
    if (await writeLocal(resource, 'update', id, data, parent)) return updateLocal(resource, id, data);
    await this.verifyOnlineChild(resource, id);
    await this.prepareOnlineMaterials(resource, data);
    const response = await fetch(
      `${API_BASE_URL}/${subpath}/${resource}/${id}/`,
      {
        method: this.PATCH,
        body: JSON.stringify(data),
        headers: await this.makeHeaders({ 'Content-Type': 'application/json' }),
      },
    );
    // error if request failed
    if (response.status !== 200) {
      throw await this.createHttpError(response);
    }
    const record = await response.json();
    return isStrictOnlineMirror(resource) ? mirrorDiagnostic(resource, record, false) : mirror(resource, record);
  }

  async deletexResource(
    subpath: string,
    resource: string,
    id: number,
  ): Promise<void> {
    if (await writeLocal(resource, 'delete', id)) return deleteLocal(resource, id);
    const response = await fetch(
      `${API_BASE_URL}/${subpath}/${resource}/${id}/`,
      {
        method: this.DELETE,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 204) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    await mirrorDelete(resource, id);
  }
  async deleteResource(resource: string, id: number): Promise<void> {
    if (await writeLocal(resource, 'delete', id)) return deleteLocal(resource, id);
    const response = await fetch(
      `${API_BASE_URL}/${ASSETVERWALTUNG_SUBPATH}/${resource.toLowerCase()}/${id}/`,
      {
        method: this.DELETE,
        headers: await this.makeHeaders(),
      },
    );
    // error if request failed
    if (response.status !== 204) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    await mirrorDelete(resource, id);
  }

  // Media helpers. hochgeladen_von is not sent (the backend falls back to "Anonymous").
  async getMediaContentAsBlobURL(id: number): Promise<string> {
    if (await readLocal()) return localMediaBlobUrl(id);
    const response = await fetch(`${API_BASE_URL}/bwd/Media/${id}/content/`, {
      method: 'GET',
      headers: await this.makeHeaders(),
    });

    // Handle errors
    if (!response.ok) {
      throw new Error(
        `Request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }

    // Convert response to a Blob
    const blob = await response.blob();

    // Create a Blob URL
    const blobUrl = URL.createObjectURL(blob);
    return blobUrl;
  }

  async uploadMedia(subpath: string, data: any, strictMirror = false): Promise<any> {
    if (isLocalFirstDiagnostic(String(data?.model_name ?? ''))) throw new Error('Diagnosedateien bitte über die lokale Dateiverknüpfung speichern.');
    // Legacy upload for other forms.
    if (!strictMirror && await writeLocal('Media', 'create', undefined, data)) {
      if (!(data.datei instanceof Blob)) throw new Error('Please choose a file to save locally');
      return saveLocalMedia(data, data.datei);
    }
    const formData = new FormData();
    // Füge alle Daten zum FormData hinzu
    formData.append('name', data.name);
    if (data.beschreibung) formData.append('beschreibung', data.beschreibung);
    if (data.local_id !== undefined && data.local_id !== null) formData.append('local_id', String(data.local_id));
    if (data.datei) formData.append('datei', data.datei); // Datei hinzufügen
    if (data.hochgeladen_von)
      formData.append('hochgeladen_von', data.hochgeladen_von);
    formData.append('model_name', data.model_name);
    formData.append('model_pk', String(data.model_pk));
    if (data.projekt) formData.append('projekt', String(data.projekt));
    if (data.type) formData.append('type', data.type);
    if (data.file_format) formData.append('file_format', data.file_format);
    if (data.media_type) formData.append('media_type', data.media_type);
    if (data.bauwerk) formData.append('bauwerk', String(data.bauwerk));

    const upload = async (signal?: AbortSignal) => {
      const response = await fetch(`${API_BASE_URL}/${subpath}/Media/`, {
        method: 'POST',
        body: formData,
        headers: await this.makeHeaders(),
        ...(signal ? { signal } : {}),
      });
      if (response.status === 401 || response.status === 403) {
        throw new Error(`Datei-Upload nicht autorisiert (HTTP ${response.status}). Bitte Anmeldung und Berechtigungen prüfen. Die Datei wurde nicht lokal als Ersatz gespeichert.`);
      }
      if (response.status !== 200 && response.status !== 201) {
        throw await this.createHttpError(response);
      }
      return response.json();
    };
    const uploaded = strictMirror
      ? await mediaStage('Django upload POST', () => mediaRequest(upload, 'Datei-Upload'))
      : await upload();
    await mirrorUploadedMedia(uploaded, data.datei, strictMirror);
    return uploaded;
  }

  /** Save a PDF/image together with its investigation link. Offline never sends a temporary ID to Django. */
  async saveInvestigationAttachment(type: string, id: number, field: 'bilder' | 'pruefberichte', data: Record<string, any>): Promise<{ media: any; investigation: any }> {
    console.info(`[GATE media] ${MEDIA_UPLOAD_BUILD}: ${type} #${id}, ${field}`);
    const resource = getMethodApiName(type);
    const key = resource.toLowerCase();
    if (!['kernbohrung', 'chloridanalyse'].includes(key) || (field === 'pruefberichte' && key !== 'chloridanalyse') || !Number.isSafeInteger(id) || id === 0) {
      throw new Error('Ungültige Untersuchung für Datei');
    }
    if (!(data.datei instanceof Blob) || data.datei.size === 0) throw new Error('Bitte eine nicht leere Datei auswählen.');
    requireDiagnosticLocalRuntime(localMode());
    if (data.datei.size > 96 * 1024 * 1024) throw new Error('Datei überschreitet das lokale Limit von 96 MB.');
    const parent = await mediaStage('load investigation', () => this.BWD.fetchUntersuchungDetailData(id, type, 'VorOrtUntersuchung'));
    const metadata = { ...data, model_name: key, model_pk: id, bauwerk: parent.bauwerk, projekt: parent.projekt,
      media_type: field === 'bilder' ? 'image' : 'document',
      ...(field === 'pruefberichte' ? { file_format: String(data.type ?? (data.datei as File).name?.split('.').pop() ?? '').toLowerCase().slice(0, 10) } : {}) };
    await mediaStage('choose saving route', () => writeLocal(resource, 'update', id, parent));
    console.info('[GATE media] route: LOCAL SQLite (local-first)');
    const media = await mediaStage('save local attachment', () => saveLocalMedia({ ...metadata, attachment_field: field }, data.datei));
    try {
      const investigation = await mediaStage('verify local investigation link', () => this.BWD.fetchUntersuchungDetailData(id, type, 'VorOrtUntersuchung'));
      if (!investigation[field]?.includes(media.id)) throw new Error('Lokale Verknüpfung fehlt');
      return { media, investigation };
    } catch (error) {
      throw new Error(`Datei lokal gespeichert (ID ${media.id}); bitte nicht erneut hinzufügen. ${String(error)}`);
    }
  }

  /** Save only attachment links (not a potentially unsaved measurement draft) and verify read-back. */
  async saveInvestigationMediaLinks(type: string, id: number, patch: { bilder?: number[]; pruefberichte?: number[]; titelBild?: number | null }, requireOnline = false): Promise<any> {
    await mediaStage('save investigation link', () => this.BWD.updateUntersuchung(id, type, patch, true, requireOnline));
    const saved = await mediaStage('verify investigation link', () => this.BWD.fetchUntersuchungDetailData(id, type, 'VorOrtUntersuchung'));
    for (const [field, expected] of Object.entries(patch)) {
      const actual = saved[field];
      if (Array.isArray(expected) ? !Array.isArray(actual) || JSON.stringify([...actual].map(Number).sort((a,b)=>a-b)) !== JSON.stringify([...expected].sort((a,b)=>a-b)) : actual !== expected) {
        throw new Error(`Dateiverknüpfung ${field} konnte nicht aus der Datenbank bestätigt werden.`);
      }
    }
    return saved;
  }

  /** Image metadata follows the parent's route; the local binary remains untouched. */
  async saveInvestigationImageDetails(type: string, parentId: number, mediaId: number, data: {name: string; beschreibung?: string; local_id?: number | null}): Promise<any> {
    const resource = getMethodApiName(type);
    if (!['kernbohrung', 'chloridanalyse'].includes(resource.toLowerCase())) throw new Error('Ungültige Untersuchung für Bild.');
    requireDiagnosticLocalRuntime(localMode());
    const parent = await getLocal(type, parentId);
    if (!Array.isArray(parent.bilder) || !parent.bilder.includes(mediaId)) throw new Error('Bild gehört nicht zu dieser Untersuchung');
    if (await localPendingReason('Media', mediaId) === 'conflict') throw new Error('Bitte zuerst den Bildkonflikt lösen.');
    await writeLocal(resource, 'update', parentId, parent);
    return updateLocal('Media', mediaId, data);
  }

  async deleteMedia(id: number): Promise<boolean> {
    if (await writeLocal('Media', 'delete', id)) { await deleteLocal('Media', id); return true; }
    const response = await fetch(`${API_BASE_URL}/bwd/Media/${id}/`, {
      method: 'DELETE',
      headers: await this.makeHeaders(),
    });

    // response.ok is true if status is in the range 200-299
    if (response.ok) await mirrorDelete('Media', id);
    return response.ok;
  }

  /**
   * Get detailed information for a media item
   */
  async getMediaDetails(app: string, mediaId: number | string): Promise<any> {
    if (await readLocal()) return getLocal('Media', mediaId);
    const response = await fetch(`${API_BASE_URL}/${app}/Media/${mediaId}/`, {
      method: this.GET,
      headers: await this.makeHeaders(),
    });

    if (!response.ok) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }

    return await response.json();
  }

  /**
   * Retrieve multiple media objects in a single request (batch endpoint)
   */
  async getMediaBatch(ids: number[]): Promise<any[]> {
    if (!ids || ids.length === 0) return [];
    if (await readLocal()) return Promise.all(ids.map(id => getLocal('Media', id)));
    const response = await fetch(`${API_BASE_URL}/bwd/Media/batch/`, {
      method: this.POST,
      body: JSON.stringify({ ids }),
      headers: await this.makeHeaders({ 'Content-Type': 'application/json' }),
    });

    if (!response.ok) {
      throw new Error(
        `batch request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }

    return await response.json();
  }

  /**
   * Update media details
   */
  async updateMediaDetails(
    app: string,
    mediaId: number,
    data: any,
  ): Promise<any> {
    if (await writeLocal('Media', 'update', mediaId, data)) return updateLocal('Media', mediaId, data);
    const response = await fetch(`${API_BASE_URL}/${app}/Media/${mediaId}/`, {
      method: this.PATCH,
      body: JSON.stringify(data),
      headers: await this.makeHeaders({ 'Content-Type': 'application/json' }),
    });

    if (!response.ok) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }

    return mirror('Media', await response.json());
  }

  /**
   * Upload media with structure information
   */
  async uploadMediaWithStructureInfo(data: any): Promise<any> {
    if (isLocalFirstDiagnostic(String(data?.structure_type ?? ''))) throw new Error('Diagnosedateien bitte über die lokale Dateiverknüpfung speichern.');
    if (await writeLocal('Media', 'create', undefined, { model_pk: Number(data.structure_id) })) return saveLocalMedia({
      name: data.name ?? (data.file as File)?.name ?? '',
      beschreibung: '', model_name: data.structure_type, model_pk: Number(data.structure_id),
      bauwerk: Number(data.bauwerk), media_type: data.media_type,
    }, data.file);
    const formData = new FormData();
    if (data.name) {
      formData.append('name', data.name);
    }
    formData.append('media_type', data.media_type);
    formData.append('file', data.file);
    formData.append('structure_type', data.structure_type);
    formData.append('structure_id', data.structure_id.toString());
    formData.append('bauwerk', String(data.bauwerk));

    const response = await fetch(`${API_BASE_URL}/bwd/upload-media/`, {
      method: this.POST,
      body: formData,
      headers: await this.makeHeaders(),
    });

    if (!response.ok) {
      throw new Error(
        `Upload failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }

    return await response.json();
  }

  /**
   * Upload multiple media files with structure information (batch upload)
   */
  async batchUploadMedia(data: any): Promise<any> {
    if (isLocalFirstDiagnostic(String(data?.structure_type ?? ''))) throw new Error('Diagnosedateien bitte über die lokale Dateiverknüpfung speichern.');
    if (await writeLocal('Media', 'create', undefined, { model_pk: Number(data.structure_id) })) return Promise.all((data.files ?? []).map((file: File) =>
      saveLocalMedia({ name: data.name ?? file.name, model_name: data.structure_type,
        model_pk: Number(data.structure_id), bauwerk: Number(data.bauwerk), media_type: data.media_type }, file)));
    const formData = new FormData();
    formData.append('structure_type', data.structure_type);
    formData.append('structure_id', data.structure_id.toString());
    formData.append('media_type', data.media_type);
    formData.append('bauwerk', String(data.bauwerk));

    if (data.name) {
      formData.append('name', data.name);
    }

    if (Array.isArray(data.files)) {
      data.files.forEach((file: File) => {
        formData.append('files', file);
      });
    }

    const response = await fetch(
      `${API_BASE_URL}/bwd/upload-media/batch-upload/`,
      {
        method: this.POST,
        body: formData,
        headers: await this.makeHeaders(),
      },
    );

    if (!response.ok) {
      throw new Error(
        `Batch upload failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }

    return await response.json();
  }

  /**
   * Universal function to get data from the backend. The `utype` parameter is used to specify the API subpath.
   *
   * @template T - The type of the response data.
   * @param {string} utype - The type of the investigation procedure.
   * @param {number} id - The ID of the investigation procedure.
   * @returns {Promise<T>} - A promise that resolves to the response data of type T.
   * @throws {Error} - Throws an error if the request fails with a status other than 200.
   */
  async getUntersuchungsverfahrenDetail<T>(
    utype: string,
    id: number,
  ): Promise<T> {
    if (await readLocal()) return getLocal<T>(utype, id);
    const response = await fetch(
      `${API_BASE_URL}/${DIAGNOSTIK_SUBPATH}/Untersuchungsverfahren/${id}/?Untersuchung=${utype}`,
      {
        method: this.GET,
        headers: await this.makeHeaders(),
      },
    );

    // error if request failed
    if (response.status !== 200) {
      throw new Error(
        `request failed with status ${response.status}, reason: ${response.statusText}`,
      );
    }
    return response.json();
  }

  /**
   * Sends a PATCH request to update the details of a specific "Untersuchungsverfahren"
   *
   * @param utype - The type of the investigation procedure.
   * @param id - The ID of the investigation procedure to be updated.
   * @param data - The data to be sent in the body of the PATCH request.
   * @returns A promise that resolves to the response data in JSON format.
   * @throws Will throw an error if the request fails with a status other than 200.
   */
  async patchUntersuchungsverfahrenDetail(
    utype: string,
    id: number,
    data: any,
  ): Promise<any> {
    return this.BWD.updateUntersuchung(id, utype, data);
  }

  /**
   * GET list of a specific Untersuchungsverfahren type.
   */
  async getUntersuchungsverfahrenList<T>(utype: string): Promise<T[]> {
    if (await readLocal()) return listLocal<T>(utype);
    const url = new URL(`${API_BASE_URL}/${DIAGNOSTIK_SUBPATH}/Untersuchungsverfahren/`);
    url.searchParams.append('Untersuchung', utype);
    const routeBauwerkId = router.currentRoute.value.params.bauwerkId;
    if (routeBauwerkId) {
      url.searchParams.append('bauwerk', String(routeBauwerkId));
    }
    const response = await fetch(url.toString(), {
      method: this.GET,
      headers: await this.makeHeaders(),
    });
    if (!response.ok) {
      throw new Error(`fetch list failed ${response.status}`);
    }
    const json = (await response.json()) as Record<string, T[]>;
    return json[utype] || [];
  }

  /**
   * POST (create) a new Untersuchungsverfahren of given type.
   */
  async postUntersuchungsverfahren<T>(utype: string, data: object): Promise<T> {
    return this.BWD.createUntersuchung(utype, data);
  }

  /**
   * PATCH (update) a Untersuchungsverfahren of given type and id.
   */
  async patchUntersuchungsverfahren<T>(
    utype: string,
    id: number | string,
    data: object,
  ): Promise<T> {
    return this.BWD.updateUntersuchung(Number(id), utype, data);
  }

  /**
   * DELETE a Untersuchungsverfahren of given type and id.
   */
  async deleteUntersuchungsverfahren(
    utype: string,
    id: number | string,
  ): Promise<void> {
    if (await writeLocal(getMethodApiName(utype), 'delete', Number(id))) return deleteLocal(utype, Number(id));
    const url = new URL(`${API_BASE_URL}/${DIAGNOSTIK_SUBPATH}/Untersuchungsverfahren/${id}/`);
    url.searchParams.append('Untersuchung', utype);
    const response = await fetch(url.toString(), {
      method: this.DELETE,
      headers: await this.makeHeaders(),
    });
    if (response.status !== 204) {
      throw new Error(`delete failed ${response.status}`);
    }
    await mirrorDelete(getMethodApiName(utype), Number(id));
  }

  BWD = {
    /**
     * Fetches UV data based on the specified art, bauwerk, and projekt, with optional filters.
     *
     * @param art - The type of UV data to fetch (e.g., "VorOrtUntersuchung"). This determines the endpoint used.
     * @param bauwerk - Optional. The bauwerk to filter the data by.
     * @param projekt - Optional. The projekt to filter the data by.
     * @param filters - Optional. An object containing additional filters to apply to the query.
     * @returns A promise that resolves to the fetched UV data as a JSON object.
     * @throws Error if the fetch operation fails.
     */
    async fetchUvData(
      art: string,
      bauwerk?: string,
      projekt?: string,
      filters: object = {},
    ): Promise<any> {
      if (await readLocal()) return localUvGrouped(art, bauwerk, projekt);
      // Compose query params
      const params: any = { ...filters };
      if (bauwerk) params.bauwerk = bauwerk;
      if (projekt) params.projekt = projekt;
      params.art = art;

      // Use makeQueryParams to build the query string
      const queryString = apiConnector.makeQueryParams(false, params);

      // Fetch from the correct endpoint
      const response = await fetch(
        `${API_BASE_URL}/${DIAGNOSTIK_SUBPATH}/Untersuchungsverfahren/${queryString}`,
        {
          method: 'GET',
          headers: await apiConnector.makeHeaders(),
        },
      );
      if (!response.ok) throw new Error(`Failed to fetch ${art} data`);
      return await response.json();
    },
    async fetchVorOrtUntersuchungData(
      bauwerk?: string,
      projekt?: string,
      selectedUntersuchungsverfahrenOptions?: string[],
    ): Promise<any> {
      if (await readLocal()) return localUvGrouped('VorOrtUntersuchung', bauwerk, projekt, selectedUntersuchungsverfahrenOptions);
      const url = new URL('api/bwd/Untersuchungsverfahren/', API_BASE_URL);
      url.searchParams.append('format', 'json');
      url.searchParams.append('art', 'VorOrtUntersuchung');

      if (selectedUntersuchungsverfahrenOptions) {
        const formattedOptions =
          selectedUntersuchungsverfahrenOptions.join(',');

        url.searchParams.append('Untersuchung', formattedOptions);
      }
      if (bauwerk) {
        url.searchParams.append('bauwerk', bauwerk.toString());
      }
      if (projekt) {
        url.searchParams.append('projekt', projekt.toString());
      }

      const response = await fetch(url.toString(), {
        headers: await apiConnector.makeHeaders({
          'Content-Type': 'application/json',
        }),
      });
      if (!response.ok) {
        throw new Error('Fehler beim Laden der Vor-Ort-Untersuchungen');
      }

      return response.json();
    },

    async fetchLaboruntersuchungData(
      bauwerk?: string,
      projekt?: string,
      selectedUntersuchungsverfahrenOptions?: string[],
    ): Promise<any> {
      if (await readLocal()) return localUvGrouped('Laboruntersuchung', bauwerk, projekt, selectedUntersuchungsverfahrenOptions);
      const url = new URL('api/bwd/Untersuchungsverfahren/', API_BASE_URL);
      url.searchParams.append('format', 'json');
      url.searchParams.append('art', 'Laboruntersuchung');

      if (selectedUntersuchungsverfahrenOptions) {
        const formattedOptions =
          selectedUntersuchungsverfahrenOptions.join(',');
        url.searchParams.append('Untersuchung', formattedOptions);
      }
      if (bauwerk) {
        url.searchParams.append('bauwerk', bauwerk.toString());
      }
      if (projekt) {
        url.searchParams.append('projekt', projekt.toString());
      }

      const response = await fetch(url.toString(), {
        headers: await apiConnector.makeHeaders({
          'Content-Type': 'application/json',
        }),
      });
      if (!response.ok) {
        throw new Error('Fehler beim Laden der Laboruntersuchung-Daten');
      }

      return response.json();
    },

    /**
     * Fetches detailed data for a specific Untersuchung (examination) by its ID.
     *
     * @param id - The ID of the Untersuchung to fetch details for.
     * @param untersuchung - The name or type of the Untersuchung.
     * @returns A promise that resolves to the detailed data of the Untersuchung.
     * @throws Will throw an error if the response is not ok.
     */
    async fetchUntersuchungDetailData(
      id: number,
      untersuchung: string,
      art?: string,
    ): Promise<any> {
      if (await readLocal()) return getLocal(untersuchung, id);
      const url = new URL(
        `api/bwd/Untersuchungsverfahren/${id}/`,
        API_BASE_URL,
      );
      url.searchParams.append('Untersuchung', getMethodApiName(untersuchung));
      if (art) url.searchParams.append('art', art);

      const response = await fetch(url.toString(), {
        headers: await apiConnector.makeHeaders(),
      });
      if (!response.ok) {
        throw new Error('Fehler beim Laden der Detaildaten');
      }
      return response.json();
    },

    /**
     * Deletes the specified Untersuchung data by its ID.
     *
     * @param id - The ID of the Untersuchung to delete.
     * @param untersuchung - The name of the Untersuchung to delete.
     * @returns A promise that resolves when the deletion is complete.
     * @throws Will throw an error if the deletion fails.
     */
    async deleteUntersuchungData(
      id: number,
      untersuchung: string,
    ): Promise<void> {
      if (await writeLocal(getMethodApiName(untersuchung), 'delete', id)) return deleteLocal(untersuchung, id);
      const url = new URL(
        `api/bwd/Untersuchungsverfahren/${id}/`,
        API_BASE_URL,
      );
      url.searchParams.append('Untersuchung', getMethodApiName(untersuchung));

      const response = await fetch(url.toString(), {
        method: 'DELETE',
        headers: await apiConnector.makeHeaders(),
      });

      if (!response.ok) {
        throw new Error('Fehler beim Löschen der Untersuchung');
      }
      await mirrorDelete(getMethodApiName(untersuchung), id);
    },

    /**
     * Fetches material data from the API.
     *
     * @returns {Promise<any>} A promise that resolves to the material data.
     * @throws {Error} Throws an error if the request fails.
     */
    async fetchMaterialData(): Promise<any> {
      if (await readLocal()) return listLocal('Material');
      const url = new URL(`api/bwd/Material/`, API_BASE_URL);

      const response = await fetch(url.toString(), {
        headers: await apiConnector.makeHeaders(),
      });
      if (!response.ok) {
        throw new Error('Fehler beim Laden der Materialdaten');
      }
      return response.json();
    },

    /**
     * Fetches the Bearbeiter data from the API.
     *
     * @returns {Promise<any>} A promise that resolves to the Bearbeiter data.
     * @throws {Error} Throws an error if there is an issue with the fetch request.
     */
    async fetchBearbeiterData(): Promise<any> {
      if (await readLocal()) return listLocal('Person');
      const url = new URL(`api/bwd/Bearbeiter/`, API_BASE_URL);

      const response = await fetch(url.toString(), {
        headers: await apiConnector.makeHeaders(),
      });
      if (!response.ok) {
        throw new Error('Fehler beim Laden der Bearbeiterdaten');
      }
      return response.json();
    },

    /**
     * Fetches Bohrkern data from the API.
     *
     * @param {number} id - The ID of the Bohrkern to fetch.
     * @returns {Promise<any>} A promise that resolves to the Bohrkern data.
     * @throws {Error} Throws an error if the data could not be loaded.
     */
    async fetchBohrkernData(id: number): Promise<any> {
      if (await readLocal()) return getLocal('Bohrkern', id);
      const url = new URL(`api/bwd/Bohrkern/${id}/`, API_BASE_URL);
      const response = await fetch(url.toString(), {
        headers: await apiConnector.makeHeaders(),
      });
      if (!response.ok) {
        throw new Error('Fehler beim Laden der Bohrkern-Daten');
      }
      return response.json();
    },
    async fetchProbeData(id: number): Promise<any> {
      if (await readLocal()) return getLocal('Probe', id);
      const url = new URL(`api/bwd/Probe/${id}/`, API_BASE_URL);
      const response = await fetch(url.toString(), {
        headers: await apiConnector.makeHeaders(),
      });
      if (!response.ok) {
        throw new Error('Fehler beim Laden der Probe-Daten');
      }
      return response.json();
    },

    async createUntersuchung(untersuchung: string, data: any): Promise<any> {
      if (await writeLocal(getMethodApiName(untersuchung), 'create', undefined, data)) return createLocal(untersuchung, data);
      const url = new URL(`${API_BASE_URL}/bwd/Untersuchungsverfahren/`);
      const payload = { ...data, type: getMethodApiName(untersuchung) };
      const response = await fetch(url.toString(), {
        method: 'POST',
        body: JSON.stringify(payload),
        headers: await apiConnector.makeHeaders({
          'Content-Type': 'application/json',
        }),
      });

      if (!response.ok) {
        throw await apiConnector.createHttpError(response);
      }
      return mirrorDiagnostic(getMethodApiName(untersuchung), await response.json(), true);
    },

    async updateUntersuchung(
      id: number,
      untersuchung: string,
      data: any,
      attachmentWrite = false,
      requireOnline = false,
    ): Promise<any> {
      if (await writeLocal(getMethodApiName(untersuchung), 'update', id, data)) {
        if (requireOnline) throw new Error('Online-Verknüpfung nicht möglich: Server nicht erreichbar oder lokale Änderungen vorhanden.');
        return updateLocal(untersuchung, id, data);
      }
      const url = new URL(
        `${API_BASE_URL}/bwd/Untersuchungsverfahren/${id}/`,
      );
      url.searchParams.append('Untersuchung', getMethodApiName(untersuchung));

      for (const [field, resource] of [['bohrkern', 'Bohrkern'], ['probe', 'Probe']] as const) {
        const child = Number(data?.[field]);
        if (child > 0) await apiConnector.verifyOnlineChild(resource, child);
      }
      const patch = async (signal?: AbortSignal) => {
        const body = JSON.stringify(await withRequiredRelations(untersuchung, id, data, signal));
        const response = await fetch(url.toString(), {
          method: 'PATCH',
          body,
          headers: await apiConnector.makeHeaders({ 'Content-Type': 'application/json' }),
          ...(signal ? { signal } : {}),
        });
        if (!response.ok) throw await apiConnector.createHttpError(response);
        return response.json();
      };
      const saved = attachmentWrite ? await mediaRequest(patch, 'Dateiverknüpfung') : await patch();
      return mirrorDiagnostic(getMethodApiName(untersuchung), saved, false);
    },
  };
}

const apiConnector = new ApiConnector();
export { API_BASE_URL, apiConnector };
