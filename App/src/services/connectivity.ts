/**
 * Is the Django server reachable? Decides whether the desktop app works
 * online (server + local copy) or offline (local database only).
 *
 * The result is cached for a short time so not every API call probes.
 * A failed request marks the server as unreachable immediately.
 */
import { API_BASE_URL } from '@/config/apiBase';

const CACHE_MS = 15_000;
const PROBE_TIMEOUT_MS = 4_000;
// main.ts installs authentication after module evaluation. Reachability is not authorization.
const probeFetch = typeof window !== 'undefined' ? window.fetch.bind(window) : undefined;

let serverOnline: boolean | null = null; // null = not checked yet
let checkedAt = 0;
let probing: Promise<boolean> | null = null;
const reachableListeners: Array<() => void> = [];

function setOnline(value: boolean): boolean {
  const cameBack = value && serverOnline !== true;
  serverOnline = value;
  checkedAt = Date.now();
  if (cameBack) reachableListeners.forEach((listener) => listener());
  return value;
}

async function probe(): Promise<boolean> {
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    // Send the existing token when available, without waiting for token refresh.
    // Any HTTP answer means the server is reachable (including HTTP 401).
    const headers: Record<string, string> = {};
    try { const token = localStorage.getItem('auth.access'); if (token) headers.Authorization = `Bearer ${token}`; } catch { /* storage may be unavailable */ }

    return await Promise.race([
      (probeFetch ?? window.fetch.bind(window))(`${API_BASE_URL}/assetverwaltung/bauwerk/`, { method: 'HEAD', headers, cache: 'no-store', signal: controller.signal }).then(() => true),
      new Promise<boolean>(resolve => {
        timer = setTimeout(() => { resolve(false); controller.abort(); }, PROBE_TIMEOUT_MS);
      }),
    ]);
  } catch {
    return false;
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

export async function isServerOnline(force = false): Promise<boolean> {
  if (!force && serverOnline !== null && Date.now() - checkedAt < CACHE_MS) return serverOnline;
  probing ??= probe().then((reachable) => {
    probing = null;
    return setOnline(reachable);
  });
  return probing;
}

/** Called when a request to the server failed with a network error. */
export function markServerUnreachable(): void {
  setOnline(false);
}

/** Runs `listener` whenever the server becomes reachable (also the first time). */
export function onServerReachable(listener: () => void): void {
  reachableListeners.push(listener);
}

/** Re-checks the server regularly, so a reconnect is noticed without user action. */
export function watchServer(intervalMs = 30_000): void {
  void isServerOnline(true);
  setInterval(() => void isServerOnline(true), intervalMs);
  window.addEventListener('online', () => void isServerOnline(true));
  window.addEventListener('offline', () => void isServerOnline(true));
}

/** Resources that can be changed without a server connection. */
const OFFLINE_EDITABLE = ['untersuchungsstelle', 'media', 'bohrkern', 'probe', 'rueckprallhammer', 'kernbohrung', 'rissbreitenmessung', 'chloridanalyse', 'druckfestigkeitspruefung'];

export function isOfflineEditable(resource: string): boolean {
  return OFFLINE_EDITABLE.includes(resource.trim().toLowerCase());
}

export class OfflineWriteError extends Error {
  constructor(resource: string, operation: string) {
    super(
      `Keine Verbindung zum Server: ${resource} kann offline nicht ` +
      `${operation === 'delete' ? 'gelöscht' : operation === 'create' ? 'angelegt' : 'geändert'} werden. ` +
      'Offline können Untersuchungsstellen und Untersuchungen (Rückprallhammer, Kernbohrung, Rissbreitenmessung, ' +
      'Chloridanalyse, Druckfestigkeitsprüfung) angelegt und bearbeitet werden.',
    );
    this.name = 'OfflineWriteError';
  }
}
