/** Attachment-only diagnostics. Never print file content, names or auth tokens. */
export const MEDIA_UPLOAD_BUILD = 'media-upload-debug-2026-12-11';

export async function mediaStage<T>(stage: string, operation: () => Promise<T>): Promise<T> {
  const started = Date.now();
  console.info(`[GATE media] ${stage}: start`);
  try {
    const result = await operation();
    console.info(`[GATE media] ${stage}: done (${Date.now() - started} ms)`);
    return result;
  } catch (error) {
    console.error(`[GATE media] ${stage}: failed`, error);
    throw error;
  }
}

/** A bounded HTTP operation. Never retry a write when its outcome is uncertain. */
export async function mediaRequest<T>(operation: (signal: AbortSignal) => Promise<T>, stage: string,
  timeoutMs = 60_000): Promise<T> {
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      operation(controller.signal),
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => {
          reject(new Error(`${stage}: Zeitlimit überschritten. Der Speicherstatus ist unbekannt. Bitte Datenbank prüfen und nicht erneut hochladen.`));
          controller.abort();
        }, timeoutMs);
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}
