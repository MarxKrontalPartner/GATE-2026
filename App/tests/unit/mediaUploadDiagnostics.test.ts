import { afterEach, describe, expect, it, vi } from 'vitest';
import { mediaRequest } from '@/utils/mediaUploadDiagnostics';

describe('Attachment request deadline', () => {
  afterEach(() => vi.useRealTimers());
  it('resolves a successful request', async () => {
    await expect(mediaRequest(async () => 28, 'test')).resolves.toBe(28);
  });
  it('aborts a stalled request and does not retry the write', async () => {
    vi.useFakeTimers();
    let signal: AbortSignal | undefined;
    const request = vi.fn((s: AbortSignal) => { signal = s; return new Promise<never>(() => {}); });
    const result = mediaRequest(request, 'Datei-Upload', 100);
    const rejection = expect(result).rejects.toThrow('Speicherstatus ist unbekannt');
    await vi.advanceTimersByTimeAsync(100);
    await rejection;
    expect(signal?.aborted).toBe(true);
    expect(request).toHaveBeenCalledTimes(1);
  });
  it('propagates a real validation failure', async () => {
    await expect(mediaRequest(async () => { throw new Error('HTTP 400'); }, 'test')).rejects.toThrow('HTTP 400');
  });
});
