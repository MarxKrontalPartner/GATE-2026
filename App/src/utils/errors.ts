export class MisconfigurationError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "MisconfigurationError";
  }
}

export function getErrorMessage(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message
    : typeof error === "string" && error.trim() ? error : fallback;
}

/** Django already committed. Do not retry POST or open an unverified local ID. */
export class ServerSavedLocalMirrorError extends Error {
  constructor(public readonly resource: string, public readonly id: unknown, cause: unknown) {
    super(`${resource} wurde auf dem Server gespeichert (ID ${String(id)}), aber die lokale Kopie ist nicht vollständig. Bitte Serverdaten erneut herunterladen; nicht erneut anlegen. (${String(cause)})`);
    this.name = 'ServerSavedLocalMirrorError';
  }
}
