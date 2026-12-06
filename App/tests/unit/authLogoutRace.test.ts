import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { API_BASE_URL } from '../../src/config/apiBase';

const AUTH = `${API_BASE_URL}/auth/`;
const API = `${API_BASE_URL}/bwd/Bauwerk/`;

function json(status: number, body: unknown = {}): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
}

/** A fake server; the refresh answer can be held back to simulate a slow request. */
function setup() {
  const storage = new Map<string, string>();
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => storage.get(k) ?? null,
    setItem: (k: string, v: string) => { storage.set(k, v); },
    removeItem: (k: string) => { storage.delete(k); },
  });
  let releaseRefresh: (res: Response) => void = () => {};
  const calls: string[] = [];
  const fetch = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    calls.push(url);
    if (url === `${AUTH}token/`) return json(200, { access: 'access-1', refresh: 'refresh-1' });
    if (url === `${AUTH}logout/`) return json(200);
    if (url === `${AUTH}token/refresh/`) return new Promise<Response>((resolve) => { releaseRefresh = resolve; });
    return json(401); // the API rejects every access token in these tests
  });
  vi.stubGlobal('window', { fetch });
  return { storage, calls, release: (res: Response) => releaseRefresh(res) };
}

beforeEach(() => vi.resetModules());
afterEach(() => vi.unstubAllGlobals());

describe('auth logout during token refresh', () => {
  it('does not store refreshed tokens after logout', async () => {
    const server = setup();
    const auth = await import('../../src/services/auth');
    auth.installAuthFetch(() => {});
    await auth.login('user', 'pw');

    const request = window.fetch(API); // 401 → starts a refresh that is still running
    await vi.waitFor(() => expect(server.calls).toContain(`${AUTH}token/refresh/`));
    await auth.logout();
    server.release(json(200, { access: 'access-2', refresh: 'refresh-2' }));
    await request;

    expect(auth.isLoggedIn()).toBe(false);
    expect(server.storage.size).toBe(0);
  });

  it('refreshes again after a login that follows a refresh without refresh token', async () => {
    const server = setup();
    const auth = await import('../../src/services/auth');
    auth.installAuthFetch(() => {});
    server.storage.set('auth.access', 'stale'); // access token but no refresh token
    await window.fetch(API);
    expect(server.calls).not.toContain(`${AUTH}token/refresh/`);

    await auth.login('user', 'pw');
    const request = window.fetch(API);
    await vi.waitFor(() => expect(server.calls).toContain(`${AUTH}token/refresh/`));
    server.release(json(200, { access: 'access-2', refresh: 'refresh-2' }));
    await request;
    expect(server.storage.get('auth.refresh')).toBe('refresh-2');
  });
});
