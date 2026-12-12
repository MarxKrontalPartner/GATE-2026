/** Local-first scope for the tablet prototype. Shared diagnostic children follow
 * this policy even when referenced by other investigation types. Reference
 * catalogues are deliberately excluded. Synchronization has its own transport. */
const LOCAL_FIRST = new Set(['untersuchungsstelle', 'kernbohrung', 'chloridanalyse', 'bohrkern', 'probe']);
export function isLocalFirstDiagnostic(resource: string): boolean {
  return LOCAL_FIRST.has(resource.trim().toLowerCase());
}
export function requireDiagnosticLocalRuntime(native: boolean): void {
  if (!native) throw new Error('Diagnosedaten können nur in der Tauri-App lokal gespeichert werden. Die Übertragung erfolgt durch Synchronisierung.');
}
export const LOCAL_FIRST_DELETE_MESSAGE = 'Das Löschen von Diagnosedatensätzen ist bis zur Integration der Lösch-Synchronisierung nicht verfügbar.';
