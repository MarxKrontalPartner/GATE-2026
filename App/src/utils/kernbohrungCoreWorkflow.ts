/** Persisted negative and positive IDs are valid for local Bohrkern creation.
 */
export type CoreCreationState = 'missing-investigation' | 'ready';

export function coreCreationState(id: unknown): CoreCreationState {
  if (id === null || id === undefined || id === '') return 'missing-investigation';
  const value = Number(id);
  if (!Number.isSafeInteger(value) || value === 0) return 'missing-investigation';
  return 'ready';
}
