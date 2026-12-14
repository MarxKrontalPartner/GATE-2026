<template>
  <div class="gate-page-shell gate-kernbohrung-page gate-form">
    <GateActionButton intent="quiet" :prepend-icon="mdiArrowLeft" @click="goBack">Zur Untersuchungsstelle</GateActionButton>
    <GatePageHeader title="Kernbohrung" :subtitle="`Vor-Ort-Untersuchung · ID ${currentUntersuchung.id || ''} · lokal gespeichert`">
      <template #actions>
        <v-chip v-if="conflictFields.length" color="error" variant="tonal" size="large">{{ conflictFields.length === 1 ? '1 offener Konflikt' : `${conflictFields.length} offene Konflikte` }}</v-chip>
        <GateActionButton v-if="!editing" :disabled="conflictBlocked || refreshingConflict" intent="primary" :prepend-icon="mdiPencil" @click="startEditing">Bearbeiten</GateActionButton>
        <template v-else>
          <GateActionButton intent="quiet" :disabled="saving" @click="cancelEditing">Abbrechen</GateActionButton>
          <GateActionButton intent="primary" :prepend-icon="mdiContentSaveAll" :loading="saving" :disabled="saving || conflictBlocked || refreshingConflict" @click="saveChanges">Speichern</GateActionButton>
        </template>
      </template>
    </GatePageHeader>

    <div class="gate-kernbohrung-page__summary" aria-label="Kernbohrung Übersicht">
      <GateStatusChip :status="draft.abgeschlossen ? 'completed' : 'in-progress'" />
      <v-chip variant="outlined" size="large">Untersuchungsstelle {{ currentUntersuchung.untersuchungsstelle || '–' }}</v-chip>
      <v-chip variant="outlined" size="large">{{ draft.schichtaufbau.length }} Schichten</v-chip>
    </div>
    <v-alert v-if="error" type="error" variant="tonal" class="mb-4">{{ error }}</v-alert>
    <v-alert v-if="success" type="success" variant="tonal" class="mb-4">{{ success }}</v-alert>
    <v-alert v-if="editing" type="info" variant="tonal" class="mb-4">
      Bearbeitungsmodus: Messwerte eingeben und anschließend „Speichern“ wählen.
      Mit „Abbrechen“ verwerfen Sie noch nicht gespeicherte Formulareingaben.
    </v-alert>

    <v-alert v-if="conflictFields.length" type="warning" variant="tonal" class="mb-4">{{ conflictFields.length === 1 ? '1 offener Konflikt' : `${conflictFields.length} offene Konflikte` }}. Bitte wählen Sie für jedes Feld den gewünschten Wert.</v-alert>
    <div class="conflict-layout">
          <SyncConflictNotice
  comparison
  form-title="Kernbohrung"
  table="bauwerksdiagnostik_kernbohrung"
  :record-id="currentUntersuchung.id"
  :version="currentUntersuchung"
  :disabled="editing || saving || creatingCore || refreshingConflict"
  @field-status="conflictStatus = $event"
  @state="onConflictState"
  @resolved="refreshResolvedRecord"
/>
    <div v-show="!conflictFields.length || editing" class="gate-kernbohrung-page__sections">
      <div :class="{ 'conflict-section--marked': conflictFields.some(f => ['datum', 'zeit', 'bemerkung', 'lufttemperatur', 'luftfeuchte', 'abgeschlossen', 'projekt', 'bauwerk', 'untersuchungsstelle'].includes(f)) }">
<InvestigationBasicsFields :conflict-status="conflictStatus" :draft="draft" :editing="editing" :people="people"
        :allow-personnel-edit="canEditPersonnel" :people-loading="loadingPeople"
        :people-warning="peopleWarning" show-people-refresh @refresh-people="refreshPeople" />
</div>
      <div :class="{ 'conflict-section--marked': conflictFields.some(f => ['durchmesser', 'bohrlaenge', 'neigungswinkel', 'kuehlung', 'verschlussmaterial', 'bewehrungAngeschnitten', 'kernVollstaendig'].includes(f)) }">
<KernbohrungDrillFields :conflict-status="conflictStatus" :draft="draft" :editing="editing" />
</div>
      <div :class="{ 'conflict-section--marked': conflictFields.some(f => ['schichtaufbau'].includes(f)) }">
<KernbohrungLayers :conflict-status="conflictStatus" :draft="draft" :editing="editing" />
</div>
      <div :class="conflictStatus?.bohrkern ? (conflictStatus.bohrkern.resolved ? 'conflict-field--resolved' : 'conflict-field--open') : undefined"><div v-if="conflictStatus?.bohrkern" class="conflict-field-caption" role="status">Konflikt {{ conflictStatus.bohrkern.number }} · {{ conflictStatus.bohrkern.resolved ? 'Gelöst' : 'Offen' }}</div>
      <GateFormSection title="Bohrkern" description="Zuordnung, Probenanzahl und Material des gewonnenen Kerns" :icon="mdiClipboardTextOutline">
        <v-progress-linear v-if="loadingCore" color="primary" indeterminate aria-label="Bohrkern wird geladen" />
        <v-alert v-if="coreError" type="error" variant="tonal" class="gate-kernbohrung-page__core-feedback" role="alert">
          {{ coreError }}
        </v-alert>
        <v-alert v-if="coreSuccess" type="success" variant="tonal" class="gate-kernbohrung-page__core-feedback" role="status">
          {{ coreSuccess }}
        </v-alert>
        <template v-if="core">
          <div class="gate-kernbohrung-page__core-id">Bohrkern · ID {{ core.id }}</div>
          <v-row>
            <v-col cols="12" sm="6"><v-text-field v-model="core.name" label="Bezeichnung" variant="outlined" :readonly="!editing" /></v-col>
            <v-col cols="12" sm="6"><NumberField :model-value="core.anzahlProben" @update:model-value="core.anzahlProben = $event ?? null" label="Anzahl Proben" integer min="0" variant="outlined" :readonly="!editing" /></v-col>
            <v-col cols="12"><MaterialsSelect v-model="core.material" :enabled="editing" variant="outlined" /></v-col>
          </v-row>
        </template>
        <template v-else-if="!loadingCore">
          <v-alert v-if="coreCreationStatus === 'needs-sync'" type="warning" variant="tonal" class="mb-3">
            Diese Kernbohrung ist lokal gespeichert (temporäre ID {{ currentUntersuchung.id }}), aber noch nicht mit dem Server synchronisiert.
            Speichern Sie zuerst Ihre Messwerte. Synchronisieren Sie dann die Kernbohrung, und öffnen Sie sie erneut,
            bevor Sie den Bohrkern anlegen. Die folgende Aktion synchronisiert alle ausstehenden Kernbohrungen auf diesem Gerät.
            <div class="mt-3">
              <GateActionButton intent="secondary" :loading="syncingCoreParent" :disabled="editing || syncingCoreParent || parentSynced"
                @click="syncParentInvestigation">Kernbohrungen synchronisieren</GateActionButton>
              <GateActionButton v-if="parentSynced" intent="quiet" @click="goBack">Zur Untersuchungsstelle</GateActionButton>
            </div>
          </v-alert>
          <div class="mb-3">Noch kein Bohrkern zugeordnet.
            <span v-if="!editing">Wählen Sie „Bearbeiten“, um einen Bohrkern anzulegen.</span>
          </div>
          <template v-if="editing && coreCreationStatus !== 'needs-sync'">
            <v-row align="center">
              <v-col cols="12" sm="7">
                <NumberField v-if="recoveryMode" v-model="recoveryCoreId" label="Bereits vorhandene Bohrkern-ID" integer min="1"
                  variant="outlined" hide-details="auto" hint="Nur verwenden, wenn bereits ein nicht verknüpfter Bohrkern existiert, z. B. ID 11." persistent-hint />
                <v-text-field v-else v-model="newCoreName" label="Bohrkern-Bezeichnung" variant="outlined" hide-details="auto" />
              </v-col>
              <v-col cols="12" sm="5">
                <GateActionButton intent="secondary" :prepend-icon="mdiPlus" :loading="creatingCore"
                  :disabled="saving || creatingCore || (!pendingCore && !(recoveryMode ? Number.isSafeInteger(Number(recoveryCoreId)) && Number(recoveryCoreId) > 0 : newCoreName.trim()))"
                  @click="createCore">{{ pendingCore || recoveryMode ? 'Bohrkern verknüpfen' : 'Bohrkern anlegen' }}</GateActionButton>
              </v-col>
            </v-row>
            <p class="text-medium-emphasis mt-1">Der Bohrkern wird auf dem Server angelegt, mit der Kernbohrung verknüpft und in die App-Datenbank übernommen. Dafür ist eine Serververbindung nötig.</p>
          </template>
        </template>
      </GateFormSection>
      </div>
      <GateFormSection title="Bilder" description="Fotos der Kernbohrung hinzufügen und lokal speichern – auch ohne Serververbindung" :icon="mdiImage">
        <UntersuchungsImageCard :images="Array.isArray(currentUntersuchung.bilder) ? currentUntersuchung.bilder : []"
          :enabled="editing" />
      </GateFormSection>
    </div>

    </div>

    <div class="gate-kernbohrung-page__footer">
      <v-alert v-if="error" type="error" variant="tonal" class="gate-kernbohrung-page__footer-message" role="alert">{{ error }}</v-alert>
      <GateActionButton v-if="editing" intent="danger" :prepend-icon="mdiDelete" :disabled="saving" @click="deleteDialog = true">Untersuchung löschen</GateActionButton>
      <div class="gate-kernbohrung-page__footer-actions">
        <GateActionButton intent="quiet" :disabled="saving" @click="editing ? cancelEditing() : goBack()">{{ editing ? 'Abbrechen' : 'Zurück' }}</GateActionButton>
        <GateActionButton v-if="editing" intent="primary" :prepend-icon="mdiContentSaveAll" :loading="saving" :disabled="saving || conflictBlocked || refreshingConflict" @click="saveChanges">Änderungen speichern</GateActionButton>
      </div>
    </div>
    <v-dialog v-model="deleteDialog" max-width="540">
      <v-card class="gate-investigation-confirm">
        <v-card-title>Kernbohrung löschen?</v-card-title>
        <v-card-text>Diese lokal gespeicherte Untersuchung wird entfernt. Dies kann nicht rückgängig gemacht werden.</v-card-text>
        <v-card-actions>
          <GateActionButton intent="quiet" @click="deleteDialog = false">Abbrechen</GateActionButton>
          <GateActionButton intent="danger" :loading="deleting" :disabled="deleting" @click="deleteInvestigation">Löschen</GateActionButton>
        </v-card-actions>
      </v-card>
    </v-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { storeToRefs } from 'pinia';
import { mdiArrowLeft, mdiPencil, mdiContentSaveAll, mdiClipboardTextOutline, mdiPlus, mdiDelete, mdiImage } from '@mdi/js';
import { GateActionButton, GatePageHeader, GateStatusChip } from '@/components/common';
import GateFormSection from '@/components/investigations/GateFormSection.vue';
import InvestigationBasicsFields from '@/components/investigations/InvestigationBasicsFields.vue';
import KernbohrungDrillFields from '@/components/investigations/KernbohrungDrillFields.vue';
import KernbohrungLayers from '@/components/investigations/KernbohrungLayers.vue';
import NumberField from '@/components/bwd/NumberField.vue';
import MaterialsSelect from '@/components/bwd/MaterialsSelect.vue';
import SyncConflictNotice from '@/components/bwd/SyncConflictNotice.vue';
import UntersuchungsImageCard from '@/components/bwd/media/UntersuchungsImageCard.vue';
import { useUntersuchungenStore } from '@/store/bwd/UntersuchungsverfahrenStore';
import { apiConnector } from '@/utils/ApiConnector';
import { getLocal, localMode } from '@/repositories/localDomainRepository';
import { isServerOnline, OfflineWriteError } from '@/services/connectivity';
import { loadPersonReferences } from '@/services/personReferenceData';
import { syncResource } from '@/services/syncService';
import { coreCreationState } from '@/utils/kernbohrungCoreWorkflow';
import { getErrorMessage } from '@/utils/errors';
import { kernbohrungPatch, toKernbohrungDraft, validateKernbohrungDraft, kernbohrungPersistenceDifferences } from '@/types/kernbohrung';
import type { KernbohrungDraft } from '@/types/kernbohrung';
import type { IPerson } from '@/types/apiInterfaces';

interface Bohrkern { id: number; name: string; anzahlProben: number | null; material: number[] }
const store = useUntersuchungenStore();
const { currentUntersuchung } = storeToRefs(store);
const route = useRoute();
const router = useRouter();
const draft = ref<KernbohrungDraft>(toKernbohrungDraft({}));
const editing = ref(false);
const conflictStatus = ref<Record<string, { number: number; resolved: boolean }>>({});
const conflictFields = ref<string[]>([]);
const conflictBlocked = ref(false);

const refreshingConflict = ref(false);
function onConflictState(fields: string[], blocked: boolean) {
  conflictFields.value = fields;
  conflictBlocked.value = blocked;

}
async function refreshResolvedRecord(id: number) {
  refreshingConflict.value = true;
  try {
    const fresh = await getLocal<Record<string, unknown>>('Kernbohrung', id);
    if (Number(currentUntersuchung.value.id) !== id) return;
    store.currentUntersuchung = { ...fresh, type: 'kernbohrung' } as typeof store.currentUntersuchung;
    draft.value = toKernbohrungDraft(fresh);
  } catch (cause) {
    error.value = getErrorMessage(cause, 'Bitte Untersuchung erneut öffnen.');
    conflictBlocked.value = true;
  } finally { refreshingConflict.value = false; }
}
const saving = ref(false);
const deleting = ref(false);
const deleteDialog = ref(false);
const loadingCore = ref(false);
const creatingCore = ref(false);
const core = ref<Bohrkern | null>(null);
const coreBackup = ref<Bohrkern | null>(null);
// If the Bohrkern was created but linking failed, retry linking the same ID.
const pendingCore = ref<Bohrkern | null>(null);
const coreError = ref('');
const coreSuccess = ref('');
const newCoreName = ref('');
const recoveryMode = ref(false);
const recoveryCoreId = ref<number | null>(null);
const people = ref<IPerson[]>([]);
const loadingPeople = ref(false);
const peopleWarning = ref('');
const serverAvailableForPersonnel = ref(false);
const syncingCoreParent = ref(false);
const parentSynced = ref(false);
const coreCreationStatus = computed(() => coreCreationState(currentUntersuchung.value?.id));
const canEditPersonnel = computed(() => serverAvailableForPersonnel.value &&
  coreCreationStatus.value === 'ready' && !peopleWarning.value && people.value.length > 0);
async function refreshPeople() {
  loadingPeople.value = true;
  try {
    const result = await loadPersonReferences();
    people.value = result.people;
    peopleWarning.value = result.warning;
    serverAvailableForPersonnel.value = result.serverAvailable;
  } catch (cause) {
    peopleWarning.value = getErrorMessage(cause, 'Bearbeiter konnten nicht geladen werden.');
    serverAvailableForPersonnel.value = false;
  } finally { loadingPeople.value = false; }
}
onMounted(() => { void refreshPeople(); });
const error = ref('');
const success = ref('');
let coreRequest = 0;

watch(() => currentUntersuchung.value, async record => {
  if (!record?.id || editing.value) return;
  editing.value = false;
  draft.value = toKernbohrungDraft(record);
  core.value = null;
  pendingCore.value = null;
  coreError.value = '';
  coreSuccess.value = '';
  parentSynced.value = false;
  const request = ++coreRequest;
  const coreId = Number(record.bohrkern);
  if (!coreId) return;
  loadingCore.value = true;
  try {
    const result = await store.fetchBohrkern(coreId) as Bohrkern;
    if (request === coreRequest) {
      core.value = { id: result.id, name: result.name ?? '',
        anzahlProben: result.anzahlProben ?? null, material: Array.isArray(result.material) ? result.material : [] };
    }
  } catch (cause) {
    if (request === coreRequest) coreError.value = getErrorMessage(cause, 'Bohrkern konnte nicht geladen werden.');
  } finally { if (request === coreRequest) loadingCore.value = false; }
}, { immediate: true });


function startEditing() {
  if (conflictBlocked.value || refreshingConflict.value) return;
  draft.value = toKernbohrungDraft(currentUntersuchung.value);
  coreBackup.value = core.value ? JSON.parse(JSON.stringify(core.value)) as Bohrkern : null;
  error.value = ''; success.value = '';
  coreError.value = '';
  coreSuccess.value = '';
  editing.value = true;
  void refreshPeople();
}
function cancelEditing() {
  draft.value = toKernbohrungDraft(currentUntersuchung.value);
  core.value = coreBackup.value ? JSON.parse(JSON.stringify(coreBackup.value)) as Bohrkern : core.value;
  editing.value = false;
  coreError.value = '';
  coreSuccess.value = '';
}
function goBack() {
  const bauwerkId = Number(route.params.bauwerkId);
  const stelleId = Number(currentUntersuchung.value.untersuchungsstelle);
  if (Number.isSafeInteger(stelleId) && stelleId > 0 && Number.isSafeInteger(bauwerkId) && bauwerkId > 0) {
    void router.push({ name: 'UntersuchungsstelleDetail', params: { bauwerkId: String(bauwerkId), stelleId: String(stelleId) } });
  } else {
    void router.push({ name: 'BauwerkUebersicht', params: { bauwerkId: String(bauwerkId) } });
  }
}
async function saveChanges() {
  if (!editing.value || saving.value || conflictBlocked.value || refreshingConflict.value) return;
  error.value = ''; success.value = '';
  const message = validateKernbohrungDraft(draft.value);
  if (message) { error.value = message; return; }
  if (!Number.isSafeInteger(Number(currentUntersuchung.value.id))) return;
  // Bearbeiter links are NOT in the field-level sync contract. Never save a
  // changed link offline, where it could appear saved but never upload.
  const oldBearbeiter = toKernbohrungDraft(currentUntersuchung.value).bearbeiter;
  const changedBearbeiter = JSON.stringify([...draft.value.bearbeiter].sort()) !==
    JSON.stringify([...oldBearbeiter].sort());
  if (changedBearbeiter && localMode() &&
      (Number(currentUntersuchung.value.id) < 0 || !(await isServerOnline(true)))) {
    error.value = 'Bearbeiter-Zuordnungen benötigen eine synchronisierte Kernbohrung und eine Serververbindung.';
    return;
  }
  if (core.value && (core.value.anzahlProben !== null && (!Number.isInteger(Number(core.value.anzahlProben)) || Number(core.value.anzahlProben) < 0))) {
    error.value = 'Die Anzahl der Proben muss eine nicht negative ganze Zahl sein.'; return;
  }
  saving.value = true;
  try {
    // The Bohrkern is only saved when it changed (it is not synced: changing it
    // needs a server connection; the Kernbohrung itself can be saved offline).
    if (core.value && JSON.stringify(core.value) !== JSON.stringify(coreBackup.value)) {
      await apiConnector.patchxResource('bwd', 'Bohrkern', {
        name: core.value.name,
        anzahlProben: core.value.anzahlProben === null ? null : Number(core.value.anzahlProben),
        material: core.value.material,
      }, core.value.id);
    }
    const investigationId = Number(currentUntersuchung.value.id);
    // Snapshot the typed values before the store replaces the current record.
    const requested = JSON.parse(JSON.stringify(draft.value)) as KernbohrungDraft;
    await store.updateUntersuchung(investigationId, 'kernbohrung', kernbohrungPatch(requested));
    // Verify a fresh read from SQLite instead of trusting an old Pinia object.
    const fresh = await apiConnector.BWD.fetchUntersuchungDetailData(
      investigationId, 'kernbohrung', 'VorOrtUntersuchung'
    ) as Record<string, unknown>;
    const differences = kernbohrungPersistenceDifferences(requested, fresh);
    if (differences.length) {
      throw new Error(`Nicht korrekt aus der Datenbank zurückgelesen: ${differences.join(', ')}. Die Eingaben bleiben im Formular erhalten.`);
    }
    store.currentUntersuchung = { ...fresh, type: 'kernbohrung' } as typeof store.currentUntersuchung;
    draft.value = toKernbohrungDraft(fresh);
    editing.value = false;
    coreBackup.value = core.value ? JSON.parse(JSON.stringify(core.value)) as Bohrkern : null;
    success.value = 'Kernbohrung gespeichert und aus SQLite überprüft.';
  } catch (cause) {
    error.value = getErrorMessage(cause, 'Die Änderungen konnten nicht gespeichert werden.');
  } finally { saving.value = false; }
}
async function syncParentInvestigation() {
  if (syncingCoreParent.value || editing.value || coreCreationStatus.value !== 'needs-sync') return;
  const oldId = Number(currentUntersuchung.value.id);
  syncingCoreParent.value = true;
  coreError.value = '';
  coreSuccess.value = '';
  try {
    if (!(await isServerOnline(true))) throw new Error('Der Django-Server ist nicht erreichbar. Die Kernbohrung bleibt lokal gespeichert.');
    const result = await syncResource('Kernbohrung');
    if (result.failed) throw new Error('Synchronisierung fehlgeschlagen. Bitte die Synchronisationsfehler prüfen und erneut versuchen.');
    // The local record must be remapped from the temporary ID to a server ID.
    let oldIdRemoved = false;
    try { await getLocal('Kernbohrung', oldId); }
    catch (cause) {
      if (/not found/i.test(String(cause))) oldIdRemoved = true;
      else throw cause;
    }
    if (!oldIdRemoved) throw new Error('Die temporäre ID wurde noch nicht ersetzt. Bitte Synchronisierung prüfen.');
    parentSynced.value = true;
    coreSuccess.value = 'Kernbohrung synchronisiert. Bitte zur Untersuchungsstelle zurückkehren und die Kernbohrung mit ihrer neuen ID öffnen, bevor Sie einen Bohrkern anlegen.';
  } catch (cause) {
    coreError.value = getErrorMessage(cause, 'Kernbohrung konnte nicht synchronisiert werden.');
  } finally { syncingCoreParent.value = false; }
}
async function createCore() {
  if (!editing.value || creatingCore.value || saving.value || conflictBlocked.value || refreshingConflict.value) return;
  const investigationId = Number(currentUntersuchung.value.id);
  const status = coreCreationState(investigationId);
  if (status !== 'ready') {
    coreError.value = status === 'needs-sync'
      ? 'Diese Kernbohrung hat noch eine temporäre Offline-ID. Bitte zuerst die Kernbohrung synchronisieren und neu öffnen.'
      : 'Bitte zuerst die Kernbohrung speichern und öffnen.';
    return;
  }
  creatingCore.value = true;
  coreError.value = '';
  coreSuccess.value = '';
  try {
    // Created on the server (and copied into the app database); not possible offline.
    if (localMode() && !(await isServerOnline())) throw new OfflineWriteError('Bohrkern', 'create');
    const created = pendingCore.value ?? await store.createBohrkern(newCoreName.value.trim()) as Bohrkern;
    pendingCore.value = created;
    try {
      await store.updateUntersuchung(investigationId, 'kernbohrung', { bohrkern: Number(created.id) });
    } catch (cause) {
      throw new Error(`Bohrkern ID ${created.id} wurde angelegt, aber die Verknüpfung ist fehlgeschlagen: ${getErrorMessage(cause, 'Speicherfehler')}`);
    }
    // Confirm both the row and the foreign key after the transaction.
    const refreshed = await apiConnector.BWD.fetchUntersuchungDetailData(
      investigationId, 'kernbohrung', 'VorOrtUntersuchung'
    ) as Record<string, unknown>;
    if (Number(refreshed.bohrkern) !== Number(created.id)) {
      throw new Error(`Bohrkern ID ${created.id} wurde nicht als Verknüpfung zurückgelesen. Bitte nicht erneut anlegen; Datenbankzustand prüfen.`);
    }
    store.currentUntersuchung = { ...refreshed, type: 'kernbohrung' } as typeof store.currentUntersuchung;
    const confirmed = {
      id: Number(created.id), name: created.name ?? newCoreName.value.trim(),
      anzahlProben: created.anzahlProben ?? null,
      material: Array.isArray(created.material) ? created.material : [],
    };
    core.value = confirmed;
    coreBackup.value = structuredClone(confirmed);
    pendingCore.value = null;
    newCoreName.value = '';
    recoveryMode.value = false;
    recoveryCoreId.value = null;
    coreSuccess.value = 'Bohrkern angelegt/verknüpft und in SQLite überprüft.';
  } catch (cause) {
    coreError.value = getErrorMessage(cause, 'Bohrkern konnte nicht gespeichert werden.');
  } finally {
    creatingCore.value = false;
  }
}
async function deleteInvestigation() {
  if (deleting.value) return;
  deleting.value = true; error.value = '';
  try {
    await store.deleteUntersuchung(Number(currentUntersuchung.value.id), 'VorOrtUntersuchung', 'kernbohrung');
    deleteDialog.value = false;
    goBack();
  } catch (cause) { error.value = getErrorMessage(cause, 'Untersuchung konnte nicht gelöscht werden.'); deleteDialog.value = false; }
  finally { deleting.value = false; }
}
</script>

