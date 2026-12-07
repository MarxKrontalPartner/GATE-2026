<template>
  <v-card v-if="conflicts.length || resolved.length || error" variant="outlined" class="conflict-panel">
    <v-card-title class="conflict-panel-title">Konflikte lösen</v-card-title>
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
  </v-card>
</template>
<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { isTauri } from '@tauri-apps/api/core';
import { listConflicts, resolveConflict } from '@/services/syncService';
import type { SyncConflict, ConflictChoice } from '@/services/syncService';
import './SyncConflictNotice.styles.scss';
const props = defineProps<{table: string; recordId: number | string | null | undefined; version?: unknown; disabled?: boolean}>();
const emit = defineEmits<{(e: 'field-status', fields: Record<string, { number: number; resolved: boolean }>): void; (e: 'state', fields: string[], blocked: boolean): void; (e: 'resolved', id: number): void}>();
const conflicts = ref<SyncConflict[]>([]);
const resolved = ref<SyncConflict[]>([]);
const numbers = ref<Record<string, number>>({});
const numberOf = (id: string) => numbers.value[id] ?? 0;
const activeId = ref('');
const choice = ref<ConflictChoice | null>(null);
const busy = ref(false);
const error = ref('');
const active = computed(() => conflicts.value.find(c => c.conflictId === activeId.value));
const total = computed(() => conflicts.value.length + resolved.value.length);
let request = 0;
let context = '';
const FIELD_LABELS: Record<string, string> = {
  hammertyp: 'Hammertyp', schlagrichtung: 'Schlagrichtung',
  oberflaecheGeschliffen: 'Oberfläche geschliffen', kalibriertAm: 'Kalibriert am',
  messreihe: 'Messreihe', medianRueckprallwert: 'Median Rückprallwert',
  datum: 'Datum', zeit: 'Zeit', bemerkung: 'Bemerkung',
  lufttemperatur: 'Lufttemperatur', luftfeuchte: 'Luftfeuchte', abgeschlossen: 'Abgeschlossen',
  untersuchungsstelle: 'Untersuchungsstelle', projekt: 'Projekt', bauwerk: 'Bauwerk',
  is_deleted: 'Gelöscht',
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
  druckfestigkeit: 'Druckfestigkeit', bruchbild: 'Bruchbild',
};
const fieldLabel = (field: string) => FIELD_LABELS[field] ?? field;

const units: Record<string, string> = { lufttemperatur: "°C", luftfeuchte: "%", durchmesser: "mm", bohrlaenge: "mm", neigungswinkel: "°" };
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
  if (key !== context) { context = key; numbers.value = {}; resolved.value = []; conflicts.value = []; select(''); }
  error.value = '';
  if (!isTauri() || !Number.isSafeInteger(id) || id <= 0) { conflicts.value = []; return; }
  try {
    const all = await listConflicts();
    if (token !== request) return;
    conflicts.value = all.filter(c => c.table === props.table && c.id === id);
    for (const item of conflicts.value) {
      if (!numberOf(item.conflictId)) numbers.value[item.conflictId] = Object.keys(numbers.value).length + 1;
    }
    resolved.value = resolved.value.filter(r => !conflicts.value.some(c => c.field === r.field));
    select(conflicts.value.find(c => c.conflictId === activeId.value)?.conflictId ?? conflicts.value[0]?.conflictId ?? '');
  } catch (cause) { if (token === request) error.value = `Konflikte konnten nicht geladen werden: ${String(cause)}`; }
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
watch(() => [props.table, props.recordId, props.version], () => void load(), { immediate: true });
watch(() => [conflicts.value, busy.value, error.value] as const, () => emit('state', conflicts.value.map(c => c.field), busy.value || !!error.value || conflicts.value.length > 0), { immediate: true });
watch(() => [conflicts.value, resolved.value, numbers.value] as const, () => {
  const fields: Record<string, { number: number; resolved: boolean }> = {};
  for (const item of resolved.value) fields[item.field] = { number: numberOf(item.conflictId), resolved: true };
  for (const item of conflicts.value) fields[item.field] = { number: numberOf(item.conflictId), resolved: false };
  emit('field-status', fields);
}, { immediate: true, deep: true });
</script>
