import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ensureSession } from '@/services/auth';
import { startSessionMonitor } from '@/services/sessionMonitor';

vi.mock('@/services/auth', () => ({
    ensureSession: vi.fn(),
}));

describe('session monitor', () => {
    const checkSession = vi.mocked(ensureSession);
    let stop: (() => void) | undefined;

    beforeEach(() => {
        vi.useFakeTimers();
        checkSession.mockReset();

        vi.stubGlobal('window', {
            setInterval: globalThis.setInterval,
            clearInterval: globalThis.clearInterval,
            addEventListener: vi.fn(),
            removeEventListener: vi.fn(),
        });

        vi.stubGlobal('document', {
            visibilityState: 'visible',
            addEventListener: vi.fn(),
            removeEventListener: vi.fn(),
        });
    });

    afterEach(() => {
        stop?.();
        stop = undefined;
        vi.useRealTimers();
        vi.unstubAllGlobals();
    });

    it('checks automatically without reporting expiry for a valid session', async () => {
        checkSession.mockResolvedValue(true);
        const onExpired = vi.fn();

        stop = startSessionMonitor({
            isActive: () => true,
            onExpired,
            onRenewed: vi.fn(),
        });

        await vi.advanceTimersByTimeAsync(15_000);

        expect(checkSession).toHaveBeenCalledTimes(2);
        expect(onExpired).not.toHaveBeenCalled();
    });

    it('reports expiry once and reports recovery when refresh succeeds', async () => {
        checkSession.mockResolvedValue(false);
        const onExpired = vi.fn();
        const onRenewed = vi.fn();

        stop = startSessionMonitor({
            isActive: () => true,
            onExpired,
            onRenewed,
        });

        await vi.advanceTimersByTimeAsync(30_000);

        expect(onExpired).toHaveBeenCalledTimes(1);
        expect(onRenewed).not.toHaveBeenCalled();

        checkSession.mockResolvedValue(true);
        await vi.advanceTimersByTimeAsync(15_000);

        expect(onRenewed).toHaveBeenCalledTimes(1);

        await vi.advanceTimersByTimeAsync(15_000);
        expect(onRenewed).toHaveBeenCalledTimes(1);
    });

    it('does not check while monitoring is inactive', async () => {
        stop = startSessionMonitor({
            isActive: () => false,
            onExpired: vi.fn(),
            onRenewed: vi.fn(),
        });

        await vi.advanceTimersByTimeAsync(30_000);

        expect(checkSession).not.toHaveBeenCalled();
    });

    it('clears a lock raised by navigation even without a prior monitor expiry', async () => {
        checkSession.mockResolvedValue(true);
        let locked = true;
        const onRenewed = vi.fn(() => { locked = false; });
        stop = startSessionMonitor({
            isActive: () => true,
            isLocked: () => locked,
            onExpired: vi.fn(),
            onRenewed,
        });
        await vi.advanceTimersByTimeAsync(0);
        expect(locked).toBe(false);
        expect(onRenewed).toHaveBeenCalledTimes(1);
        await vi.advanceTimersByTimeAsync(15_000);
        expect(onRenewed).toHaveBeenCalledTimes(1);
    });

    it('ignores a pending result after the monitor is stopped', async () => {
        let finish!: (valid: boolean) => void;
        checkSession.mockReturnValueOnce(
            new Promise<boolean>((resolve) => {
                finish = resolve;
            }),
        );

        const onExpired = vi.fn();

        stop = startSessionMonitor({
            isActive: () => true,
            onExpired,
            onRenewed: vi.fn(),
        });

        stop();
        finish(false);
        await vi.advanceTimersByTimeAsync(30_000);

        expect(checkSession).toHaveBeenCalledTimes(1);
        expect(onExpired).not.toHaveBeenCalled();
        expect(window.removeEventListener).toHaveBeenCalledWith(
            'focus',
            expect.any(Function),
        );
    });
});
