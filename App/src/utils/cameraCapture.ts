// No network calls. Both capture modes produce the same File as the gallery picker.
export function usesNativeCameraPicker(userAgent: string): boolean {
  return /Android|iPhone|iPad|iPod/i.test(userAgent);
}

export function stopCameraStream(stream: Pick<MediaStream, 'getTracks'> | null): void {
  stream?.getTracks().forEach(track => track.stop());
}

export function cameraFileName(now = new Date()): string {
  return `Foto-${now.toISOString().replace(/[:.]/g, '-')}.jpg`;
}

const extensions: Record<string, string> = {
  jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', webp: 'image/webp',
  heic: 'image/heic', heif: 'image/heif', gif: 'image/gif', bmp: 'image/bmp',
  tif: 'image/tiff', tiff: 'image/tiff',
};

// Do not recompress the tablet's original photo; only fill in a missing MIME type.
export function normalizeCameraFile(file: File): File {
  if (!file.size) throw new Error('Das aufgenommene Bild ist leer.');
  if (file.size > 96 * 1024 * 1024) throw new Error('Das Foto überschreitet das lokale Limit von 96 MB.');
  if (file.type.startsWith('image/')) return file;
  const mime = extensions[file.name.split('.').pop()?.toLowerCase() ?? ''];
  if ((!file.type || file.type === 'application/octet-stream') && mime) {
    return new File([file], file.name, { type: mime, lastModified: file.lastModified });
  }
  throw new Error('Die Kamera hat keine unterstützte Bilddatei zurückgegeben.');
}

export function cameraErrorMessage(error: unknown): string {
  const name = error && typeof error === 'object' && 'name' in error ? String(error.name) : '';
  if (name === 'NotAllowedError' || name === 'SecurityError') return 'Kamerazugriff nicht erlaubt. Bitte die Kameraberechtigung in den Systemeinstellungen prüfen.';
  if (name === 'NotFoundError' || name === 'DevicesNotFoundError') return 'Keine Kamera gefunden.';
  if (name === 'NotReadableError' || name === 'AbortError') return 'Die Kamera ist nicht verfügbar oder wird bereits verwendet.';
  return error instanceof Error ? error.message : 'Die Kamera konnte nicht geöffnet werden.';
}

export async function captureVideoFrame(video: HTMLVideoElement, canvas = document.createElement('canvas')): Promise<File> {
  if (!video.videoWidth || !video.videoHeight || video.readyState < 2) throw new Error('Das Kamerabild ist noch nicht bereit.');
  canvas.width = video.videoWidth;
  canvas.height = video.videoHeight;
  const context = canvas.getContext('2d');
  if (!context) throw new Error('Das Kamerabild konnte nicht verarbeitet werden.');
  context.drawImage(video, 0, 0, canvas.width, canvas.height);
  const blob = await new Promise<Blob>((resolve, reject) => {
    canvas.toBlob(result => result ? resolve(result) : reject(new Error('Das Foto konnte nicht erstellt werden.')), 'image/jpeg', 0.95);
  });
  if (blob.type !== 'image/jpeg') throw new Error('Das Foto konnte nicht als JPEG erstellt werden.');
  return normalizeCameraFile(new File([blob], cameraFileName(), { type: blob.type }));
}
