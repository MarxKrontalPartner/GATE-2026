/** Server-first Bauwerk creation. The local database is only a mirror. */
import { apiConnector } from '@/utils/ApiConnector';
import { localMode, listLocal, mirrorLocal, localPendingReason } from '@/repositories/localDomainRepository';
import { recordDownloadedBauwerke } from '@/repositories/dashboardRepository';
import type { IBauwerk, IProjekt } from '@/types/apiInterfaces';

type BauwerkInput = Pick<IBauwerk, 'bezeichnung' | 'projekt'>;
export interface BauwerkSaveResult {
  record: IBauwerk;
  localWarning: string | null;
}

export async function createBauwerkOnline(
  input: BauwerkInput, serverProjects: IProjekt[],
): Promise<BauwerkSaveResult> {
  // No local create or fallback on a failed/unauthenticated POST.
  const record = await apiConnector.createBauwerkOnServer(input);
  if (!localMode()) return { record, localWarning: null };

  try {
    if (!Number.isSafeInteger(record.id) || record.id <= 0 || !Array.isArray(record.projekt)) {
      throw new Error('Ungültige Serverantwort für das Bauwerk.');
    }
    // A newly assigned server ID should not already belong to a local Bauwerk.
    // Older builds could create positive local IDs; do not overwrite such rows.
    const existing = await listLocal<IBauwerk>('Bauwerk');
    if (existing.some(row => row.id === record.id)) {
      return { record, localWarning: `Auf dem Server gespeichert (ID ${record.id}). Eine lokale Bauwerk-ID ist bereits belegt. Bitte prüfen Sie die Datenzuordnung vor einem erneuten Download.` };
    }
    // The form loaded these references from Django, not from stale SQLite.
    // Mirror dependencies before the Bauwerk so its M:N links can be stored.
    const projects = serverProjects.filter(project => record.projekt.includes(project.id));
    if (new Set(projects.map(p => p.id)).size !== new Set(record.projekt).size) {
      throw new Error('Projektverknüpfungen fehlen in der Serverauswahl.');
    }
    if (projects.length) {
      const result = await mirrorLocal('Projekt', projects, true);
      if (result.written !== projects.length || result.skipped.length) {
        throw new Error('Lokale Projektkopie unvollständig.');
      }
    }
    const result = await mirrorLocal('Bauwerk', [record], true);
    if (result.written !== 1 || result.skipped.length) {
      throw new Error('Lokale Bauwerkkopie unvollständig.');
    }
    // Rust verifies the local record AND project links match the server.
    // A new Bauwerk with no pending diagnostic changes should be synced.
    if (await recordDownloadedBauwerke([record]) !== 1) {
      throw new Error('Lokale Bauwerkdaten stimmen noch nicht mit dem Server überein.');
    }
    return { record, localWarning: null };
  } catch (error) {
    console.warn('Bauwerk online gespeichert; lokale Kopie unvollständig', error);
    // Django has already committed. Never encourage a duplicate POST.
    return { record, localWarning: 'Auf dem Server gespeichert. Die lokale Kopie konnte nicht vollständig aktualisiert werden. Bitte laden Sie die Serverdaten erneut herunter.' };
  }
}

/** All scalar Bauwerk fields, with project membership deliberately unchanged. */
export type BauwerkEdit = Omit<IBauwerk, 'id' | 'projekt'>;
const EDIT_KEYS = ['bezeichnung', 'bauwerksnummer', 'bauwerkstyp', 'bauweise', 'beschreibung', 'bemerkung', 'strasse', 'archived'] as const;
function sameProjects(a: IBauwerk, b: IBauwerk) {
  return JSON.stringify([...(a.projekt ?? [])].sort((x, y) => x - y)) === JSON.stringify([...(b.projekt ?? [])].sort((x, y) => x - y));
}
export function sameBauwerkSnapshot(a: IBauwerk, b: IBauwerk): boolean {
  return a.id === b.id && sameProjects(a, b) && EDIT_KEYS.every(key => (a[key] ?? '') === (b[key] ?? ''));
}
export async function loadBauwerkForEdit(local: IBauwerk): Promise<IBauwerk> {
  const server = await apiConnector.getServerBauwerk(local.id);
  if (!sameBauwerkSnapshot(local, server)) throw new Error('Lokale Bauwerkdaten und Serverdaten unterscheiden sich. Bitte zuerst die Bauwerkzuordnung und Serverdaten prüfen.');
  if (localMode() && await localPendingReason('Bauwerk', local.id)) throw new Error('Lokale Bauwerkänderungen oder Konflikte müssen zuerst geklärt werden.');
  return server;
}
export async function editBauwerkOnline(original: IBauwerk, input: BauwerkEdit): Promise<BauwerkSaveResult> {
  const current = await apiConnector.getServerBauwerk(original.id);
  if (!sameBauwerkSnapshot(original, current)) throw new Error('Das Bauwerk wurde zwischenzeitlich geändert. Bitte neu öffnen.');
  if (localMode() && await localPendingReason('Bauwerk', original.id)) throw new Error('Lokale Bauwerkänderungen oder Konflikte müssen zuerst geklärt werden.');
  const name = input.bezeichnung.trim();
  if (!name || name.length > 100) throw new Error('Bitte eine gültige Bezeichnung eingeben (max. 100 Zeichen).');
  // Whitelist scalar fields; never overwrite the project links from a stale draft.
  const data = Object.fromEntries(EDIT_KEYS.map(key => [key, key === 'bezeichnung' ? name : input[key]]));
  const record = await apiConnector.updateBauwerkOnServer(original.id, data);
  if (!localMode()) return { record, localWarning: null };
  try {
    if (record.id !== original.id || !sameProjects(original, record)) throw new Error('Unerwartete Serverzuordnung');
    const result = await mirrorLocal('Bauwerk', [record], false, false);
    if (result.written !== 1 || result.skipped.length) throw new Error('Lokale Kopie unvollständig');
    if (await recordDownloadedBauwerke([record]) !== 1) throw new Error('Lokale Bauwerkdaten stimmen noch nicht mit dem Server überein.');
    return { record, localWarning: null };
  } catch (error) {
    console.warn('Bauwerk auf Server geändert, lokale Kopie unvollständig', error);
    return { record, localWarning: 'Bauwerk auf dem Server geändert, lokale Kopie unvollständig. Bitte Serverdaten prüfen; Änderungen nicht erneut senden.' };
  }
}
