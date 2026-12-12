import { describe, expect, it } from 'vitest';
import { shouldSaveDiagnosticLocally } from '@/utils/kernbohrungSaveRouting';

describe('Legacy routing outside local-first prototype', () => {
  it('uses the server when reachable for a server record', () => {
    expect(shouldSaveDiagnosticLocally(true, true, true, 5)).toBe(false);
  });
  it('uses local SQLite when offline or the record has a temporary ID', () => {
    expect(shouldSaveDiagnosticLocally(true, true, false, 5)).toBe(true);
    expect(shouldSaveDiagnosticLocally(true, true, true, -5)).toBe(true);
  });
  it('does not silently write unsupported resources offline', () => {
    expect(shouldSaveDiagnosticLocally(true, false, false, 5)).toBe(false);
  });
  it('keeps browser mode on the normal Django API', () => {
    expect(shouldSaveDiagnosticLocally(false, true, false)).toBe(false);
  });
});
