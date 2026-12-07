import { describe, expect, it } from 'vitest';
import { shouldSaveKernbohrungLocally } from '@/utils/kernbohrungSaveRouting';

describe('Kernbohrung measurement persistence routing', () => {
  it('uses local SQLite for measurements even while the server is reachable', () => {
    expect(shouldSaveKernbohrungLocally(true, false)).toBe(true);
  });

  it('does not silently write non-synchronizable Bearbeiter changes offline', () => {
    expect(shouldSaveKernbohrungLocally(true, true)).toBe(false);
  });

  it('keeps browser mode on the normal Django API', () => {
    expect(shouldSaveKernbohrungLocally(false, false)).toBe(false);
    expect(shouldSaveKernbohrungLocally(false, true)).toBe(false);
  });
});
