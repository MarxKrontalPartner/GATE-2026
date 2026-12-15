import { beforeEach, describe, expect, it, vi } from 'vitest';

const { invoke, fetchMock } = vi.hoisted(() => {
  const fetchMock = vi.fn();
  vi.stubGlobal('window', { fetch: fetchMock });
  return { invoke: vi.fn(), fetchMock };
});
vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => true, invoke }));
vi.mock('@/router/index', () => ({ default: { currentRoute: { value: { params: {} } } } }));

import { isServerOnline, markServerUnreachable } from '@/services/connectivity';
import { syncAll, syncBuilding } from '@/services/syncService';
import { apiConnector } from '@/utils/ApiConnector';

type Args = Record<string, any>;
/** Answers of the Rust commands; everything else has nothing to send. */
function commands(answers: Record<string, (args: Args) => unknown> = {}) {
  invoke.mockImplementation(async (command: string, args: Args = {}) => {
    if (answers[command]) return answers[command](args);
    if (command === 'sync_take_creates') return { endpoint: '', localIds: [], records: [] };
    if (command === 'sync_take_pending') return { endpoint: '', body: [] };
    if (command === 'sync_take_uploads' || command === 'sync_media_deletes') return [];
    if (command === 'sync_pending_count') return 0;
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
    expect(at('sync_take_creates:Bohrkern')).toBeLessThan(at('sync_take_creates:Probe'));
    expect(at('sync_take_creates:Probe')).toBeLessThan(at('sync_take_creates:Kernbohrung'));
    expect(at('sync_take_creates:Kernbohrung')).toBeLessThan(at('sync_take_uploads:'));
    expect(at('sync_take_uploads:')).toBeLessThan(at('sync_take_pending:Kernbohrung'));
    expect(at('sync_take_pending:Druckfestigkeitspruefung')).toBeLessThan(at('sync_take_pending:Untersuchungsstelle'));
    expect(order[order.length - 1]).toBe('sync_media_deletes:');
  });

  it('passes the selected Bauwerk to every queue reader', async () => {
    commands();
    await syncBuilding(11);
    for (const command of ['sync_take_creates', 'sync_take_pending', 'sync_take_uploads', 'sync_media_deletes']) {
      expect(calls(command).length).toBeGreaterThan(0);
      expect(calls(command).every(args => args.bauwerkId === 11)).toBe(true);
    }
  });

  it('continues independent uploads and patches after a failed Kernbohrung create', async () => {
    const pending = [{ id: 7, patch: [{ field: 'bemerkung', base: 'alt', new: 'neu' }] }];
    commands({
      sync_take_creates: ({ resource }) => resource === 'Kernbohrung'
        ? { endpoint: 'bwd/Kernbohrung/', localIds: [-19], records: [{ bohrkern: -7 }] }
        : resource === 'Chloridanalyse'
          ? { endpoint: 'bwd/Chloridanalyse/', localIds: [-13], records: [{ bemerkung: 'neu' }] }
          : { endpoint: '', localIds: [], records: [] },
      sync_take_pending: ({ resource }) => resource === 'Kernbohrung'
        ? { endpoint: 'bwd/Kernbohrung/sync/', body: pending }
        : { endpoint: '', body: [] },
      sync_media_deletes: () => [31],
    });
    fetchMock.mockResolvedValueOnce(json({ bohrkern: ['Invalid pk'] }, 400))
      .mockResolvedValueOnce(json([{ id: 23 }], 201))
      .mockResolvedValueOnce(json({ status: 'CONFLICT', saved: [], conflicts: [{ id: 7 }] }, 409));
    const results = await syncAll();
    expect(results.find(r => r.resource === 'Kernbohrung')).toMatchObject({ failed: true, sent: 1, conflicts: 1 });
    expect(results.find(r => r.resource === 'Chloridanalyse')).toMatchObject({ created: 1, failed: false });
    expect(calls('sync_apply_creates').map(a => [a.resource, a.status])).toEqual([
      ['Kernbohrung', 'FAILED'], ['Chloridanalyse', 'OK'],
    ]);
    expect(calls('sync_take_uploads')).toHaveLength(1);
    expect(calls('sync_apply')).toEqual([{ resource: 'Kernbohrung', status: 'CONFLICT',
      body: { status: 'CONFLICT', saved: [], conflicts: [{ id: 7 }] }, sent: pending }]);
    expect(calls('sync_media_deletes')).toHaveLength(0);
  });

  it('defers media deletions when field changes conflict even if uploads succeed', async () => {
    commands({
      sync_take_pending: ({ resource }) => resource === 'Kernbohrung'
        ? { endpoint: 'bwd/Kernbohrung/sync/', body: [{ id: 7, patch: [] }] }
        : { endpoint: '', body: [] },
      sync_media_deletes: () => [31],
    });
    fetchMock.mockResolvedValueOnce(json({ status: 'CONFLICT', saved: [], conflicts: [{ id: 7 }] }, 409));
    const results = await syncAll();
    expect(results.find(r => r.resource === 'Kernbohrung')).toMatchObject({ conflicts: 1, failed: false });
    expect(calls('sync_media_deletes')).toHaveLength(0);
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
  const writes = () => fetchMock.mock.calls.filter(([, init]) =>
    ['POST', 'PATCH', 'PUT', 'DELETE'].includes(String(init?.method).toUpperCase()));

  it('offline: saves Stellen, media metadata and Probe locally; blocks media deletion', async () => {
    commands({ local_create: () => ({ id: -1 }), local_update: ({ id, data }) => ({ id, ...data }) });
    vi.stubGlobal('navigator', { onLine: false });
    fetchMock.mockRejectedValue(new Error('Server unreachable'));
    markServerUnreachable();
    try {
      await apiConnector.postxResource('bwd', 'Untersuchungsstelle', { name: 'Pfeiler' });
      await apiConnector.patchxResource('bwd', 'Media', { name: 'neu' }, 30);
      await apiConnector.postxResource('bwd', 'Probe', { probenbezeichnung: 'P1' });
      await expect(apiConnector.deleteMedia(30)).rejects.toThrow(/offline nicht gelöscht/);
      expect(calls('local_create')).toEqual([
        { resource: 'Untersuchungsstelle', data: { name: 'Pfeiler' } },
        { resource: 'Probe', data: { probenbezeichnung: 'P1' } },
      ]);
      expect(calls('local_update')).toEqual([{ resource: 'Media', id: 30, data: { name: 'neu' } }]);
      expect(calls('local_soft_delete')).toEqual([]);
      expect(calls('local_delete')).toEqual([]);
      expect(writes()).toEqual([]);
    } finally {
      vi.stubGlobal('navigator', { onLine: true });
    }
  });

  it('online: records that only exist on this device stay local; temporary media deletion is blocked', async () => {
    commands({ local_create: () => ({ id: -5 }), local_update: ({ id, data }) => ({ id, ...data }) });
    fetchMock.mockResolvedValue(json({}));
    expect(await isServerOnline(true)).toBe(true);
    await apiConnector.BWD.createUntersuchung('kernbohrung', { untersuchungsstelle: -1 });
    await apiConnector.patchxResource('bwd', 'Untersuchungsstelle', { name: 'x' }, -1);
    await expect(apiConnector.deleteMedia(-3)).rejects.toThrow(/bis zur Integration der Lösch-Synchronisierung/);
    expect(calls('local_create')).toEqual([{ resource: 'kernbohrung', data: { untersuchungsstelle: -1 } }]);
    expect(calls('local_update')).toEqual([{ resource: 'Untersuchungsstelle', id: -1, data: { name: 'x' } }]);
    expect(calls('local_soft_delete')).toEqual([]);
    expect(calls('local_delete')).toEqual([]);
    expect(writes()).toEqual([]);
  });

  it('online: saves all photo references locally without sending an investigation PATCH', async () => {
    commands({ local_update: ({ id, data }) => ({ id, ...data }) });
    fetchMock.mockResolvedValue(json({}));
    expect(await isServerOnline(true)).toBe(true);
    const data = { projekt: 1, bauwerk: 1, untersuchungsstelle: 3, bilder: [30, -2] };
    const saved = await apiConnector.BWD.updateUntersuchung(5, 'kernbohrung', data);
    expect(calls('local_update')).toEqual([{ resource: 'kernbohrung', id: 5, data }]);
    expect(saved.bilder).toEqual([30, -2]);
    expect(writes()).toEqual([]);
    expect(calls('local_mirror')).toEqual([]);
  });
});
