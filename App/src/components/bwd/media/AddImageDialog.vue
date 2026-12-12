<template>
  <v-dialog :model-value="modelValue" max-width="800px" :persistent="uploading" @update:model-value="onDialogUpdate">
    <v-card>
      <v-card-title>Bild hinzufügen</v-card-title>
      <v-card-text>
        <v-text-field v-model="newImage.name" label="Name" class="text-card" outlined :disabled="uploading" />
        <v-file-input v-model="newImage.file" label="Bilddatei auswählen" accept="image/*" counter show-size :disabled="uploading || cameraOpen" />

        <template v-if="allowCamera">
          <!-- Android's Wry file chooser handles capture=environment using the native camera. -->
          <input ref="nativeInput" type="file" accept="image/*" capture="environment" hidden @change="onNativeCapture" />
          <v-btn v-if="!cameraOpen" block color="primary" variant="tonal" size="large" :prepend-icon="mdiCamera" :disabled="uploading" @click="openCamera">
            Foto aufnehmen
          </v-btn>
          <div v-if="cameraOpen" class="camera-panel mt-3">
            <video ref="videoElement" class="camera-preview" autoplay playsinline muted aria-label="Kameravorschau" @loadeddata="videoReady = true" @playing="videoReady = true" />
            <v-progress-linear v-if="cameraStarting || !videoReady" indeterminate color="primary" />
            <div class="camera-actions">
              <v-btn variant="tonal" @click="closeCamera">Kamera schließen</v-btn>
              <v-btn color="primary" :prepend-icon="mdiCamera" :disabled="!videoReady || cameraStarting || capturing" :loading="capturing" @click="takePhoto">Aufnehmen</v-btn>
            </div>
          </div>
          <div v-if="previewUrl && !cameraOpen" class="camera-panel mt-3">
            <img :src="previewUrl" class="photo-preview" alt="Vorschau des ausgewählten Bildes" />
            <div class="text-caption mt-2">{{ selectedFile?.name }} – Das Bild wird erst mit „Speichern“ übernommen.</div>
          </div>
          <v-alert v-if="cameraError" type="warning" variant="tonal" density="compact" class="mt-3">{{ cameraError }} Du kannst weiterhin eine Bilddatei auswählen.</v-alert>
          <div class="text-caption text-medium-emphasis mt-2">Fotos werden lokal gespeichert und erst über die Synchronisierung übertragen.</div>
        </template>
        <v-alert v-if="uploading" type="info" variant="tonal" class="mt-2">Bild wird gespeichert. Bitte warten; nicht erneut hinzufügen.</v-alert>
        <v-alert v-if="slowUpload" type="warning" variant="tonal">Speichern dauert länger als erwartet. Status in der Entwicklerkonsole unter [GATE media] prüfen.</v-alert>
        <v-alert v-if="errorMessage" type="error" variant="tonal" density="compact" class="mt-2">{{ errorMessage }}</v-alert>
      </v-card-text>
      <v-card-actions>
        <v-spacer />
        <v-btn color="blue darken-1" variant="text" :disabled="uploading" @click="cancel">Abbrechen</v-btn>
        <v-btn color="primary" variant="flat" :loading="uploading" :disabled="uploading || cameraOpen || !selectedFile" @click="handleUploadImage">
          {{ allowCamera ? 'Speichern' : 'Upload' }}
        </v-btn>
      </v-card-actions>
    </v-card>
  </v-dialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { mdiCamera } from '@mdi/js';
import { cameraErrorMessage, captureVideoFrame, normalizeCameraFile, stopCameraStream, usesNativeCameraPicker } from '@/utils/cameraCapture';

interface UploadData { name: string; media_type: string; datei: File }
const props = defineProps<{
  modelValue: boolean;
  allowCamera?: boolean;
  onUploadImage: (data: UploadData) => Promise<boolean>;
}>();
const emit = defineEmits<{ (e: 'update:modelValue', value: boolean): void }>();
const newImage = ref<{ name: string; file: File[] | File | null }>({ name: '', file: null });
const selectedFile = computed(() => Array.isArray(newImage.value.file) ? newImage.value.file[0] : newImage.value.file ?? undefined);
const uploading = ref(false);
const slowUpload = ref(false);
const errorMessage = ref('');
const cameraError = ref('');
const cameraOpen = ref(false);
const cameraStarting = ref(false);
const capturing = ref(false);
const videoReady = ref(false);
const videoElement = ref<HTMLVideoElement | null>(null);
const nativeInput = ref<HTMLInputElement | null>(null);
const previewUrl = ref('');
let stream: MediaStream | null = null;
let session = 0;
let nativeSession: number | null = null;
let disposed = false;

function releasePreview() {
  if (previewUrl.value) URL.revokeObjectURL(previewUrl.value);
  previewUrl.value = '';
}
watch(selectedFile, file => {
  releasePreview();
  if (file && props.allowCamera && props.modelValue) previewUrl.value = URL.createObjectURL(file);
});

function closeCamera() {
  session++;
  nativeSession = null;
  stopCameraStream(stream);
  stream = null;
  if (videoElement.value) videoElement.value.srcObject = null;
  cameraOpen.value = cameraStarting.value = capturing.value = videoReady.value = false;
}

function resetDialog() {
  closeCamera();
  releasePreview();
  newImage.value = { name: '', file: null };
  errorMessage.value = cameraError.value = '';
  if (nativeInput.value) nativeInput.value.value = '';
}
watch(() => props.modelValue, open => { if (!open) resetDialog(); }, { flush: 'sync' });
watch(() => props.allowCamera, allowed => { if (!allowed) closeCamera(); });
function onVisibilityChange() {
  // Native Android camera intentionally backgrounds the WebView; only stop the live stream.
  if (document.hidden && cameraOpen.value) closeCamera();
}
onMounted(() => document.addEventListener('visibilitychange', onVisibilityChange));
onBeforeUnmount(() => {
  disposed = true;
  resetDialog();
  document.removeEventListener('visibilitychange', onVisibilityChange);
});

function usePhoto(file: File) {
  const photo = normalizeCameraFile(file);
  // Keep the user's custom label, but replace a previous automatic file-name label.
  const old = selectedFile.value;
  if (!newImage.value.name.trim() || newImage.value.name === old?.name) newImage.value.name = photo.name;
  newImage.value.file = photo;
  cameraError.value = errorMessage.value = '';
}

function onNativeCapture(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = '';
  const active = nativeSession === session;
  nativeSession = null;
  // Cancelled native capture does not replace a previously selected image.
  if (!active || !file || !props.modelValue || !props.allowCamera || uploading.value || disposed) return;
  try { usePhoto(file); }
  catch (error) { cameraError.value = cameraErrorMessage(error); }
}

async function openCamera() {
  if (uploading.value || cameraOpen.value || !props.allowCamera || !props.modelValue) return;
  cameraError.value = '';
  if (usesNativeCameraPicker(navigator.userAgent)) {
    // Keep click synchronous to preserve the user gesture required by mobile WebViews.
    const input = nativeInput.value;
    if (!input) { cameraError.value = 'Kameraauswahl ist nicht verfügbar.'; return; }
    nativeSession = ++session;
    input.value = '';
    try { input.click(); }
    catch (error) { nativeSession = null; cameraError.value = cameraErrorMessage(error); }
    return;
  }
  if (!navigator.mediaDevices?.getUserMedia) {
    cameraError.value = 'Die Kameravorschau wird in dieser Umgebung nicht unterstützt.';
    return;
  }
  const current = ++session;
  cameraOpen.value = cameraStarting.value = true;
  videoReady.value = false;
  try {
    const acquired = await navigator.mediaDevices.getUserMedia({ audio: false, video: { facingMode: { ideal: 'environment' }, width: { ideal: 1920 }, height: { ideal: 1080 } } });
    if (disposed || current !== session || !props.modelValue) { stopCameraStream(acquired); return; }
    stream = acquired;
    await nextTick();
    if (current !== session || !videoElement.value) { stopCameraStream(acquired); return; }
    videoElement.value.srcObject = acquired;
    await videoElement.value.play();
    if (current === session && videoElement.value && videoElement.value.readyState >= 2) videoReady.value = true;
  } catch (error) {
    if (current === session) { closeCamera(); cameraError.value = cameraErrorMessage(error); }
  } finally {
    if (current === session) cameraStarting.value = false;
  }
}

async function takePhoto() {
  if (!videoElement.value || !videoReady.value || capturing.value || uploading.value) return;
  const current = session;
  capturing.value = true;
  try {
    const file = await captureVideoFrame(videoElement.value);
    if (current !== session || disposed || !props.modelValue) return;
    usePhoto(file);
    closeCamera();
  } catch (error) {
    if (current === session) cameraError.value = cameraErrorMessage(error);
  } finally { if (current === session) capturing.value = false; }
}

function onDialogUpdate(value: boolean) { if (!value) cancel(); }
function cancel() {
  if (uploading.value) return;
  resetDialog();
  emit('update:modelValue', false);
}

async function handleUploadImage() {
  if (uploading.value || cameraOpen.value || !props.modelValue) return;
  const file = selectedFile.value;
  if (!file) { errorMessage.value = 'Bitte ein Bild auswählen.'; return; }
  uploading.value = true;
  slowUpload.value = false;
  const timer = setTimeout(() => { slowUpload.value = true; }, 15_000);
  errorMessage.value = '';
  try {
    const data = { name: newImage.value.name.trim() || file.name, media_type: 'image', datei: file };
    console.info('[GATE media] image dialog: submit');
    if (typeof props.onUploadImage !== 'function') throw new Error('Bild-Upload ist nicht mit der Untersuchung verbunden.');
    const success = await props.onUploadImage(data);
    if (disposed) return;
    if (success) {
      resetDialog();
      emit('update:modelValue', false);
    } else errorMessage.value = 'Das Bild konnte nicht gespeichert werden.';
  } catch (error) {
    console.error('[GATE media] image dialog: failed', error);
    if (!disposed) errorMessage.value = error instanceof Error ? error.message : String(error);
  } finally {
    clearTimeout(timer);
    slowUpload.value = uploading.value = false;
  }
}
</script>

<style scoped>
.camera-panel { display: flex; flex-direction: column; gap: 12px; }
.camera-preview, .photo-preview { width: 100%; max-height: 42vh; min-height: 120px; object-fit: contain; background: #171717; border-radius: 8px; }
.camera-actions { display: flex; flex-wrap: wrap; gap: 12px; justify-content: flex-end; }
.camera-actions :deep(.v-btn) { min-height: 44px; }
</style>
