import { beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  native: vi.fn(), online: vi.fn(), pending: vi.fn(), create: vi.fn(), update: vi.fn(),
  list: vi.fn(), get: vi.fn(), mirror: vi.fn(), fetch: vi.fn(), unreachable: vi.fn(),
}));
vi.mock('@/repositories/localDomainRepository', () => ({
  localMode: m.native, localPendingReason: m.pending, createLocal: m.create, updateLocal: m.update,
  listLocal: m.list, getLocal: m.get, mirrorLocal: m.mirror,
  deleteLocal: vi.fn(), saveLocalMedia: vi.fn(), localMediaBlobUrl: vi.fn(), importLocal: vi.fn(), attachLocalMedia: vi.fn(),
}));
vi.mock('@/services/connectivity', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/services/connectivity')>(),
  isServerOnline: m.online, markServerUnreachable: m.unreachable,
}));
vi.mock('@/router/index', () => ({ default: {} }));
vi.mock('@/store/BauwerkStore', () => ({ useBauwerkStore: vi.fn() }));
vi.mock('@/config/apiBase', () => ({ API_BASE_URL: 'http://localhost:8000/api' }));
import { apiConnector } from '@/utils/ApiConnector';

const parents = { bauwerk: 1, projekt: 2, untersuchungsstelle: 3 };
const row = { id: 8, ...parents, bemerkung: 'Online', bearbeiter: [] };
const stelle = { id: 3, bauwerk: 1, projekt: 2, name: 'Pfeiler', media: [] };
const response = (data: unknown, status = 200) => new Response(JSON.stringify(data), { status, headers: { 'Content-Type': 'application/json' } });

beforeEach(() => {
  vi.resetAllMocks();
  vi.stubGlobal('window', { fetch: m.fetch });
  m.native.mockReturnValue(true);
  m.online.mockResolvedValue(true);
  m.pending.mockResolvedValue(null);
  m.list.mockResolvedValue([]);
  m.get.mockResolvedValue(row);
  m.mirror.mockResolvedValue({ written: 1, skipped: [] });
  m.create.mockResolvedValue({id:-1});
  m.update.mockResolvedValue(row);
});

describe('Local-first diagnostic saving through the actual API connector', () => {
  it.each([true, false])('creates and edits a Stelle locally (reachable=%s)', async online => {
    m.online.mockResolvedValue(online);
    const data = {bauwerk:1, projekt:2, name:'Pfeiler'};
    await apiConnector.postxResource('bwd', 'Untersuchungsstelle', data);
    await apiConnector.patchxResource('bwd', 'Untersuchungsstelle', {name:'Neu'}, 3);
    expect(m.create).toHaveBeenCalledWith('Untersuchungsstelle', data);
    expect(m.update).toHaveBeenCalledWith('Untersuchungsstelle',3,{name:'Neu'});
    expect(m.fetch).not.toHaveBeenCalled(); expect(m.online).not.toHaveBeenCalled(); expect(m.mirror).not.toHaveBeenCalled();
  });
  it.each(['Kernbohrung','Chloridanalyse'])('always creates and edits %s locally, including positive IDs', async method => {
    for (const reachable of [true,false]) {
      m.online.mockResolvedValue(reachable);
      for (const stelleId of [3,-3]) {
        const payload = {...parents, untersuchungsstelle:stelleId};
        await apiConnector.BWD.createUntersuchung(method,payload);
        expect(m.create).toHaveBeenLastCalledWith(method,payload);
      }
      for (const id of [8,-8]) {
        await apiConnector.BWD.updateUntersuchung(id,method,{bemerkung:'Local'});
        expect(m.update).toHaveBeenLastCalledWith(method,id,{bemerkung:'Local'});
      }
    }
    expect(m.fetch).not.toHaveBeenCalled(); expect(m.online).not.toHaveBeenCalled(); expect(m.mirror).not.toHaveBeenCalled();
  });
  it.each(['Bohrkern','Probe'])('keeps %s and its material assignments local', async resource => {
    const data = {material:[3]};
    const parent = {resource:'Kernbohrung',id:8};
    await apiConnector.postxResource('bwd',resource,data,undefined,parent);
    await apiConnector.patchxResource('bwd',resource,data,8,parent);
    expect(m.create).toHaveBeenCalledWith(resource,data); expect(m.update).toHaveBeenCalledWith(resource,8,data);
    expect(m.fetch).not.toHaveBeenCalled(); expect(m.online).not.toHaveBeenCalled();
  });
  it('keeps pending changes local but protects an unresolved conflict', async () => {
    m.pending.mockResolvedValue('changes');
    await apiConnector.BWD.updateUntersuchung(8,'Kernbohrung',{bemerkung:'Local'});
    expect(m.update).toHaveBeenCalledTimes(1);
    m.pending.mockResolvedValue('conflict');
    await expect(apiConnector.BWD.updateUntersuchung(8,'Kernbohrung',{bemerkung:'Blocked'})).rejects.toThrow('Konflikt');
    expect(m.update).toHaveBeenCalledTimes(1); expect(m.fetch).not.toHaveBeenCalled();
  });
  it('protects conflicting parents and related records', async () => {
    m.pending.mockImplementation(async (resource) => resource === 'Untersuchungsstelle' ? 'conflict' : null);
    await expect(apiConnector.BWD.createUntersuchung('Kernbohrung',parents)).rejects.toThrow('Konflikt');
    expect(m.create).not.toHaveBeenCalled(); expect(m.fetch).not.toHaveBeenCalled();
  });
  it('never retries a failed local save on the server', async () => {
    m.create.mockRejectedValue(new Error('disk full'));
    await expect(apiConnector.BWD.createUntersuchung('Kernbohrung',parents)).rejects.toThrow('disk full');
    expect(m.fetch).not.toHaveBeenCalled();
  });
  it('blocks delete and direct server linking until sync support exists', async () => {
    await expect(apiConnector.deleteUntersuchungsverfahren('Kernbohrung',8)).rejects.toThrow('Lösch-Synchronisierung');
    await expect(apiConnector.deletexResource('bwd','Untersuchungsstelle',3)).rejects.toThrow('Lösch-Synchronisierung');
    await expect(apiConnector.BWD.updateUntersuchung(8,'Kernbohrung',{bohrkern:2},false,true)).rejects.toThrow('Online-Verknüpfung');
    await expect(apiConnector.recoverServerChild('Bohrkern',14)).rejects.toThrow('Synchronisierung');
    expect(m.fetch).not.toHaveBeenCalled(); expect(m.update).not.toHaveBeenCalled();
  });
  it('blocks local-first diagnostic writes in browser preview without a local database', async () => {
    m.native.mockReturnValue(false);
    await expect(apiConnector.BWD.createUntersuchung('Chloridanalyse',parents)).rejects.toThrow('Tauri-App');
    await expect(apiConnector.postxResource('bwd','Untersuchungsstelle',stelle)).rejects.toThrow('Tauri-App');
    expect(m.fetch).not.toHaveBeenCalled();
  });
  it('leaves other diagnostic methods on their legacy route when online', async () => {
    m.fetch.mockResolvedValue(response(row,201));
    await apiConnector.BWD.createUntersuchung('Rueckprallhammer',parents);
    expect(m.fetch).toHaveBeenCalledWith('http://localhost:8000/api/bwd/Untersuchungsverfahren/',expect.objectContaining({method:'POST'}));
  });
  it('rejects offline project, building and material creates', async () => {
    m.online.mockResolvedValue(false);
    for(const resource of ['Projekt','Bauwerk','Material']) await expect(apiConnector.postResource(resource,{})).rejects.toThrow('offline nicht');
    expect(m.create).not.toHaveBeenCalled(); expect(m.fetch).not.toHaveBeenCalled();
  });
});

it('mirrors online material creation before returning', async () => {
  const material = { id: 11, name: 'Beton', beschreibung: '' };
  m.fetch.mockResolvedValue(response(material, 201)); m.get.mockResolvedValue(material);
  await apiConnector.postxResource('bwd', 'Material', { name: 'Beton' });
  expect(m.mirror).toHaveBeenCalledWith('Material', [material], false, true, true);
});


it('recovers an existing server material without POST', async () => {
  const row = { id: 3, name: 'Neu', beschreibung: '' };
  m.fetch.mockResolvedValue(response(row)); m.get.mockResolvedValue(row);
  await expect(apiConnector.recoverServerChild('Material', 3)).resolves.toEqual(row);
  expect(m.fetch).toHaveBeenCalledWith('http://localhost:8000/api/bwd/Material/3/', expect.objectContaining({cache: 'no-store'}));
  expect(m.mirror).toHaveBeenCalledWith('Material', [row], false, true, true);
  expect(m.fetch).toHaveBeenCalledTimes(1);
});
it('filters a conflicting local ID out of the server material catalogue', async () => {
  const good = { id: 1, name: 'Beton', beschreibung: '' };
  const bad = { id: 3, name: 'Neu', beschreibung: '' };
  m.fetch.mockResolvedValue(response([good, bad])); m.get.mockResolvedValue(good);
  m.mirror.mockResolvedValueOnce({ written: 1, skipped: [] }).mockRejectedValueOnce(new Error('Lokale ID bereits belegt'));
  const skipped = vi.fn();
  expect(await apiConnector.refreshMaterialCatalogue(skipped)).toEqual([good]);
  expect(skipped).toHaveBeenCalledWith([3]);
  expect(m.mirror).toHaveBeenNthCalledWith(2, 'Material', [bad], false, true);
});
