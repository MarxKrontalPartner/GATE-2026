import { ensureSession } from '@/services/auth';

interface SessionMonitorOptions {
    isActive: () => boolean;
    isLocked?: () => boolean;
    onExpired: () => void;
    onRenewed: () => void;
    intervalMs?: number;
}

export function startSessionMonitor({
    isActive,
    isLocked = () => false,
    onExpired,
    onRenewed,
    intervalMs = 15_000,
}: SessionMonitorOptions): () => void {
    let stopped = false;
    let checking = false;
    let expired = false;

    async function check() {
        if (stopped || checking || !isActive()) return;

        checking = true;

        try {
            const valid = await ensureSession();

            // The app may have unmounted or changed routes during refresh.
            if (stopped || !isActive()) return;

            if (!valid && !expired) {
                expired = true;
                onExpired();
            } else if (valid && (expired || isLocked())) {
                expired = false;
                onRenewed();
            }
        } finally {
            checking = false;
        }
    }

    function onVisibilityChange() {
        if (document.visibilityState === 'visible') {
            void check();
        }
    }

    const timer = window.setInterval(() => {
        void check();
    }, intervalMs);

    window.addEventListener('focus', check);
    window.addEventListener('online', check);
    document.addEventListener('visibilitychange', onVisibilityChange);

    void check();

    return () => {
        stopped = true;
        window.clearInterval(timer);
        window.removeEventListener('focus', check);
        window.removeEventListener('online', check);
        document.removeEventListener('visibilitychange', onVisibilityChange);
    };
}
