<template>
  <v-row v-if="conflicts.length">
    <v-col cols="12" md="12">
      <v-alert type="warning" variant="tonal" border="start">
        <div class="text-subtitle-1 mb-1">Konflikt beim Synchronisieren{{ subject ? `: ${subject}` : '' }}</div>
        <div class="mb-2">
          Diese Felder wurden auf dem Server geändert, während Sie offline gearbeitet haben.
          Mit „Serverwert als Basis übernehmen“ wird Ihr Wert beim nächsten Synchronisieren
          gegen den neuen Serverwert gespeichert. Möchten Sie den Serverwert behalten, tragen
          Sie ihn zuerst ins Feld ein und speichern.
        </div>
        <v-table density="compact">
          <thead>
            <tr><th>Feld</th><th>Neuer Serverwert</th><th>Ihr Wert</th><th></th></tr>
          </thead>
          <tbody>
            <tr v-for="row in conflicts" :key="row.conflictId">
              <td>{{ fieldLabel(row.field) }}</td>
              <td>{{ formatValue(row.serverValue) }}</td>
              <td>{{ formatValue(row.newValue) }}</td>
              <td class="text-right">
                <v-btn size="small" variant="flat" color="warning" :loading="busy === row.conflictId"
                  :disabled="busy !== null" @click="takeServerBase(row.conflictId)">
                  Serverwert als Basis übernehmen
                </v-btn>
              </td>
            </tr>
          </tbody>
        </v-table>
      </v-alert>
    </v-col>
  </v-row>
</template>

<script setup lang="ts">
/*
  Shows the open sync conflicts (client_sync_conflicts) of one record at the
  bottom of its form: the conflicting fields with the new server value and the
  local value. Only the button moves a field's base to the server value
  (sync_resolve_conflict); saving the form does not.
*/
import { ref, watch } from 'vue';
import { isTauri } from '@tauri-apps/api/core';
import { listConflicts, resolveConflict } from '@/services/syncService';

interface FieldConflict { conflictId: string; field: string; serverValue: unknown; newValue: unknown }

const props = defineProps<{
  /** Table of the record, e.g. "bauwerksdiagnostik_rueckprallhammer". */
  table: string;
  recordId: number | string | null | undefined;
  /** Name shown in the title when a page has several records, e.g. photos. */
  subject?: string;
  /** Changes whenever the form loads or saves the record, to reload the conflicts. */
  version?: unknown;
}>();

const emit = defineEmits<{ (e: 'resolved'): void }>();

const conflicts = ref<FieldConflict[]>([]);
const busy = ref<string | null>(null);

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

function formatValue(value: unknown): string {
  if (value === null || value === undefined || value === '') return '–';
  if (typeof value === 'boolean') return value ? 'Ja' : 'Nein';
  if (Array.isArray(value)) return value.map((v) => (v && typeof v === 'object' ? JSON.stringify(v) : String(v))).join(', ');
  if (typeof value === 'object') return JSON.stringify(value);
  return String(value);
}

async function load() {
  const id = Number(props.recordId);
  if (!isTauri() || !Number.isSafeInteger(id) || id <= 0) {
    conflicts.value = [];
    return;
  }
  try {
    const all = await listConflicts() as Array<Record<string, unknown>>;
    conflicts.value = all
      .filter((c) => c.table === props.table && Number(c.id) === id)
      .map((c) => ({
        conflictId: String(c.conflictId), field: String(c.field),
        serverValue: c.serverValue, newValue: c.newValue,
      }));
  } catch (error) {
    console.warn('Konflikte konnten nicht geladen werden', error);
    conflicts.value = [];
  }
}

async function takeServerBase(conflictId: string) {
  busy.value = conflictId;
  try {
    await resolveConflict(conflictId);
    emit('resolved');
  } catch (error) {
    console.warn('Konflikt konnte nicht aufgelöst werden', error);
  } finally {
    busy.value = null;
    await load();
  }
}

watch(() => [props.table, props.recordId, props.version], () => void load(), { immediate: true });
</script>
