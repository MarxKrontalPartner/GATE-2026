<template>
  <div class="gate-page-shell gate-chloridanalyse-page gate-form">
    <GateActionButton intent="quiet" :prepend-icon="mdiArrowLeft" @click="goBack">
      Zur Untersuchungsstelle
    </GateActionButton>
    <GatePageHeader title="Chloridanalyse"
      :subtitle="`Vor-Ort-Untersuchung · ID ${currentUntersuchung.id || '–'} · ${localMode() ? 'Lokale Speicherung' : 'Nur Ansicht (Browser)'}`">
      <template #actions>
        <v-chip v-if="conflictFields.length" color="error" variant="tonal" size="large">{{ conflictFields.length === 1 ? '1 offener Konflikt' : `${conflictFields.length} offene Konflikte` }}</v-chip>
        <GateActionButton v-if="!editing" :disabled="!localMode() || conflictBlocked || refreshingConflict" intent="primary" :prepend-icon="mdiPencil" @click="startEditing">Bearbeiten</GateActionButton>
        <template v-else>
          <GateActionButton intent="quiet" :disabled="saving || uploadingReport" @click="cancelEditing">Abbrechen</GateActionButton>
          <GateActionButton intent="primary" :prepend-icon="mdiContentSaveAll"
            :loading="saving" :disabled="saving || uploadingReport || conflictBlocked || refreshingConflict" @click="saveChanges">Speichern</GateActionButton>
        </template>
      </template>
    </GatePageHeader>

    <div class="gate-chloridanalyse-page__summary" aria-label="Chloridanalyse Übersicht">
      <GateStatusChip :status="draft.abgeschlossen ? 'completed' : 'in-progress'" />
      <v-chip size="large" variant="outlined">Untersuchungsstelle {{ currentUntersuchung.untersuchungsstelle || '–' }}</v-chip>
      <v-chip size="large" variant="outlined">{{ selectedProbe ? selectedProbe.probenbezeichnung : 'Keine Probe' }}</v-chip>
    </div>
    <v-alert v-if="error" type="error" variant="tonal" role="alert" class="mb-4">{{ error }}</v-alert>
    <v-alert v-if="success" type="success" variant="tonal" role="status" class="mb-4">{{ success }}</v-alert>
    <v-alert v-if="editing" type="info" variant="tonal" class="mb-4">
      Alle Diagnosedaten, Proben, Material- und Bearbeiter-Zuordnungen sowie Dateien werden lokal gespeichert, auch bei Serververbindung. Die Übertragung erfolgt nur über die Bauwerk-Synchronisierung.
    </v-alert>

    <v-alert v-if="conflictFields.length" type="warning" variant="tonal" class="mb-4">
      Bitte wählen Sie für jedes Konfliktfeld den gewünschten Wert.
    </v-alert>
    <div class="gate-chloridanalyse-page__comparison">
      <SyncConflictNotice comparison
  form-title="Chloridanalyse"
  table="bauwerksdiagnostik_chloridanalyse"
        :record-id="currentUntersuchung.id" :version="currentUntersuchung"
        :disabled="editing || saving || creatingProbe || uploadingReport || refreshingConflict"
        @state="onConflictState" @resolved="refreshResolvedRecord" />
    </div>
    <div v-show="!conflictFields.length || editing" class="gate-chloridanalyse-page__sections">
      <InvestigationBasicsFields :draft="draft" :editing="editing" :people="people"
        :allow-personnel-edit="peopleWarning === '' && people.length > 0"
        :people-loading="loadingPeople" :people-warning="peopleWarning"
        show-people-refresh @refresh-people="refreshPeople" />

      <GateFormSection title="Probe zuordnen" description="Probe und zugehörigen Bohrkern auswählen" :icon="mdiTestTube">
        <v-progress-linear v-if="loadingProbes" indeterminate color="primary" class="mb-3" />
        <v-alert v-if="probeError" type="error" variant="tonal" class="mb-3">{{ probeError }}</v-alert>
        <v-row align="center">
          <v-col cols="12" sm="8">
            <v-autocomplete v-model="draft.probe" :items="probes" item-title="probenbezeichnung"
              item-value="id" label="Probe" variant="outlined" clearable :readonly="!editing"
              :loading="loadingProbes" no-data-text="Noch keine Proben vorhanden"
              hint="Es werden Proben aus dem aktuellen Projekt und Bauwerk angeboten." persistent-hint />
          </v-col>
          <v-col cols="12" sm="4">
            <GateActionButton v-if="editing" block intent="secondary" :prepend-icon="mdiPlus"
              @click="probeDialog = true">Neue Probe</GateActionButton>
          </v-col>
        </v-row>
        <v-card v-if="selectedProbe" variant="outlined" class="gate-chloridanalyse-page__probe-card">
          <v-card-text>
            <strong>{{ selectedProbe.probenbezeichnung }}</strong>
            <div v-if="selectedProbe.entnahmetiefeVon != null || selectedProbe.entnahmetiefeBis != null">
              Entnahmetiefe: {{ selectedProbe.entnahmetiefeVon ?? '–' }} – {{ selectedProbe.entnahmetiefeBis ?? '–' }} mm
            </div>
            <div v-if="selectedProbe.bemerkung">{{ selectedProbe.bemerkung }}</div>
            <template v-if="probeEdit">
              <v-text-field v-model="probeEdit.probenbezeichnung" label="Probenbezeichnung" variant="outlined" :readonly="!editing" />
              <v-textarea v-model="probeEdit.bemerkung" label="Bemerkung" variant="outlined" :readonly="!editing" />
              <MaterialsSelect v-model="probeEdit.material" :enabled="editing" :local-only="true" variant="outlined" />
            </template>
            <div>Bohrkern: {{ selectedCore?.name || (selectedProbe.bohrkern ? `ID ${selectedProbe.bohrkern}` : 'Nicht zugeordnet') }}</div>
          </v-card-text>
        </v-card>
        <v-alert v-else type="info" variant="tonal" class="mt-3">Noch keine Probe zugeordnet.</v-alert>
      </GateFormSection>

      <GateFormSection title="Analyse" description="Laborstelle, Verfahren und ermittelte Chloridwerte" :icon="mdiFlaskOutline">
        <v-row>
          <v-col cols="12" sm="6">
            <v-text-field v-model="draft.pruefstelle" label="Prüfstelle" variant="outlined"
              :readonly="!editing" counter="100" maxlength="100" />
          </v-col>
          <v-col cols="12" sm="6">
            <ChoiceSelect v-model="draft.analyseverfahren" :items="analyseverfahrenOptions"
              label="Analyseverfahren" variant="outlined" :readonly="!editing" />
          </v-col>
          <v-col cols="12" sm="6">
            <NumberField v-model="draft.chloridgehaltZement" label="Chloridgehalt (bezogen auf Zement)"
              suffix="M.-%" hint="Massenprozent bezogen auf den Zementgehalt" persistent-hint
              min="0" variant="outlined" :readonly="!editing" />
          </v-col>
          <v-col cols="12" sm="6">
            <NumberField v-model="draft.zementgehaltAnnahme" label="Zementgehalt (Annahme)"
              suffix="kg/m³" min="0" variant="outlined" :readonly="!editing" />
          </v-col>
          <v-col cols="12" sm="6">
            <v-select v-model="draft.grenzwertUeberschritten" :items="grenzwertOptions"
              label="Grenzwert überschritten" variant="outlined" :readonly="!editing"
              hint="Unbekannt wählen, solange keine Bewertung vorliegt." persistent-hint />
          </v-col>
        </v-row>
      </GateFormSection>

      <GateFormSection title="Prüfberichte" description="Dateien werden lokal gespeichert und mit dieser Chloridanalyse verknüpft" :icon="mdiFileDocumentOutline">
        <MultiFileField v-model="reports" label="Prüfberichte" :enabled="attachmentControlsEnabled"
          :on-upload-file="uploadReport" :on-delete-file="detachReport" />
        <v-alert v-if="editing && !canUploadFiles" type="warning" variant="tonal">Die Untersuchung hat noch keine gültige ID. Bitte zuerst die Untersuchung anlegen oder erneut öffnen.</v-alert>
        <v-alert v-if="reportError" type="error" variant="tonal" class="mt-3">{{ reportError }}</v-alert>
        <v-alert type="info" variant="tonal" class="mt-3">
          Prüfberichte werden lokal gespeichert, auch bei Serververbindung.
          Beim Hinzufügen oder Entfernen werden Verknüpfungen sofort gespeichert; „Abbrechen“ verwirft nur ungespeicherte Messwerte.
        </v-alert>
      </GateFormSection>

      <GateFormSection title="Bilder" description="Fotos lokal speichern oder als Titelbild markieren" :icon="mdiImage">
        <UntersuchungsImageCard :images="Array.isArray(currentUntersuchung.bilder) ? currentUntersuchung.bilder : []"
          :enabled="attachmentControlsEnabled" />
      </GateFormSection>
    </div>

    <div class="gate-chloridanalyse-page__footer">
      <span v-if="editing" class="text-caption">Löschen ist bis zur Lösch-Synchronisierung deaktiviert.</span>
      <div class="gate-chloridanalyse-page__footer-actions">
        <GateActionButton intent="quiet" :disabled="saving || uploadingReport" @click="editing ? cancelEditing() : goBack()">
          {{ editing ? 'Abbrechen' : 'Zurück' }}
        </GateActionButton>
        <GateActionButton v-if="editing" intent="primary" :prepend-icon="mdiContentSaveAll"
          :loading="saving" :disabled="saving || uploadingReport || conflictBlocked || refreshingConflict" @click="saveChanges">Änderungen speichern</GateActionButton>
      </div>
    </div>

    <v-dialog v-model="probeDialog" max-width="620" persistent>
      <v-card class="gate-form">
        <v-card-title>Neue Probe anlegen</v-card-title>
        <v-card-text>
          <v-text-field v-model="newProbe.probenbezeichnung" label="Probenbezeichnung *" variant="outlined" maxlength="100" />
          <v-row>
            <v-col cols="12" sm="6"><NumberField v-model="newProbe.entnahmetiefeVon" label="Entnahmetiefe von" suffix="mm" min="0" variant="outlined" /></v-col>
            <v-col cols="12" sm="6"><NumberField v-model="newProbe.entnahmetiefeBis" label="Entnahmetiefe bis" suffix="mm" min="0" variant="outlined" /></v-col>
          </v-row>
          <v-textarea v-model="newProbe.bemerkung" label="Bemerkung" variant="outlined" rows="2" auto-grow />
          <MaterialsSelect v-model="newProbe.material" :enabled="!creatingProbe" :local-only="true" variant="outlined" />
          <v-alert v-if="newProbeError" type="error" variant="tonal">{{ newProbeError }}</v-alert>
        </v-card-text>
        <v-card-actions class="gate-chloridanalyse-page__dialog-actions">
          <GateActionButton intent="quiet" :disabled="creatingProbe" @click="probeDialog = false">Abbrechen</GateActionButton>
          <GateActionButton intent="primary" :prepend-icon="mdiPlus" :loading="creatingProbe"
            :disabled="creatingProbe || !newProbe.probenbezeichnung.trim()" @click="createProbe">Probe anlegen</GateActionButton>
        </v-card-actions>
      </v-card>
    </v-dialog>


  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { storeToRefs } from 'pinia';
import { mdiArrowLeft, mdiPencil, mdiContentSaveAll, mdiTestTube, mdiFlaskOutline,
  mdiFileDocumentOutline, mdiImage, mdiPlus } from '@mdi/js';
import { GateActionButton, GatePageHeader, GateStatusChip } from '@/components/common';
import GateFormSection from '@/components/investigations/GateFormSection.vue';
import InvestigationBasicsFields from '@/components/investigations/InvestigationBasicsFields.vue';
import NumberField from '@/components/bwd/NumberField.vue';
import MaterialsSelect from '@/components/bwd/MaterialsSelect.vue';
import ChoiceSelect, { type ChoiceOption } from '@/components/bwd/ChoiceSelect.vue';
import MultiFileField from '@/components/bwd/MultiFileField.vue';
import UntersuchungsImageCard from '@/components/bwd/media/UntersuchungsImageCard.vue';
import SyncConflictNotice from '@/components/bwd/SyncConflictNotice.vue';
import { useUntersuchungenStore } from '@/store/bwd/UntersuchungsverfahrenStore';
import { apiConnector } from '@/utils/ApiConnector';
import { getLocal, localMode } from '@/repositories/localDomainRepository';
import { getErrorMessage } from '@/utils/errors';
import { chloridanalysePatch, chloridanalysePersistenceDifferences, toChloridanalyseDraft,
  validateChloridanalyseDraft } from '@/types/chloridanalyse';
import type { ChloridanalyseDraft } from '@/types/chloridanalyse';
import type { IPerson } from '@/types/apiInterfaces';
import { loadPersonReferences } from '@/services/personReferenceData';
import type { Probe, Bohrkern } from '@/composables/bwd/useProbe';

const store = useUntersuchungenStore();
const { currentUntersuchung } = storeToRefs(store);
const route = useRoute();
const router = useRouter();
const draft = ref<ChloridanalyseDraft>(toChloridanalyseDraft({}));
const people = ref<IPerson[]>([]);
const loadingPeople = ref(false);
const peopleWarning = ref('');
async function refreshPeople() {
  loadingPeople.value = true;
  try {
    const result = await loadPersonReferences();
    people.value = result.people;
    peopleWarning.value = result.warning;
  } catch (cause) {
    peopleWarning.value = getErrorMessage(cause, 'Bearbeiter konnten nicht geladen werden.');
  } finally { loadingPeople.value = false; }
}

const probes = ref<Probe[]>([]);
const selectedCore = ref<Bohrkern | null>(null);
const loadingProbes = ref(false);
const probeError = ref('');
const probeDialog = ref(false);
const creatingProbe = ref(false);
const newProbeError = ref('');
const newProbe = ref({ probenbezeichnung: '', bemerkung: '', entnahmetiefeVon: null as number | null, entnahmetiefeBis: null as number | null, material: [] as number[] });
const editing = ref(false);
const saving = ref(false);
const uploadingReport = ref(false);
const reports = ref<number[]>([]);
const reportError = ref('');
const error = ref('');
const success = ref('');
const conflictFields = ref<string[]>([]);
const conflictBlocked = ref(false);
const refreshingConflict = ref(false);
const conflictRefreshFailed = ref(false);
function onConflictState(fields: string[], blocked: boolean) {
  conflictFields.value = fields;
  conflictBlocked.value = blocked || conflictRefreshFailed.value;
}
async function refreshResolvedRecord(id: number) {
  refreshingConflict.value = true;
  try {
    const fresh = await getLocal<Record<string, unknown>>('Chloridanalyse', id);
    if (Number(currentUntersuchung.value.id) !== id) return;
    store.currentUntersuchung = { ...fresh, type: 'chloridanalyse' } as typeof store.currentUntersuchung;
    draft.value = toChloridanalyseDraft(fresh);
    reports.value = [...draft.value.pruefberichte];
    conflictRefreshFailed.value = false;
  } catch (cause) {
    conflictRefreshFailed.value = true;
    conflictBlocked.value = true;
    error.value = getErrorMessage(cause, 'Bitte Untersuchung erneut öffnen.');
  } finally { refreshingConflict.value = false; }
}
const canUploadFiles = computed(() => Number.isSafeInteger(Number(currentUntersuchung.value?.id)) && Number(currentUntersuchung.value?.id) !== 0);
const attachmentControlsEnabled = computed(() => localMode() && editing.value && !saving.value && canUploadFiles.value && !uploadingReport.value && !conflictBlocked.value && !refreshingConflict.value);
const analyseverfahrenOptions: ChoiceOption[] = [
  { value: 'titration', title: 'Potentiometrische Titration' },
  { value: 'photometrie', title: 'Photometrie' },
  { value: 'schnelltest', title: 'Schnelltest vor Ort' },
];
const grenzwertOptions = [
  { title: 'Noch nicht bewertet', value: null },
  { title: 'Ja', value: true },
  { title: 'Nein', value: false },
];
const selectedProbe = computed(() => probes.value.find(p => p.id === draft.value.probe) ?? null);
const probeEdit = ref<Probe | null>(null);
watch([selectedProbe, editing], ([probe]) => {
  probeEdit.value = probe ? { ...probe, material: [...(probe.material ?? [])] } : null;
}, { immediate: true });

watch(() => currentUntersuchung.value, record => {
  if (!record?.id || editing.value) return;
  draft.value = toChloridanalyseDraft(record);
  reports.value = [...draft.value.pruefberichte];
}, { immediate: true });

// Reference data uses ApiConnector, which reads local SQLite when running in Tauri.
void refreshPeople();
let probeLoad = 0;
watch(() => [currentUntersuchung.value?.projekt, currentUntersuchung.value?.bauwerk], async ([projekt, bauwerk]) => {
  const token = ++probeLoad;
  const projectId = Number(projekt);
  const buildingId = Number(bauwerk);
  if (![projectId, buildingId].every(id => Number.isSafeInteger(id) && id > 0)) return;
  loadingProbes.value = true;
  probeError.value = '';
  try {
    const items = await apiConnector.getXResourceList<Probe>('bwd', 'Probe', String(projectId), String(buildingId));
    if (token === probeLoad) probes.value = items;
  } catch (cause) {
    if (token === probeLoad) probeError.value = getErrorMessage(cause, 'Proben konnten nicht geladen werden.');
  } finally { if (token === probeLoad) loadingProbes.value = false; }
}, { immediate: true });
let coreLoad = 0;
watch(() => selectedProbe.value?.bohrkern, async value => {
  const token = ++coreLoad;
  selectedCore.value = null;
  if (!value) return;
  try {
    const core = await apiConnector.getXResource<Bohrkern>('bwd', 'Bohrkern', Number(value));
    if (token === coreLoad) selectedCore.value = core;
  } catch { /* A missing core must not block the chloride form. */ }
}, { immediate: true });

function startEditing() {
  if (!localMode() || conflictBlocked.value || refreshingConflict.value) return;
  if (conflictBlocked.value || refreshingConflict.value) return;
  void refreshPeople();
  draft.value = toChloridanalyseDraft(currentUntersuchung.value);
  reports.value = [...draft.value.pruefberichte];
  error.value = ''; success.value = ''; reportError.value = '';
  editing.value = true;
}
function cancelEditing() {
  if (uploadingReport.value || saving.value) return;
  editing.value = false;
  draft.value = toChloridanalyseDraft(currentUntersuchung.value);
  reports.value = [...draft.value.pruefberichte];
  error.value = ''; reportError.value = '';
}
function goBack() {
  const bauwerkId = Number(route.params.bauwerkId);
  const stelleId = Number(currentUntersuchung.value.untersuchungsstelle);
  if (Number.isSafeInteger(stelleId) && stelleId !== 0 && Number.isSafeInteger(bauwerkId) && bauwerkId > 0) {
    void router.push({ name: 'UntersuchungsstelleDetail', params: { bauwerkId: String(bauwerkId), stelleId: String(stelleId) } });
  } else {
    void router.push({ name: 'BauwerkUebersicht', params: { bauwerkId: String(bauwerkId) } });
  }
}
async function freshRecord(id: number): Promise<Record<string, unknown>> {
  return apiConnector.BWD.fetchUntersuchungDetailData(id, 'chloridanalyse', 'VorOrtUntersuchung') as Promise<Record<string, unknown>>;
}
async function saveChanges() {
  if (!localMode() || !editing.value || saving.value || uploadingReport.value || conflictBlocked.value || refreshingConflict.value) return;
  error.value = ''; success.value = '';
  const message = validateChloridanalyseDraft(draft.value);
  if (message) { error.value = message; return; }
  if (draft.value.probe !== null && !probes.value.some(p => p.id === draft.value.probe)) {
    error.value = 'Die ausgewählte Probe gehört nicht zum aktuellen Bauwerk und Projekt.';
    return;
  }
  const id = Number(currentUntersuchung.value.id);
  if (!Number.isSafeInteger(id) || id === 0) return;
  saving.value = true;
  try {
    // Vue refs contain reactive Proxies, which structuredClone() cannot serialize.
    // Rebuild a plain, typed draft from the current form values instead.
    const requested = toChloridanalyseDraft({ ...draft.value });
    requested.pruefstelle = requested.pruefstelle.trim();
    requested.pruefberichte = [...reports.value];
    if (probeEdit.value && selectedProbe.value && probeEdit.value.id === selectedProbe.value.id &&
        JSON.stringify(probeEdit.value) !== JSON.stringify(selectedProbe.value)) {
      const p = probeEdit.value;
      if (!p.probenbezeichnung.trim()) throw new Error('Probenbezeichnung darf nicht leer sein.');
      const updated = await apiConnector.patchxResource('bwd', 'Probe', {
        probenbezeichnung: p.probenbezeichnung.trim(), bemerkung: p.bemerkung, material: p.material,
      }, Number(p.id), { resource: 'Chloridanalyse', id }) as Probe;
      probes.value = probes.value.map(row => row.id === updated.id ? updated : row);
    }
    await store.updateUntersuchung(id, 'chloridanalyse', chloridanalysePatch(requested));
    const persisted = await freshRecord(id);
    const differences = chloridanalysePersistenceDifferences(requested, persisted);
    if (differences.length) {
      throw new Error(`Nicht korrekt aus der Datenbank zurückgelesen: ${differences.join(', ')}. Die Eingaben bleiben erhalten.`);
    }
    editing.value = false;
    store.currentUntersuchung = { ...persisted, type: 'chloridanalyse' } as typeof store.currentUntersuchung;
    draft.value = toChloridanalyseDraft(persisted);
    reports.value = [...draft.value.pruefberichte];
    success.value = 'Chloridanalyse lokal in SQLite gespeichert und überprüft.';
  } catch (cause) {
    success.value = '';
    error.value = getErrorMessage(cause, 'Die Änderungen konnten nicht gespeichert werden.');
  } finally { saving.value = false; }
}

async function createProbe() {
  if (!localMode() || creatingProbe.value || !editing.value || conflictBlocked.value || refreshingConflict.value) return;
  newProbeError.value = '';
  const name = newProbe.value.probenbezeichnung.trim();
  if (!name || name.length > 100) { newProbeError.value = 'Bitte eine gültige Probenbezeichnung eingeben (maximal 100 Zeichen).'; return; }
  const start = newProbe.value.entnahmetiefeVon;
  const end = newProbe.value.entnahmetiefeBis;
  if ([start, end].some(v => v !== null && (!Number.isFinite(v) || v < 0)) ||
      (start !== null && end !== null && end < start)) {
    newProbeError.value = 'Bitte gültige Entnahmetiefen eingeben (Endtiefe ≥ Anfangstiefe).'; return;
  }
  const bauwerk = Number(currentUntersuchung.value.bauwerk);
  const projekt = Number(currentUntersuchung.value.projekt);
  if (![bauwerk, projekt].every(v => Number.isSafeInteger(v) && v > 0)) {
    newProbeError.value = 'Bauwerk und Projekt fehlen.'; return;
  }
  creatingProbe.value = true;
  try {
    // The Probe model uses Django's double-FK names: bauwerk_id and projekt_id.
    // The current Tauri resource adapter maps these to its SeaORM entity columns.
    const created = await apiConnector.postxResource('bwd', 'Probe', {
      probenbezeichnung: name,
      bemerkung: newProbe.value.bemerkung,
      entnahmetiefeVon: start,
      entnahmetiefeBis: end,
      bauwerk_id: bauwerk,
      projekt_id: projekt,
      material: newProbe.value.material,
    }, undefined, { resource: 'Chloridanalyse', id: Number(currentUntersuchung.value.id) });
    if (!Number.isSafeInteger(Number(created.id)) || Number(created.id) === 0) {
      throw new Error('Die Probe wurde ohne gültige ID gespeichert.');
    }
    probes.value = [...probes.value.filter(row => row.id !== created.id), created];
    draft.value.probe = Number(created.id);
    newProbe.value = { probenbezeichnung: '', bemerkung: '', entnahmetiefeVon: null, entnahmetiefeBis: null, material: [] };
    probeDialog.value = false;
    success.value = 'Probe angelegt. Die Verknüpfung wird mit „Speichern“ übernommen.';
  } catch (cause) {
    newProbeError.value = getErrorMessage(cause, 'Probe konnte nicht angelegt werden.');
  }
  finally { creatingProbe.value = false; }
}

async function persistReports(ids: number[]): Promise<void> {
  const id = Number(currentUntersuchung.value.id);
  if (!Number.isSafeInteger(id) || id === 0) throw new Error('Chloridanalyse muss zuerst angelegt werden.');
  const persisted = await apiConnector.saveInvestigationMediaLinks('chloridanalyse', id, { pruefberichte: ids });
  const savedIds = toChloridanalyseDraft(persisted).pruefberichte;
  if (JSON.stringify([...ids].sort((a, b) => a - b)) !== JSON.stringify([...savedIds].sort((a, b) => a - b))) {
    throw new Error('Die Prüfberichte konnten nicht aus der Datenbank bestätigt werden.');
  }
  reports.value = [...savedIds];
  draft.value.pruefberichte = [...savedIds];
  store.currentUntersuchung = { ...persisted, type: 'chloridanalyse' } as typeof store.currentUntersuchung;
}
async function uploadReport(file: { name: string; beschreibung: string; datei: File; type?: string }): Promise<boolean> {
  if (!attachmentControlsEnabled.value) throw new Error('Dateien können nur im Bearbeitungsmodus einer gespeicherten Untersuchung hinzugefügt oder entfernt werden.');
  uploadingReport.value = true; reportError.value = '';
  try {
    const { investigation } = await apiConnector.saveInvestigationAttachment('chloridanalyse', Number(currentUntersuchung.value.id), 'pruefberichte', {
      name: file.name,
      beschreibung: file.beschreibung,
      datei: file.datei,
      type: file.type,
      media_type: 'document',
      model_name: 'chloridanalyse',
      model_pk: Number(currentUntersuchung.value.id),
      bauwerk: Number(currentUntersuchung.value.bauwerk),
      projekt: Number(currentUntersuchung.value.projekt),
    });
    reports.value = [...toChloridanalyseDraft(investigation).pruefberichte];
    draft.value.pruefberichte = [...reports.value];
    store.currentUntersuchung = { ...investigation, type: 'chloridanalyse' } as typeof store.currentUntersuchung;
    success.value = 'Prüfbericht gespeichert und mit der Chloridanalyse verknüpft.';
    return true;
  } catch (cause) {
    reportError.value = getErrorMessage(cause, 'Prüfbericht konnte nicht gespeichert werden.');
    throw new Error(reportError.value);
  } finally { uploadingReport.value = false; }
}
async function detachReport(file: { id: number }): Promise<boolean> {
  if (!attachmentControlsEnabled.value) throw new Error('Dateien können nur im Bearbeitungsmodus einer gespeicherten Untersuchung hinzugefügt oder entfernt werden.');
  uploadingReport.value = true; reportError.value = '';
  try {
    // Unlink only; deleting the shared Media row could affect other investigations.
    await persistReports(reports.value.filter(id => id !== file.id));
    success.value = 'Prüfbericht von dieser Untersuchung gelöst. Die Mediendatei bleibt erhalten.';
    return true;
  } catch (cause) {
    reportError.value = getErrorMessage(cause, 'Prüfbericht konnte nicht entfernt werden.');
    return false;
  } finally { uploadingReport.value = false; }
}
</script>
