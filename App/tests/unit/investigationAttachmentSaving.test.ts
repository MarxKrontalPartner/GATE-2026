import { beforeEach, describe, expect, it, vi } from 'vitest';
const m = vi.hoisted(() => ({
  native: vi.fn(), online: vi.fn(), pending: vi.fn(), get: vi.fn(), list: vi.fn(),
  save: vi.fn(), update: vi.fn(), mirror: vi.fn(), import: vi.fn(), attach: vi.fn(), fetch: vi.fn(),
}));
vi.mock('@/repositories/localDomainRepository', () => ({
  localMode: m.native, localPendingReason: m.pending, getLocal: m.get, listLocal: m.list,
  saveLocalMedia: m.save, updateLocal: m.update, mirrorLocal: m.mirror, importLocal: m.import,
  attachLocalMedia: m.attach, createLocal: vi.fn(), deleteLocal: vi.fn(), localMediaBlobUrl: vi.fn(),
}));
vi.mock('@/services/connectivity', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/services/connectivity')>(),
  isServerOnline: m.online, markServerUnreachable: vi.fn(),
}));
vi.mock('@/router/index', () => ({ default: {} }));
vi.mock('@/store/BauwerkStore', () => ({ useBauwerkStore: vi.fn() }));
vi.mock('@/config/apiBase', () => ({ API_BASE_URL: 'http://localhost:8000/api' }));
import { apiConnector } from '@/utils/ApiConnector';
const pdf = new Blob(['%PDF-1.4 test'], {type: 'application/pdf'});
const jpg = new Blob(['test image'], {type: 'image/jpeg'});
let parent: Record<string, any>;
beforeEach(() => {
  vi.resetAllMocks(); vi.stubGlobal('window', {fetch: m.fetch});
  parent = {id: 9, bauwerk: 1, projekt: 2, untersuchungsstelle: 3, bilder: [], pruefberichte: [], titelBild: null};
  m.native.mockReturnValue(true); m.online.mockResolvedValue(false); m.pending.mockResolvedValue(null);
  m.get.mockImplementation(async (resource) => resource === 'Media' ? {id: 28, datei:'local-media/report.pdf'} : {...parent});
  m.list.mockResolvedValue([]);
  m.save.mockImplementation(async (meta) => {parent[meta.attachment_field] = [...parent[meta.attachment_field], -1]; return {id: -1};});
  m.update.mockImplementation(async (_resource, _id, patch) => {parent = {...parent, ...patch}; return parent;});
  m.mirror.mockImplementation(async (resource, records) => {if (resource !== 'Media') parent = {...records[0]}; return {written: 1, skipped: []};});
});
describe('Diagnostic attachment saving', () => {
  it('stores an offline report and its link through one local media command', async () => {
    const result = await apiConnector.saveInvestigationAttachment('chloridanalyse', 9, 'pruefberichte', {name:'Report', datei:pdf, type:'pdf'});
    expect(result.investigation.pruefberichte).toEqual([-1]);
    expect(m.save).toHaveBeenCalledWith(expect.objectContaining({attachment_field:'pruefberichte', model_pk:9, media_type:'document', file_format:'pdf', bauwerk:1}), pdf);
    expect(m.fetch).not.toHaveBeenCalled(); expect(m.update).not.toHaveBeenCalled();
  });
  it.each(['kernbohrung','chloridanalyse'])('stores an offline photo for %s', async type => {
    const result = await apiConnector.saveInvestigationAttachment(type, 9, 'bilder', {name:'Photo',datei:jpg});
    expect(result.investigation.bilder).toEqual([-1]); expect(m.fetch).not.toHaveBeenCalled();
  });
  it('keeps new attachments local for an offline-created parent after reconnect', async () => {
    parent.id = -9; m.online.mockResolvedValue(true);
    await apiConnector.saveInvestigationAttachment('chloridanalyse', -9, 'pruefberichte', {name:'Report',datei:pdf});
    expect(m.save).toHaveBeenCalled(); expect(m.fetch).not.toHaveBeenCalled();
  });
  it('keeps attachments local for a pending positive-ID parent after reconnect', async () => {
    m.online.mockResolvedValue(true); m.pending.mockResolvedValue('changes');
    await apiConnector.saveInvestigationAttachment('kernbohrung', 9, 'bilder', {name:'Photo',datei:jpg});
    expect(m.save).toHaveBeenCalled(); expect(m.fetch).not.toHaveBeenCalled();
  });
  it.each(['kernbohrung','chloridanalyse'])('never uploads a photo for %s directly to Django even online', async type => {
    m.online.mockResolvedValue(true);
    const result = await apiConnector.saveInvestigationAttachment(type,9,'bilder',{name:'Photo',datei:jpg});
    expect(result.investigation.bilder).toEqual([-1]); expect(m.save).toHaveBeenCalled();
    expect(m.fetch).not.toHaveBeenCalled(); expect(m.online).not.toHaveBeenCalled(); expect(m.attach).not.toHaveBeenCalled();
  });
  it('stores a report locally even with an online positive-ID parent', async () => {
    m.online.mockResolvedValue(true);
    const result = await apiConnector.saveInvestigationAttachment('chloridanalyse',9,'pruefberichte',{name:'Report',datei:pdf});
    expect(result.investigation.pruefberichte).toEqual([-1]); expect(m.fetch).not.toHaveBeenCalled(); expect(m.online).not.toHaveBeenCalled();
  });
  it('does not fall back to Django after a local media failure', async () => {
    m.online.mockResolvedValue(true); m.save.mockRejectedValue(new Error('disk full'));
    await expect(apiConnector.saveInvestigationAttachment('chloridanalyse',9,'pruefberichte',{name:'Report',datei:pdf})).rejects.toThrow('disk full');
    expect(m.fetch).not.toHaveBeenCalled();
  });
  it('blocks browser writes and direct unscoped upload for target forms', async () => {
    m.native.mockReturnValue(false);
    await expect(apiConnector.saveInvestigationAttachment('chloridanalyse',9,'pruefberichte',{name:'Report',datei:pdf})).rejects.toThrow('Tauri-App');
    await expect(apiConnector.uploadMedia('bwd',{model_name:'chloridanalyse',datei:pdf})).rejects.toThrow('lokale Dateiverknüpfung');
    expect(m.fetch).not.toHaveBeenCalled();
  });
  it('edits positive-ID image metadata locally while online', async () => {
    m.online.mockResolvedValue(true); parent.bilder = [28];
    await apiConnector.saveInvestigationImageDetails('kernbohrung',9,28,{name:'Edited',local_id:1});
    expect(m.update).toHaveBeenCalledWith('Media',28,{name:'Edited',local_id:1}); expect(m.fetch).not.toHaveBeenCalled();
  });
  it('persists unlink and title-image changes locally', async () => {
    parent.bilder = [-1, 28]; parent.titelBild = -1;
    const saved = await apiConnector.saveInvestigationMediaLinks('kernbohrung',9,{bilder:[28],titelBild:null});
    expect(saved.bilder).toEqual([28]); expect(saved.titelBild).toBeNull(); expect(m.fetch).not.toHaveBeenCalled();
  });
  it('never sends a negative media ID to Django when editing image metadata', async () => {
    m.online.mockResolvedValue(true); parent.bilder = [-1];
    await apiConnector.saveInvestigationImageDetails('kernbohrung',9,-1,{name:'Edited',local_id:0});
    expect(m.update).toHaveBeenCalledWith('Media',-1,{name:'Edited',local_id:0}); expect(m.fetch).not.toHaveBeenCalled();
  });
  it('rejects invalid local file data before either database is written', async () => {
    await expect(apiConnector.saveInvestigationAttachment('chloridanalyse',9,'pruefberichte',{name:'Empty',datei:new Blob([])})).rejects.toThrow();
    expect(m.save).not.toHaveBeenCalled(); expect(m.fetch).not.toHaveBeenCalled();
  });
});
