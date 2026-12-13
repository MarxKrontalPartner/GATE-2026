import { ref, onMounted, onActivated, onDeactivated, onBeforeUnmount } from 'vue';
import { isTauri } from '@tauri-apps/api/core';
import { listConflicts } from '@/services/syncService';
import { normalizeMethodKey } from '@/utils/UntersuchungsverfahrenRegistry';

// Shared read-only snapshot; never match records by ID alone.
const counts = ref(new Map<string, number>());
const conflictError = ref(false);
let pending: Promise<void> | null = null;
let active = 0;
let timer: ReturnType<typeof setInterval> | undefined;
function refresh(): Promise<void> {
  if (!isTauri()) return Promise.resolve();
  if (pending) return pending;
  pending = (async () => {
    try {
      const rows = await listConflicts();
      const next = new Map<string, number>();
      for (const row of rows) {
        if (!['bauwerksdiagnostik_kernbohrung', 'bauwerksdiagnostik_chloridanalyse'].includes(row.table)) continue;
        const key = `${row.table}:${row.id}`;
        next.set(key, (next.get(key) ?? 0) + 1);
      }
      counts.value = next;
      conflictError.value = false;
    } catch (error) {
      conflictError.value = true;
      console.warn('Konfliktstatus konnte nicht geladen werden.', error);
    }
  })().finally(() => { pending = null; });
  return pending;
}
export function useConflictIndicators() {
  let subscribed = false;
  function start() {
    if (subscribed || !isTauri()) return;
    subscribed = true;
    active++;
    void refresh();
    if (!timer) timer = setInterval(() => { void refresh(); }, 5000);
  }
  function stop() {
    if (!subscribed) return;
    subscribed = false;
    if (--active === 0 && timer) { clearInterval(timer); timer = undefined; }
  }
  onMounted(start);
  onActivated(start);
  onDeactivated(stop);
  onBeforeUnmount(stop);
  function conflictCount(type: string, id: number): number {
    const method = normalizeMethodKey(type).toLowerCase();
    if (method !== 'kernbohrung' && method !== 'chloridanalyse') return 0;
    return counts.value.get(`bauwerksdiagnostik_${method}:${id}`) ?? 0;
  }
  function siteConflictCount(methods: readonly {type: string; id: number}[]): number {
    return methods.reduce((sum, method) => sum + conflictCount(method.type, method.id), 0);
  }
  return { conflictCount, siteConflictCount, conflictError };
}
