import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

describe('authentication: login and logout', () => {
    let storage: Map<string, string>;
    let fetchMock: ReturnType<typeof vi.fn>;

    beforeEach(() => {
        // Reload auth.ts for each test: it captures fetch when imported.
        vi.resetModules();

        storage = new Map<string, string>();
        fetchMock = vi.fn();

        vi.stubGlobal('localStorage', {
            getItem: (key: string) => storage.get(key) ?? null,
            setItem: (key: string, value: string) => {
                storage.set(key, value);
            },
            removeItem: (key: string) => {
                storage.delete(key);
            },
        });

        vi.stubGlobal('window', {
            fetch: fetchMock,
        });
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
    });

    it('stores tokens after successful login', async () => {
        fetchMock.mockResolvedValueOnce(
            new Response(
                JSON.stringify({ access: 'test-access', refresh: 'test-refresh' }),
                { status: 200 },
            ),
        );

        const auth = await import('@/services/auth');
        await auth.login('test.engineer', 'test-password');

        expect(auth.isLoggedIn()).toBe(true);
        expect(storage.get('auth.access')).toBe('test-access');
        expect(storage.get('auth.refresh')).toBe('test-refresh');

        const lastOnlineAuth = Number(storage.get('auth.lastOnlineAuthAt'));
        expect(Number.isFinite(lastOnlineAuth)).toBe(true);
        expect(lastOnlineAuth).toBeGreaterThan(0);
        expect(lastOnlineAuth).toBeLessThanOrEqual(Date.now());
        expect(auth.isOfflineSessionValid()).toBe(true);

        const [url, options] = fetchMock.mock.calls[0]!;
        expect(String(url)).toMatch(/\/auth\/token\/$/);
        expect(options.method).toBe('POST');
        expect(JSON.parse(options.body)).toEqual({
            username: 'test.engineer',
            password: 'test-password',
        });
    });

    it('rejects incorrect credentials without storing tokens', async () => {
        fetchMock.mockResolvedValueOnce(
            new Response(null, { status: 401 }),
        );

        const auth = await import('@/services/auth');

        await expect(
            auth.login('test.engineer', 'wrong-password'),
        ).rejects.toThrow('Benutzername oder Passwort ist falsch.');

        expect(auth.isLoggedIn()).toBe(false);
        expect(storage.has('auth.access')).toBe(false);
        expect(storage.has('auth.refresh')).toBe(false);
    });

    it('reports an unreachable login server without storing tokens', async () => {
        fetchMock.mockRejectedValueOnce(new TypeError('Network unavailable'));

        const auth = await import('@/services/auth');

        await expect(
            auth.login('test.engineer', 'test-password'),
        ).rejects.toThrow('Der Server ist nicht erreichbar.');

        expect(auth.isLoggedIn()).toBe(false);
        expect(storage.size).toBe(0);
    });

    it('clears tokens immediately even when logout cannot reach the server', async () => {
        storage.set('auth.access', 'test-access');
        storage.set('auth.refresh', 'test-refresh');
        fetchMock.mockRejectedValueOnce(new TypeError('Network unavailable'));

        const auth = await import('@/services/auth');
        const logout = auth.logout();

        // Local logout must happen before waiting for a network response.
        expect(auth.isLoggedIn()).toBe(false);
        expect(storage.size).toBe(0);

        await expect(logout).resolves.toBeUndefined();

        const [url, options] = fetchMock.mock.calls[0]!;
        expect(String(url)).toMatch(/\/auth\/logout\/$/);
        expect(JSON.parse(options.body)).toEqual({
            refresh: 'test-refresh',
        });
    });

    it('refreshes an expired access token and retries the API request', async () => {
        storage.set('auth.access', 'old-access');
        storage.set('auth.refresh', 'old-refresh');

        fetchMock
            .mockResolvedValueOnce(new Response(null, { status: 401 }))
            .mockResolvedValueOnce(
                new Response(
                    JSON.stringify({
                        access: 'fresh-access',
                        refresh: 'fresh-refresh',
                    }),
                    { status: 200 },
                ),
            )
            .mockResolvedValueOnce(
                new Response(JSON.stringify({ result: 'ok' }), { status: 200 }),
            );

        const auth = await import('@/services/auth');
        const { API_BASE_URL } = await import('@/config/apiBase');
        const onLoggedOut = vi.fn();
        auth.installAuthFetch(onLoggedOut);

        const response = await window.fetch(
            `${API_BASE_URL}/assetverwaltung/bauwerk/`,
        );

        expect(response.status).toBe(200);
        expect(fetchMock).toHaveBeenCalledTimes(3);
        expect(String(fetchMock.mock.calls[1]![0])).toMatch(
            /\/auth\/token\/refresh\/$/,
        );

        const firstHeaders = new Headers(
            fetchMock.mock.calls[0]![1].headers,
        );
        const retryHeaders = new Headers(
            fetchMock.mock.calls[2]![1].headers,
        );

        expect(firstHeaders.get('Authorization')).toBe('Bearer old-access');
        expect(retryHeaders.get('Authorization')).toBe('Bearer fresh-access');
        expect(storage.get('auth.refresh')).toBe('fresh-refresh');
        expect(onLoggedOut).not.toHaveBeenCalled();
    });

    it('clears tokens and signals logout when refresh is rejected', async () => {
        storage.set('auth.access', 'expired-access');
        storage.set('auth.refresh', 'expired-refresh');

        fetchMock
            .mockResolvedValueOnce(new Response(null, { status: 401 }))
            .mockResolvedValueOnce(new Response(null, { status: 401 }));

        const auth = await import('@/services/auth');
        const { API_BASE_URL } = await import('@/config/apiBase');
        const onLoggedOut = vi.fn();
        auth.installAuthFetch(onLoggedOut);

        const response = await window.fetch(
            `${API_BASE_URL}/assetverwaltung/bauwerk/`,
        );

        expect(response.status).toBe(401);
        expect(fetchMock).toHaveBeenCalledTimes(2);
        expect(storage.size).toBe(0);
        expect(auth.isLoggedIn()).toBe(false);
        expect(onLoggedOut).toHaveBeenCalledTimes(1);
    });

    it('does not restore tokens when refresh finishes after logout', async () => {
        storage.set('auth.access', 'old-access');
        storage.set('auth.refresh', 'old-refresh');

        let finishRefresh!: (response: Response) => void;
        const pendingRefresh = new Promise<Response>((resolve) => {
            finishRefresh = resolve;
        });

        fetchMock
            .mockResolvedValueOnce(new Response(null, { status: 401 }))
            .mockReturnValueOnce(pendingRefresh)
            .mockResolvedValueOnce(new Response(null, { status: 204 }));

        const auth = await import('@/services/auth');
        const { API_BASE_URL } = await import('@/config/apiBase');
        const onLoggedOut = vi.fn();
        auth.installAuthFetch(onLoggedOut);

        const request = window.fetch(
            `${API_BASE_URL}/assetverwaltung/bauwerk/`,
        );

        // Wait until refresh is in flight before logging out.
        await vi.waitFor(() => {
            expect(fetchMock).toHaveBeenCalledTimes(2);
        });

        await auth.logout();
        expect(storage.size).toBe(0);
        expect(auth.isLoggedIn()).toBe(false);

        // The old refresh now returns successfully.
        finishRefresh(
            new Response(
                JSON.stringify({
                    access: 'late-access',
                    refresh: 'late-refresh',
                }),
                { status: 200 },
            ),
        );

        const response = await request;

        expect(response.status).toBe(401);
        expect(storage.size).toBe(0);
        expect(auth.isLoggedIn()).toBe(false);

        // Original request, refresh, logout; no authenticated retry.
        expect(fetchMock).toHaveBeenCalledTimes(3);
        expect(String(fetchMock.mock.calls[2]![0])).toMatch(
            /\/auth\/logout\/$/,
        );
    });

    it('keeps the session when token refresh temporarily cannot reach the server', async () => {
        storage.set('auth.access', 'old-access');
        storage.set('auth.refresh', 'old-refresh');

        fetchMock
            .mockResolvedValueOnce(new Response(null, { status: 401 }))
            .mockRejectedValueOnce(new TypeError('Failed to fetch'));

        const auth = await import('@/services/auth');
        const { API_BASE_URL } = await import('@/config/apiBase');
        const onLoggedOut = vi.fn();

        auth.installAuthFetch(onLoggedOut);

        const response = await window.fetch(
            `${API_BASE_URL}/assetverwaltung/bauwerk/`,
        );

        expect(response.status).toBe(401);
        expect(fetchMock).toHaveBeenCalledTimes(2);
        expect(String(fetchMock.mock.calls[1]![0])).toBe(
            `${API_BASE_URL}/auth/token/refresh/`,
        );

        expect(storage.get('auth.access')).toBe('old-access');
        expect(storage.get('auth.refresh')).toBe('old-refresh');
        expect(auth.isLoggedIn()).toBe(true);
        expect(onLoggedOut).not.toHaveBeenCalled();
    });

    it('can refresh successfully after a temporary refresh connection failure', async () => {
        storage.set('auth.access', 'old-access');
        storage.set('auth.refresh', 'old-refresh');

        fetchMock
            // First request: refresh cannot reach the server.
            .mockResolvedValueOnce(new Response(null, { status: 401 }))
            .mockRejectedValueOnce(new TypeError('Failed to fetch'))
            // Later request: refresh succeeds and the API request is retried.
            .mockResolvedValueOnce(new Response(null, { status: 401 }))
            .mockResolvedValueOnce(
                new Response(
                    JSON.stringify({
                        access: 'fresh-access',
                        refresh: 'fresh-refresh',
                    }),
                    { status: 200 },
                ),
            )
            .mockResolvedValueOnce(new Response(null, { status: 200 }));

        const auth = await import('@/services/auth');
        const { API_BASE_URL } = await import('@/config/apiBase');
        const onLoggedOut = vi.fn();

        auth.installAuthFetch(onLoggedOut);

        const url = `${API_BASE_URL}/assetverwaltung/bauwerk/`;

        const first = await window.fetch(url);
        expect(first.status).toBe(401);
        expect(auth.isLoggedIn()).toBe(true);
        expect(onLoggedOut).not.toHaveBeenCalled();

        const second = await window.fetch(url);
        expect(second.status).toBe(200);
        expect(fetchMock).toHaveBeenCalledTimes(5);

        expect(String(fetchMock.mock.calls[3]![0])).toBe(
            `${API_BASE_URL}/auth/token/refresh/`,
        );

        const retryOptions = fetchMock.mock.calls[4]![1] as RequestInit;
        expect(new Headers(retryOptions.headers).get('Authorization')).toBe(
            'Bearer fresh-access',
        );

        expect(storage.get('auth.access')).toBe('fresh-access');
        expect(storage.get('auth.refresh')).toBe('fresh-refresh');
        expect(onLoggedOut).not.toHaveBeenCalled();
    });

    it('allows offline access before 8 hours but not at the deadline', async () => {
        const lastOnlineAuth = Date.UTC(2026, 11, 7, 8);
        storage.set('auth.refresh', 'test-refresh');
        storage.set('auth.lastOnlineAuthAt', String(lastOnlineAuth));

        const auth = await import('@/services/auth');
        const deadline = lastOnlineAuth + auth.OFFLINE_SESSION_WINDOW_MS;

        expect(auth.isOfflineSessionValid(deadline - 1)).toBe(true);
        expect(auth.isOfflineSessionValid(deadline)).toBe(false);
        expect(auth.isOfflineSessionValid(deadline + 1)).toBe(false);

        // Checking validity must not delete saved authentication data.
        expect(storage.get('auth.refresh')).toBe('test-refresh');
    });

    it('rejects missing invalid or future offline authentication timestamps', async () => {
        const now = Date.UTC(2026, 11, 7, 8);
        storage.set('auth.refresh', 'test-refresh');

        const auth = await import('@/services/auth');

        expect(auth.isOfflineSessionValid(now)).toBe(false);

        for (const timestamp of ['', 'invalid', 'Infinity', '-1', String(now + 1)]) {
            storage.set('auth.lastOnlineAuthAt', timestamp);
            expect(auth.isOfflineSessionValid(now)).toBe(false);
        }

        storage.set('auth.lastOnlineAuthAt', String(now));
        storage.delete('auth.refresh');

        expect(auth.isOfflineSessionValid(now)).toBe(false);
    });

    it('allows a valid offline session without contacting the server', async () => {
        storage.set('auth.refresh', 'test-refresh');
        storage.set('auth.lastOnlineAuthAt', String(Date.now()));

        const auth = await import('@/services/auth');

        expect(await auth.ensureSession()).toBe(true);
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it('renews an expired offline window after successful online refresh', async () => {
        const auth = await import('@/services/auth');

        storage.set('auth.access', 'old-access');
        storage.set('auth.refresh', 'old-refresh');
        storage.set(
            'auth.lastOnlineAuthAt',
            String(Date.now() - auth.OFFLINE_SESSION_WINDOW_MS - 1000),
        );

        fetchMock.mockResolvedValueOnce(
            new Response(
                JSON.stringify({
                    access: 'fresh-access',
                    refresh: 'fresh-refresh',
                }),
                { status: 200 },
            ),
        );

        expect(await auth.ensureSession()).toBe(true);
        expect(auth.isOfflineSessionValid()).toBe(true);
        expect(storage.get('auth.access')).toBe('fresh-access');
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(String(fetchMock.mock.calls[0]![0])).toMatch(
            /\/auth\/token\/refresh\/$/,
        );
    });

    it('denies access after the offline window expires when refresh is unavailable', async () => {
        const auth = await import('@/services/auth');
        const previousTimestamp = String(
            Date.now() - auth.OFFLINE_SESSION_WINDOW_MS - 1000,
        );

        storage.set('auth.access', 'old-access');
        storage.set('auth.refresh', 'old-refresh');
        storage.set('auth.lastOnlineAuthAt', previousTimestamp);
        fetchMock.mockRejectedValueOnce(new TypeError('Failed to fetch'));

        expect(await auth.ensureSession()).toBe(false);

        // A failed refresh must not extend the offline window.
        expect(storage.get('auth.lastOnlineAuthAt')).toBe(previousTimestamp);
        expect(auth.isOfflineSessionValid()).toBe(false);
    });

    function accessFor(subject: string): string {
        return `header.${btoa(JSON.stringify({ sub: subject }))}.signature`;
    }

    it('does not replace the draft owner session with a different account', async () => {
        storage.set('auth.access', accessFor('engineer-a'));
        storage.set('auth.refresh', 'original-refresh');
        const auth = await import('@/services/auth');
        fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({
            access: accessFor('engineer-b'), refresh: 'different-refresh',
        }), { status: 200 }));

        await expect(auth.login('other-user', 'password', auth.getSessionSubject()))
            .rejects.toThrow('bisherigen Benutzerkonto');
        expect(storage.get('auth.refresh')).toBe('original-refresh');
        expect(auth.getSessionSubject()).toBe('engineer-a');
    });

    it('can reauthenticate the same draft owner after a rejected refresh', async () => {
        storage.set('auth.access', accessFor('engineer-a'));
        storage.set('auth.refresh', 'expired-refresh');
        const auth = await import('@/services/auth');
        fetchMock.mockResolvedValueOnce(new Response(null, { status: 401 }));
        expect(await auth.ensureSession()).toBe(false);
        expect(auth.getSessionSubject()).toBe('engineer-a');

        fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({
            access: accessFor('engineer-a'), refresh: 'new-refresh',
        }), { status: 200 }));
        await auth.login('same-user', 'password', auth.getSessionSubject());
        expect(auth.isOfflineSessionValid()).toBe(true);
        expect(storage.get('auth.refresh')).toBe('new-refresh');
    });

    it('does not unlock an unidentified mounted draft', async () => {
        const auth = await import('@/services/auth');
        fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({
            access: accessFor('engineer-a'), refresh: 'new-refresh',
        }), { status: 200 }));
        await expect(auth.login('user', 'password', null))
            .rejects.toThrow('bisherigen Benutzerkonto');
        expect(storage.size).toBe(0);
    });

    it('bounds a stalled refresh and keeps the previous offline deadline', async () => {
        vi.useFakeTimers();
        storage.set('auth.access', 'old-access');
        storage.set('auth.refresh', 'old-refresh');
        storage.set('auth.lastOnlineAuthAt', '1');
        fetchMock.mockImplementationOnce((_url, options: RequestInit) =>
            new Promise<Response>((_resolve, reject) => {
                options.signal!.addEventListener('abort', () => reject(new Error('aborted')));
            }),
        );
        const auth = await import('@/services/auth');
        const pending = auth.ensureSession();
        await vi.advanceTimersByTimeAsync(10_000);
        expect(await pending).toBe(false);
        expect(storage.get('auth.lastOnlineAuthAt')).toBe('1');
        expect(storage.get('auth.refresh')).toBe('old-refresh');
    });

    it('does not let an old expiry check reject a successful newer login', async () => {
        storage.set('auth.access', 'old-access');
        storage.set('auth.refresh', 'old-refresh');
        storage.set('auth.lastOnlineAuthAt', '1');
        let finish!: (response: Response) => void;
        fetchMock.mockReturnValueOnce(new Promise<Response>((resolve) => { finish = resolve; }));
        const auth = await import('@/services/auth');
        const pending = auth.ensureSession();
        fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({
            access: accessFor('engineer-a'), refresh: 'new-refresh',
        }), { status: 200 }));
        await auth.login('user', 'password');
        finish(new Response(null, { status: 401 }));
        expect(await pending).toBe(true);
        expect(storage.get('auth.refresh')).toBe('new-refresh');
    });
});
