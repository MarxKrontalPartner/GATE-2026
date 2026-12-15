<template>
  <v-card v-if="conflicts.length || resolved.length || error" variant="outlined" class="conflict-panel">
    <template v-if="comparison">
      <v-card-title class="conflict-panel-title">Konfliktlösung</v-card-title>
      <v-card-text>
        <v-alert v-if="error" type="error" variant="tonal" class="mb-3">{{ error }}</v-alert>
        <v-alert v-if="disabled" type="info" variant="tonal">Beenden Sie zuerst die Bearbeitung.</v-alert>
        <div class="comparison-summary">
          <div><strong>{{ total }} Konflikte · {{ selectedCount }} ausgewählt · {{ resolved.length }} gelöst · {{ conflicts.length - selectedCount }} ohne Auswahl</strong>
          <v-progress-linear :model-value="total ? 100 * (selectedCount + resolved.length) / total : 0" color="primary" height="8" rounded class="my-3" /></div>
          <v-btn color="primary" :loading="busy" :disabled="disabled || busy || loading || !!error || !conflicts.length || selectedCount !== conflicts.length" @click="submitAll">Konflikte lösen</v-btn>
        </div>
        <div v-if="conflicts.length" class="comparison-columns">
  <div class="comparison-form-header">
    <strong>Offline-Formular (Lokal)</strong>

    <span v-if="formTitle" class="comparison-form-name">
      {{ formTitle }}
    </span>

    <small>Lokaler Bearbeitungsstand</small>
  </div>

  <div class="comparison-form-header">
    <strong>Server-Formular</strong>

    <span v-if="formTitle" class="comparison-form-name">
      {{ formTitle }}
    </span>

    <small>{{ serverVersionLabel }}</small>
  </div>
</div>
        <div v-for="item in conflicts" :key="item.conflictId" class="comparison-row">
          <div class="comparison-label"><strong>{{ fieldLabel(item.field) }}</strong><span :class="{ 'comparison-tick': selections[item.conflictId] }">{{ selections[item.conflictId] ? '✓ Ausgewählt' : '○ Offen' }}</span></div>
          <div class="comparison-columns" role="group" :aria-label="fieldLabel(item.field)">
            <button v-for="side in sides" :key="side" type="button" class="comparison-value" :class="{ 'comparison-selected': selections[item.conflictId] === side }" :aria-pressed="selections[item.conflictId] === side" :disabled="busy || loading || disabled" @click="selections[item.conflictId] = side"><small>{{ side === 'local' ? 'Lokaler Wert' : 'Serverwert' }}</small><template v-if="item.field === 'schichtaufbau' && isLayerArray(side === 'local' ? item.newValue : item.serverValue)">
              <span class="comparison-layer-empty" v-if="!layerRows(side === 'local' ? item.newValue : item.serverValue).length">Keine Schichten</span>
              <span v-for="(layer, index) in layerRows(side === 'local' ? item.newValue : item.serverValue)" :key="index" class="comparison-layer">
                <strong>Schicht {{ index + 1 }}</strong>
                <small>Bezeichnung</small>
                <span>{{ formatValue(layer.bezeichnung, '') }}</span>
                <small>Beschreibung</small>
                <span>{{ formatValue(layer.beschreibung, '') }}</span>
                <small>Tiefe von – bis</small>
                <span>{{ formatValue(layer.tiefe_von, '') }} – {{ formatValue(layer.tiefe_bis, '') }} mm</span>
              </span>
            </template>
            <span v-else>{{ formatValue(side === 'local' ? item.newValue : item.serverValue, item.field) }}</span></button>
          </div>
        </div>
        <div v-for="item in resolved" :key="item.conflictId" class="conflict-done">✓ {{ fieldLabel(item.field) }} · Lokal gelöst</div>
        <v-alert v-if="!conflicts.length && resolved.length && !error" type="success" variant="tonal">Alle angezeigten Konflikte wurden lokal gelöst. Bitte synchronisieren Sie die Änderungen.</v-alert>
        <p class="text-caption mt-3">Die Auswahl wird erst beim Bestätigen gespeichert. Die Serverübertragung erfolgt bei der nächsten Synchronisierung.</p>
        <v-btn variant="text" :disabled="busy || loading" @click="load">Aktualisieren</v-btn>
      </v-card-text>
    </template>
    <template v-else>
    <v-card-title class="conflict-panel-title">Konflikte lösen{{ subject ? `: ${subject}` : '' }}</v-card-title>
    <v-card-text>
      <v-alert v-if="error" type="error" variant="tonal" class="mb-3">{{ error }}</v-alert>
      <v-alert v-if="disabled" type="info" variant="tonal" class="mb-3">Beenden Sie zuerst die Bearbeitung.</v-alert>
      <p class="conflict-progress-label">{{ resolved.length }} von {{ total }} gelöst · {{ conflicts.length }} offen</p>
      <v-progress-linear :model-value="total ? 100 * resolved.length / total : 0" color="primary" height="8" rounded class="my-3" />
      <div v-for="item in resolved" :key="item.conflictId" class="conflict-done">✓ {{ numberOf(item.conflictId) }}. {{ fieldLabel(item.field) }} · Gelöst</div>
      <v-btn v-for="item in conflicts" :key="item.conflictId" block :disabled="busy" :variant="activeId === item.conflictId ? 'tonal' : 'text'" color="primary" class="conflict-item" :class="{ 'conflict-item--active': activeId === item.conflictId }" :aria-pressed="activeId === item.conflictId" @click="select(item.conflictId)">{{ numberOf(item.conflictId) }}. {{ fieldLabel(item.field) }} · Offen</v-btn>
      <template v-if="active">
        <v-divider class="my-4" />
        <p class="text-caption">Konflikt {{ numberOf(active.conflictId) }}</p>
        <h3>{{ fieldLabel(active.field) }}</h3>
        <p class="my-2">Welchen Wert möchten Sie behalten?</p>
        <v-radio-group v-model="choice" :disabled="busy || disabled" hide-details>
          <v-radio value="local" class="conflict-option"><template #label><div><small>Lokaler Wert</small><div class="conflict-value">{{ formatValue(active.newValue, active.field) }}</div></div></template></v-radio>
          <v-radio value="server" class="conflict-option"><template #label><div><small>Serverwert</small><div class="conflict-value">{{ formatValue(active.serverValue, active.field) }}</div></div></template></v-radio>
        </v-radio-group>
        <v-btn block color="primary" :loading="busy" :disabled="!choice || disabled || busy || !!error" class="mt-3" @click="confirm">Auswahl bestätigen</v-btn>
        <v-btn block variant="outlined" color="primary" :disabled="busy || conflicts.length < 2" class="mt-2" @click="next">Nächster Konflikt</v-btn>
        <p class="text-caption mt-3">Die Auswahl wird lokal gespeichert. Ausstehende Änderungen werden bei der nächsten Synchronisierung übertragen.</p>
      </template>
      <v-alert v-else-if="resolved.length && !error" type="success" variant="tonal">Alle angezeigten Konflikte wurden lokal gelöst.</v-alert>
      <v-btn block variant="text" :disabled="busy" @click="load">Aktualisieren</v-btn>
    </v-card-text>
    </template>
  </v-card>
</template>
<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { isTauri } from '@tauri-apps/api/core';
import { listConflicts, resolveConflict } from '@/services/syncService';
import type { SyncConflict, ConflictChoice } from '@/services/syncService';
import './SyncConflictNotice.styles.scss';
const props = defineProps<{
  table: string;
  recordId: number | string | null | undefined;
  /** Name shown in the title when a page has several records, e.g. photos. */
  subject?: string;
  /** Changes whenever the form loads or saves the record, to reload the conflicts. */
  version?: unknown;
  disabled?: boolean;
  comparison?: boolean;
  formTitle?: string;
}>();
const emit = defineEmits<{(e: 'field-status', fields: Record<string, { number: number; resolved: boolean }>): void; (e: 'state', fields: string[], blocked: boolean): void; (e: 'resolved', id: number): void}>();
const conflicts = ref<SyncConflict[]>([]);
const resolved = ref<SyncConflict[]>([]);
const numbers = ref<Record<string, number>>({});
const numberOf = (id: string) => numbers.value[id] ?? 0;
const activeId = ref('');
const choice = ref<ConflictChoice | null>(null);
const busy = ref(false);
const loading = ref(false);
const sides: ConflictChoice[] = ['local', 'server'];
const selections = ref<Record<string, ConflictChoice>>({});
const selectedCount = computed(() => conflicts.value.filter(c => selections.value[c.conflictId]).length);
const error = ref('');
const active = computed(() => conflicts.value.find(c => c.conflictId === activeId.value));
const total = computed(() => conflicts.value.length + resolved.value.length);
const serverVersionLabel = computed(() => {
  const versions = [...new Set(
    conflicts.value.map(item => item.serverVersion)
  )];

  if (versions.length === 1 && versions[0] != null) {
    return `Serverversion: ${versions[0]}`;
  }

  return 'Serverversion: Nicht eindeutig verfügbar';
});
let request = 0;
let context = '';
const FIELD_LABELS: Record<string, string> = {
  hammertyp: 'Hammertyp', schlagrichtung: 'Schlagrichtung',
  oberflaecheGeschliffen: 'Oberfläche geschliffen', kalibriertAm: 'Kalibriert am',
  messreihe: 'Messreihe', medianRueckprallwert: 'Median Rückprallwert',
  datum: 'Datum', zeit: 'Zeit', bemerkung: 'Bemerkung',
  lufttemperatur: 'Lufttemperatur', luftfeuchte: 'Luftfeuchte', abgeschlossen: 'Abgeschlossen',
  untersuchungsstelle: 'Untersuchungsstelle', projekt: 'Projekt', bauwerk: 'Bauwerk',
  is_deleted: 'Gelöscht', titelBild: 'Titelbild',
  // Untersuchungsstelle
  name: 'Name', lagenbezugHoehe: 'Lagebezug Höhe', hoehe: 'Höhe',
  lagenbezugAbstand1: 'Lagebezug Abstand 1', abstand1: 'Abstand 1',
  lagenbezugAbstand2: 'Lagebezug Abstand 2', abstand2: 'Abstand 2',
  // Fotos und Dateien
  beschreibung: 'Beschreibung', local_id: 'Reihenfolge',
  // Kernbohrung
  durchmesser: 'Durchmesser', bohrlaenge: 'Bohrlänge', neigungswinkel: 'Neigungswinkel',
  kuehlung: 'Kühlung', verschlussmaterial: 'Verschlussmaterial', bohrkern: 'Bohrkern',
  schichtaufbau: 'Schichtaufbau', bewehrungAngeschnitten: 'Bewehrung angeschnitten',
  kernVollstaendig: 'Kern vollständig',
  // Rissbreitenmessung
  messmittel: 'Messmittel', risse: 'Risse', maxRissbreite: 'Max. Rissbreite',
  monitoringEmpfohlen: 'Monitoring empfohlen',
  // Chloridanalyse
  probe: 'Probe', pruefstelle: 'Prüfstelle', analyseverfahren: 'Analyseverfahren',
  chloridgehaltZement: 'Chloridgehalt (Zement)', zementgehaltAnnahme: 'Zementgehalt (Annahme)',
  grenzwertUeberschritten: 'Grenzwert überschritten',
  // Druckfestigkeitsprüfung
  pruefalter: 'Prüfalter', lagerung: 'Lagerung', bruchlast: 'Bruchlast',
  druckfestigkeit: 'Druckfestigkeit', bruchbild: 'Bruchbild', pruefbericht: 'Prüfbericht',
};
const fieldLabel = (field: string) => FIELD_LABELS[field] ?? field;

const units: Record<string, string> = { lufttemperatur: "°C", luftfeuchte: "%", durchmesser: "mm", bohrlaenge: "mm", neigungswinkel: "°" };
// Display only: retain the original conflict values for resolution.
type LayerRow = Record<string, unknown>;
function isLayerArray(value: unknown): value is LayerRow[] {
  return Array.isArray(value) && value.every(row =>
    row !== null && typeof row === 'object' && !Array.isArray(row) &&
    ['bezeichnung', 'beschreibung', 'tiefe_von', 'tiefe_bis'].every(key => key in row)
  );
}
function layerRows(value: unknown): LayerRow[] {
  return isLayerArray(value) ? value : [];
}
function formatValue(value: unknown, field: string): string {
  if (value === null || value === undefined || value === '') return '–';
  if (typeof value === 'boolean') return value ? 'Ja' : 'Nein';
  if (Array.isArray(value)) return value.map((v) => (v && typeof v === 'object' ? JSON.stringify(v) : String(v))).join(', ');
  if (typeof value === 'object') return JSON.stringify(value);
  return `${String(value)}${units[field] ? ` ${units[field]}` : ""}`;
}


function select(id: string) { activeId.value = id; choice.value = null; }
function next() { const i = conflicts.value.findIndex(c => c.conflictId === activeId.value); const item = conflicts.value[(i + 1) % conflicts.value.length]; if (item) select(item.conflictId); }
async function load() {
  const token = ++request;
  const id = Number(props.recordId);
  const key = `${props.table}:${id}`;
  if (key !== context) { selections.value = {}; context = key; numbers.value = {}; resolved.value = []; conflicts.value = []; select(''); }
  error.value = '';
  if (!isTauri() || !Number.isSafeInteger(id) || id <= 0) { conflicts.value = []; return; }
  loading.value = true;
  try {
    const all = await listConflicts();
    if (token !== request) return;
    const fresh = all.filter(c => c.table === props.table && c.id === id);
    for (const old of conflicts.value) {
      const current = fresh.find(c => c.conflictId === old.conflictId);
      if (!current || JSON.stringify(current) !== JSON.stringify(old)) delete selections.value[old.conflictId];
    }
    conflicts.value = fresh;
    for (const item of conflicts.value) {
      if (!numberOf(item.conflictId)) numbers.value[item.conflictId] = Object.keys(numbers.value).length + 1;
    }
    resolved.value = resolved.value.filter(r => !conflicts.value.some(c => c.field === r.field));
    select(conflicts.value.find(c => c.conflictId === activeId.value)?.conflictId ?? conflicts.value[0]?.conflictId ?? '');
  } catch (cause) { if (token === request) error.value = `Konflikte konnten nicht geladen werden: ${String(cause)}`; }
  finally { if (token === request) loading.value = false; }
}
async function confirm() {
  const item = active.value; const selected = choice.value;
  if (!item || !selected || busy.value || props.disabled) return;
  busy.value = true; error.value = '';
  const key = context;
  try {
    await resolveConflict(item, selected);
    if (key !== context) return;
    resolved.value.push(item);
    conflicts.value = conflicts.value.filter(c => c.conflictId !== item.conflictId);
    emit('resolved', item.id);
    await load();
  } catch (cause) { if (key === context) { await load(); error.value = `Auswahl konnte nicht gespeichert werden: ${String(cause)}`; } }
  finally { busy.value = false; }
}
async function submitAll() {
  if (busy.value || loading.value || props.disabled || error.value || !conflicts.value.length || selectedCount.value !== conflicts.value.length) return;
  const key = context;
  const batch = conflicts.value.map(item => ({ item, choice: selections.value[item.conflictId]! }));
  busy.value = true;
  error.value = '';
  let completed = 0;
  let failure = '';
  try {
    for (const entry of batch) {
      if (key !== context) break;
      await resolveConflict(entry.item, entry.choice);
      if (key !== context) break;
      resolved.value.push(entry.item);
      conflicts.value = conflicts.value.filter(c => c.conflictId !== entry.item.conflictId);
      delete selections.value[entry.item.conflictId];
      completed++;
    }
  } catch (cause) {
    failure = `Teilweise gespeichert (${completed}/${batch.length}). Bitte prüfen Sie die verbleibenden Konflikte: ${String(cause)}`;
  } finally {
    if (key === context) {
      await load();
      if (completed) emit('resolved', batch[0]!.item.id);
      if (failure) error.value = failure;
    }
    busy.value = false;
  }
}
watch(() => [props.table, props.recordId, props.version], () => void load(), { immediate: true });
watch(() => [conflicts.value, busy.value, error.value, loading.value] as const, () => emit('state', conflicts.value.map(c => c.field), busy.value || loading.value || !!error.value || conflicts.value.length > 0), { immediate: true });
watch(() => [conflicts.value, resolved.value, numbers.value] as const, () => {
  const fields: Record<string, { number: number; resolved: boolean }> = {};
  for (const item of resolved.value) fields[item.field] = { number: numberOf(item.conflictId), resolved: true };
  for (const item of conflicts.value) fields[item.field] = { number: numberOf(item.conflictId), resolved: false };
  emit('field-status', fields);
}, { immediate: true, deep: true });
</script>
