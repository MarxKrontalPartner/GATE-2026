import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { isNavigationFailure, NavigationFailureType } from 'vue-router';

vi.mock('@/services/auth', () => ({ ensureSession: vi.fn() }));
vi.mock('@/components/bwd/SideDrawer.vue', () => ({ default: {} }));
vi.mock('@/components/projektauswahl/SideDrawer.vue', () => ({ default: {} }));
vi.mock('vue-router', async (importOriginal) => {
  const actual = await importOriginal<typeof import('vue-router')>();
  return { ...actual, createWebHistory: actual.createMemoryHistory };
});

describe('session navigation', () => {
  async function setup() {
    const { ensureSession } = await import('@/services/auth');
    const { sessionLocked } = await import('@/services/sessionLock');
    const { default: router } = await import('@/router');
    // Keep the production guards, but avoid loading unrelated page components.
    for (const route of router.getRoutes()) {
      if (route.name) router.removeRoute(route.name);
    }
    router.addRoute({ path: '/', name: 'index', redirect: '/listenansicht' });
    router.addRoute({ path: '/login', name: 'login', component: {} });
    router.addRoute({ path: '/listenansicht', name: 'bauwerkswahl', component: {} });
    router.addRoute({ path: '/edit', name: 'edit', component: {} });
    return { router, sessionLocked, ensureSession: vi.mocked(ensureSession) };
  }

  beforeEach(() => {
    vi.resetModules();
    vi.clearAllMocks();
    vi.stubGlobal('document', { title: '' });
  });

  afterEach(() => vi.unstubAllGlobals());

  it('redirects an expired startup session to login with its destination', async () => {
    const { router, ensureSession, sessionLocked } = await setup();
    ensureSession.mockResolvedValue(false);
    await router.push('/edit?sample=1');
    expect(router.currentRoute.value.name).toBe('login');
    expect(router.currentRoute.value.query.redirect).toBe('/edit?sample=1');
    expect(sessionLocked.value).toBe(false);
  });

  it('cancels expired navigation and keeps the open edit route mounted', async () => {
    const { router, ensureSession, sessionLocked } = await setup();
    ensureSession.mockResolvedValue(true);
    await router.push('/edit');
    const originalRoute = router.currentRoute.value;
    ensureSession.mockResolvedValue(false);
    const failure = await router.push('/listenansicht');
    expect(isNavigationFailure(failure, NavigationFailureType.aborted)).toBe(true);
    expect(router.currentRoute.value).toBe(originalRoute);
    expect(sessionLocked.value).toBe(true);
  });

  it('allows navigation after authentication recovers and clears the lock', async () => {
    const { router, ensureSession, sessionLocked } = await setup();
    ensureSession.mockResolvedValue(true);
    await router.push('/edit');
    sessionLocked.value = true;
    await router.push('/listenansicht');
    expect(router.currentRoute.value.name).toBe('bauwerkswahl');
    expect(sessionLocked.value).toBe(false);
  });

  it('allows deliberate logout navigation to login', async () => {
    const { router, ensureSession, sessionLocked } = await setup();
    ensureSession.mockResolvedValue(true);
    await router.push('/edit');
    ensureSession.mockResolvedValue(false);
    sessionLocked.value = true;
    await router.push('/login');
    expect(router.currentRoute.value.name).toBe('login');
    expect(sessionLocked.value).toBe(false);
  });

  it('redirects an authenticated visitor away from login without a loop', async () => {
    const { router, ensureSession } = await setup();
    ensureSession.mockResolvedValue(true);
    await router.push('/login');
    expect(router.currentRoute.value.name).toBe('bauwerkswahl');
  });
});
