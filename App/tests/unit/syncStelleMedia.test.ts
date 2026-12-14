import { beforeEach, describe, expect, it, vi } from 'vitest';

const { invoke, fetchMock } = vi.hoisted(() => {
  const fetchMock = vi.fn();
  vi.stubGlobal('window', { fetch: fetchMock });
  return { invoke: vi.fn(), fetchMock };
});
vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => true, invoke }));
vi.mock('@/router/index', () => ({ default: { currentRoute: { value: { params: {} } } } }));

import { isServerOnline, markServerUnreachable } from '@/services/connectivity';
import { syncAll } from '@/services/syncService';
import { apiConnector } from '@/utils/ApiConnector';

type Args = Record<string, any>;
/** Answers of the Rust commands; everything else has nothing to send. */
function commands(answers: Record<string, (args: Args) => unknown> = {}) {
  invoke.mockImplementation(async (command: string, args: Args = {}) => {
    if (answers[command]) return answers[command](args);
    if (command === 'sync_take_creates') return { endpoint: '', localIds: [], records: [] };
    if (command === 'sync_take_pending') return { endpoint: '', body: [] };
    if (command === 'sync_take_uploads' || command === 'sync_media_deletes') return [];
    return undefined;
  });
}
const calls = (command: string) => invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

beforeEach(() => {
  invoke.mockReset();
  fetchMock.mockReset();
});

describe('syncAll', () => {
  it('creates Stellen before investigations, uploads before patches, deletes media last', async () => {
    commands();
    await syncAll();
    const order = invoke.mock.calls.map(([name, args]) => `${name}:${args?.resource ?? ''}`);
    expect(order[0]).toBe('sync_take_creates:Untersuchungsstelle');
    const at = (entry: string) => order.indexOf(entry);
    expect(at('sync_take_creates:Kernbohrung')).toBeLessThan(at('sync_take_uploads:'));
    expect(at('sync_take_uploads:')).toBeLessThan(at('sync_take_pending:Kernbohrung'));
    expect(at('sync_take_pending:Druckfestigkeitspruefung')).toBeLessThan(at('sync_take_pending:Untersuchungsstelle'));
    expect(order[order.length - 1]).toBe('sync_media_deletes:');
  });

  it('uploads each photo on its own and keeps the failed one', async () => {
    const upload = (localId: number) => ({ localId, clientUuid: `uuid${localId}`, linkField: 'bilder',
      record: { name: 'Riss', local_id: 0, model_name: 'kernbohrung', model_pk: 5, bauwerk: 1, media_type: 'image' } });
    commands({
      sync_take_uploads: () => [upload(-1), upload(-2)],
      local_read_media: () => btoa('bytes'),
      local_get: () => ({ datei: 'local-media/x.jpg' }),
    });
    fetchMock.mockResolvedValueOnce(json('kaputt', 500)).mockResolvedValueOnce(json({ id: 31 }, 201));
    const media = (await syncAll()).find((r) => r.resource === 'Media');
    expect(media).toMatchObject({ created: 1, failed: true });
    const form = fetchMock.mock.calls[0][1].body as FormData;
    expect(form.get('client_uuid')).toBe('uuid-1');
    expect(form.get('link_field')).toBe('bilder');
    expect(form.get('local_id')).toBe('0');
    expect((form.get('datei') as File).name).toBe('Riss.jpg');
    expect(calls('sync_apply_creates').map((a) => [a.localIds[0], a.status])).toEqual([[-1, 'FAILED'], [-2, 'OK']]);
  });

  it('removes a deleted photo locally when the server deleted it or no longer has it', async () => {
    commands({ sync_media_deletes: () => [30, 31, 32] });
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(json({}, 404)).mockResolvedValueOnce(json({}, 500));
    const media = (await syncAll()).find((r) => r.resource === 'Media');
    expect(media).toMatchObject({ sent: 3, saved: 2, failed: true });
    expect(calls('local_delete').map((a) => a.id)).toEqual([30, 31]);
  });
});

describe('writes of Untersuchungsstellen and media', () => {
  it('offline: goes to the app database', async () => {
    commands({ local_create: () => ({ id: -1 }) });
    vi.stubGlobal('navigator', { onLine: false });
    markServerUnreachable();
    await apiConnector.postxResource('bwd', 'Untersuchungsstelle', { name: 'Pfeiler' });
    await apiConnector.patchxResource('bwd', 'Media', { name: 'neu' }, 30);
    await apiConnector.deleteMedia(30);
    await expect(apiConnector.postxResource('bwd', 'Probe', {})).rejects.toThrow(/offline nicht angelegt/);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(calls('local_soft_delete')).toEqual([{ resource: 'Media', id: 30 }]);
    vi.stubGlobal('navigator', { onLine: true });
  });

  it('online: records that only exist on this device stay local', async () => {
    commands({ local_create: () => ({ id: -5 }) });
    fetchMock.mockResolvedValue(json({}));
    expect(await isServerOnline(true)).toBe(true);
    await apiConnector.BWD.createUntersuchung('kernbohrung', { untersuchungsstelle: -1 });
    await apiConnector.patchxResource('bwd', 'Untersuchungsstelle', { name: 'x' }, -1);
    await apiConnector.deleteMedia(-3);
    expect(fetchMock.mock.calls.filter(([, init]) => init?.method && init.method !== 'GET')).toEqual([]);
  });

  it('online: photos not uploaded yet are not sent with the investigation', async () => {
    commands({ sync_has_unsynced: () => false, local_mirror: () => ({ written: 1, skipped: [] }),
      local_get: () => ({ id: 5, bilder: [30, -2] }) });
    fetchMock.mockImplementation(async () => json({ id: 5, bilder: [30] }));
    expect(await isServerOnline(true)).toBe(true);
    const saved = await apiConnector.BWD.updateUntersuchung(5, 'kernbohrung',
      { projekt: 1, bauwerk: 1, untersuchungsstelle: 3, bilder: [30, -2] });
    const patch = fetchMock.mock.calls.find(([, init]) => init?.method === 'PATCH');
    expect(JSON.parse(patch![1].body).bilder).toEqual([30]);
    expect(saved.bilder).toEqual([30, -2]);
  });
});
