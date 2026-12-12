import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { IBauwerk, IProjekt } from '@/types/apiInterfaces';

const mocks = vi.hoisted(() => ({
  createOnServer: vi.fn(),
  getServer: vi.fn(), updateServer: vi.fn(), pending: vi.fn(),
  localMode: vi.fn(),
  listLocal: vi.fn(),
  mirrorLocal: vi.fn(),
  recordBaseline: vi.fn(),
}));
vi.mock('@/utils/ApiConnector', () => ({ apiConnector: { createBauwerkOnServer: mocks.createOnServer, getServerBauwerk: mocks.getServer, updateBauwerkOnServer: mocks.updateServer } }));
vi.mock('@/repositories/localDomainRepository', () => ({ localMode: mocks.localMode, listLocal: mocks.listLocal, mirrorLocal: mocks.mirrorLocal, localPendingReason: mocks.pending }));
vi.mock('@/repositories/dashboardRepository', () => ({ recordDownloadedBauwerke: mocks.recordBaseline }));

import { createBauwerkOnline, editBauwerkOnline, loadBauwerkForEdit } from '@/services/bauwerkOnlineSaving';
import { isOfflineEditable } from '@/services/connectivity';

const project: IProjekt = { id: 8, name: 'Test', projektnummer: '1', bezeichnung: '1 Test', start: null, ende: null };
const input = { bezeichnung: 'Brücke', projekt: [8] };
const record: IBauwerk = { id: 42, ...input, archived: false, bauwerksnummer: '', bauwerkstyp: '', bauweise: '', beschreibung: '', bemerkung: '', strasse: '' };

beforeEach(() => {
  vi.resetAllMocks();
  mocks.localMode.mockReturnValue(true);
  mocks.listLocal.mockResolvedValue([]);
  mocks.createOnServer.mockResolvedValue(record);
  mocks.getServer.mockResolvedValue(record);
  mocks.pending.mockResolvedValue(null);
  mocks.mirrorLocal.mockResolvedValue({ written: 1, skipped: [] });
  mocks.recordBaseline.mockResolvedValue(1);
});

describe('Bauwerk server-first creation', () => {
  it('creates on Django before mirroring project dependencies and building, then records baseline', async () => {
    expect(await createBauwerkOnline(input, [project])).toEqual({ record, localWarning: null });
    expect(mocks.createOnServer).toHaveBeenCalledWith(input);
    expect(mocks.mirrorLocal).toHaveBeenNthCalledWith(1, 'Projekt', [project], true);
    expect(mocks.mirrorLocal).toHaveBeenNthCalledWith(2, 'Bauwerk', [record], true);
    expect(mocks.recordBaseline).toHaveBeenCalledWith([record]);
    expect(mocks.createOnServer.mock.invocationCallOrder[0]).toBeLessThan(mocks.mirrorLocal.mock.invocationCallOrder[0]);
    expect(mocks.mirrorLocal.mock.invocationCallOrder[1]).toBeLessThan(mocks.recordBaseline.mock.invocationCallOrder[0]);
  });
  it.each(['offline', '401 Unauthorized', '400 Bad Request'])('does not mirror on rejected POST (%s)', async (message) => {
    mocks.createOnServer.mockRejectedValue(new Error(message));
    await expect(createBauwerkOnline(input, [project])).rejects.toThrow(message);
    expect(mocks.mirrorLocal).not.toHaveBeenCalled();
    expect(mocks.recordBaseline).not.toHaveBeenCalled();
  });
  it('reports server success with a warning if local storage fails', async () => {
    mocks.mirrorLocal.mockRejectedValue(new Error('SQLite unavailable'));
    const result = await createBauwerkOnline(input, [project]);
    expect(result.record.id).toBe(42);
    expect(result.localWarning).toContain('Auf dem Server gespeichert');
    expect(mocks.createOnServer).toHaveBeenCalledTimes(1);
    expect(mocks.recordBaseline).not.toHaveBeenCalled();
  });
  it('does not claim full local success if project links fail baseline validation', async () => {
    mocks.recordBaseline.mockResolvedValue(0);
    expect((await createBauwerkOnline(input, [project])).localWarning).not.toBeNull();
  });
  it('supports a Bauwerk without project associations', async () => {
    const standalone = { ...record, projekt: [] };
    mocks.createOnServer.mockResolvedValue(standalone);
    expect((await createBauwerkOnline({ ...input, projekt: [] }, [])).localWarning).toBeNull();
    expect(mocks.mirrorLocal).toHaveBeenCalledTimes(1);
    expect(mocks.mirrorLocal).toHaveBeenCalledWith('Bauwerk', [standalone], true);
  });
  it('does not overwrite a pre-existing local Bauwerk using the newly assigned server ID', async () => {
    mocks.listLocal.mockResolvedValue([{ ...record, bezeichnung: 'Legacy local building' }]);
    const result = await createBauwerkOnline(input, [project]);
    expect(result.localWarning).toContain('bereits belegt');
    expect(mocks.mirrorLocal).not.toHaveBeenCalled();
  });
  it('does not invoke local persistence in browser mode', async () => {
    mocks.localMode.mockReturnValue(false);
    expect(await createBauwerkOnline(input, [project])).toEqual({ record, localWarning: null });
    expect(mocks.mirrorLocal).not.toHaveBeenCalled();
  });
  it('keeps Bauwerk excluded from offline writes', () => {
    expect(isOfflineEditable('Bauwerk')).toBe(false);
    expect(isOfflineEditable('Kernbohrung')).toBe(true);
    expect(isOfflineEditable('Chloridanalyse')).toBe(true);
  });
});

it('edits scalar building data server-first without changing project membership', async () => {
  const edited = { ...record, bemerkung: 'Online edit' };
  mocks.updateServer.mockResolvedValue(edited);
  expect(await loadBauwerkForEdit(record)).toEqual(record);
  expect(await editBauwerkOnline(record, edited)).toEqual({ record: edited, localWarning: null });
  const payload = mocks.updateServer.mock.calls[0][1];
  expect(payload).not.toHaveProperty('projekt');
  expect(payload.bemerkung).toBe('Online edit');
  expect(mocks.mirrorLocal).toHaveBeenCalledWith('Bauwerk', [edited], false, false);
});
it('blocks editing a building when its server snapshot differs', async () => {
  mocks.getServer.mockResolvedValue({ ...record, bemerkung: 'Server edit' });
  await expect(editBauwerkOnline(record, record)).rejects.toThrow('zwischenzeitlich');
  expect(mocks.updateServer).not.toHaveBeenCalled();
});
