/** Legacy routing for methods outside the local-first prototype.
 * Pending positive-ID edits are checked separately by the connector. */
export function shouldSaveDiagnosticLocally(
  nativeTauri: boolean, offlineEditable: boolean, serverReachable: boolean, id?: number,
): boolean {
  return nativeTauri && offlineEditable && (!serverReachable || (id !== undefined && id < 0));
}
