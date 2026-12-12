/**
 * Login and logout against Keycloak, through the Django endpoints in
 * Server/core/authentication (api/auth/token/, token/refresh/, logout/).
 *
 * Tokens are kept in localStorage, so the app stays logged in after a restart,
 * also while offline. `installAuthFetch` adds the access token to every request
 * to the API and gets a new one with the refresh token when the server answers 401.
 */
import { API_BASE_URL } from '@/config/apiBase';

const ACCESS_KEY = 'auth.access';
const REFRESH_KEY = 'auth.refresh';
const LAST_ONLINE_AUTH_KEY = 'auth.lastOnlineAuthAt';
export const OFFLINE_SESSION_WINDOW_MS = 8 * 60 * 60 * 1000;
const AUTH_URL = `${API_BASE_URL}/auth/`;

interface TokenPair { access: string; refresh: string }

// Used only to keep a mounted draft with the same account, not to verify JWTs.
function tokenSubject(token: string | null): string | null {
  try {
    const part = token?.split('.')[1];
    if (!part) return null;
    const base64 = part.replace(/-/g, '+').replace(/_/g, '/');
    const claims = JSON.parse(atob(base64.padEnd(Math.ceil(base64.length / 4) * 4, '=')));
    return typeof claims.sub === 'string' && claims.sub ? claims.sub : null;
  } catch {
    return null;
  }
}

// Retained after a rejected refresh so the open form can require the same user.
let sessionSubject = tokenSubject(read(ACCESS_KEY));

export function getSessionSubject(): string | null {
  return sessionSubject;
}

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string | null) {
  try {
    if (value) localStorage.setItem(key, value);
    else localStorage.removeItem(key);
  } catch {
    // storage blocked: the login then only lasts until the next reload
  }
}

function store(tokens: TokenPair | null) {
  if (tokens) sessionSubject = tokenSubject(tokens.access);
  write(ACCESS_KEY, tokens?.access ?? null);
  write(REFRESH_KEY, tokens?.refresh ?? null);

  // Called after successful online login/refresh, or when clearing tokens.
  write(
    LAST_ONLINE_AUTH_KEY,
    tokens ? String(Date.now()) : null,
  );
}

/** The unpatched fetch, so auth requests never go through the token handling. */
const plainFetch: typeof window.fetch = window.fetch.bind(window);

async function postAuth(path: string, body: unknown): Promise<Response> {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 10_000);
  try {
    return await plainFetch(`${AUTH_URL}${path}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal: controller.signal,
    });
  } catch {
    throw new Error('Der Server ist nicht erreichbar.');
  } finally {
    clearTimeout(timeout);
  }
}

export function isLoggedIn(): boolean {
  return read(REFRESH_KEY) !== null;
}

export function isOfflineSessionValid(now = Date.now()): boolean {
  if (!isLoggedIn()) return false;

  const stored = read(LAST_ONLINE_AUTH_KEY);
  if (stored === null || stored.trim() === '') return false;

  const lastOnlineAuth = Number(stored);

  return (
    Number.isFinite(lastOnlineAuth) &&
    lastOnlineAuth > 0 &&
    lastOnlineAuth <= now &&
    now - lastOnlineAuth < OFFLINE_SESSION_WINDOW_MS
  );
}
export async function ensureSession(): Promise<boolean> {
  if (!isLoggedIn()) return false;
  if (isOfflineSessionValid()) return true;

  // An expired offline window requires successful online authentication.
  await refreshAccess();
  // Login/logout may have changed the session while refresh was in flight.
  return isOfflineSessionValid();
}

let refreshing: Promise<string | null> | null = null;

/**
 * Increases on every login and logout. A token refresh that started in an
 * earlier session must not store its result: otherwise a refresh still running
 * during logout would save new tokens and log the user back in.
 */
let session = 0;

function startNewSession() {
  session += 1;
  refreshing = null; // a later 401 must not wait for the old session's refresh
}

export async function login(
  username: string,
  password: string,
  expectedSubject?: string | null,
): Promise<void> {
  const res = await postAuth('token/', { username, password });
  if (res.status === 401) throw new Error('Benutzername oder Passwort ist falsch.');
  if (res.status === 400) throw new Error('Bitte Benutzername und Passwort eingeben.');
  if (!res.ok) throw new Error(`Anmeldung fehlgeschlagen (HTTP ${res.status}).`);
  const tokens: TokenPair = await res.json();
  if (expectedSubject !== undefined &&
      (!expectedSubject || tokenSubject(tokens.access) !== expectedSubject)) {
    throw new Error('Bitte melden Sie sich mit dem bisherigen Benutzerkonto an.');
  }
  startNewSession();
  store(tokens);
}

/** Ends the Keycloak session if the server is reachable; logs out locally in any case. */
export async function logout(): Promise<void> {
  const refresh = read(REFRESH_KEY);
  startNewSession();
  store(null);
  sessionSubject = null;
  if (refresh) {
    try {
      await postAuth('logout/', { refresh });
    } catch {
      // offline: the local logout is enough, the session expires in Keycloak
    }
  }
}

/** New access token from the refresh token; null when the login has expired. */
function refreshAccess(): Promise<string | null> {
  if (refreshing) return refreshing;
  // Checked before the async part: returning early inside it would run `finally`
  // before `refreshing` is assigned and leave a finished promise cached forever.
  const refresh = read(REFRESH_KEY);
  if (!refresh) return Promise.resolve(null);

  const run = requestRefresh(refresh, session).finally(() => {
    if (refreshing === run) refreshing = null;
  });
  refreshing = run;
  return run;
}

async function requestRefresh(refresh: string, mine: number): Promise<string | null> {
  try {
    const res = await postAuth('token/refresh/', { refresh });
    if (mine !== session) return null; // logged out (or in again) meanwhile
    if (res.status === 401) {
      store(null);
      return null;
    }
    if (!res.ok) return null;
    const tokens: TokenPair = await res.json();
    if (mine !== session) return null; // reading the body is async as well
    store(tokens);
    return tokens.access;
  } catch {
    return null; // offline: keep the tokens and try again later
  }
}

function requestUrl(input: RequestInfo | URL): string {
  if (typeof input === 'string') return input;
  if (input instanceof URL) return input.href;
  return input.url;
}

function withToken(input: RequestInfo | URL, init: RequestInit | undefined, token: string): RequestInit {
  const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
  headers.set('Authorization', `Bearer ${token}`);
  return { ...init, headers };
}

/**
 * Adds the access token to all requests to the API (also those made with
 * window.fetch in other modules). On 401 it refreshes the token once and
 * repeats the request; if the login has expired, `onLoggedOut` is called.
 */
export function installAuthFetch(onLoggedOut: () => void) {
  window.fetch = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = requestUrl(input);
    const token = read(ACCESS_KEY);
    if (!url.startsWith(API_BASE_URL) || url.startsWith(AUTH_URL) || !token) {
      return plainFetch(input, init);
    }

    const response = await plainFetch(input, withToken(input, init, token));
    // A Request object's body can only be read once, so it is not repeated.
    if (response.status !== 401 || input instanceof Request) return response;

    const fresh = await refreshAccess();
    if (init?.signal?.aborted) throw new DOMException('Request aborted', 'AbortError');
    if (fresh) return plainFetch(input, withToken(input, init, fresh));
    if (!isLoggedIn()) onLoggedOut();
    return response;
  };
}
