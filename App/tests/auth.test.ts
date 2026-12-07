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
});