/**
 * In native Tauri mode, measurement edits must be written to the same local
 * SQLite database from which the form reads and verifies the record.
 *
 * Bearbeiter links are not part of the current offline synchronization
 * contract, so changing those links must retain the existing server-backed
 * path until there is explicit reference-data/association synchronization.
 */
export function shouldSaveKernbohrungLocally(
  nativeTauri: boolean,
  bearbeiterChanged: boolean,
): boolean {
  return nativeTauri && !bearbeiterChanged;
}
