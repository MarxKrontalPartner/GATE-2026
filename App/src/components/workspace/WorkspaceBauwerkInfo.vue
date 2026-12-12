<template>
  <v-card class="gate-card gate-workspace-info" variant="flat">
    <v-card-title class="d-flex align-center flex-wrap ga-2">
      Bauwerksdaten
      <v-spacer />
      <GateActionButton intent="secondary" :prepend-icon="mdiPencil" :disabled="!serverAvailable || loading || saving"
        :loading="loading" @click="openEdit">Bearbeiten</GateActionButton>
    </v-card-title>
    <v-card-text>
      <v-alert v-if="notice" :type="noticeType" variant="tonal" density="compact" class="mb-3">{{ notice }}</v-alert>
      <p v-if="!serverAvailable" class="text-caption text-medium-emphasis mb-2">Bauwerke können nur online bearbeitet werden.</p>
      <dl class="gate-workspace-facts">
        <div><dt>Bauwerksnummer</dt><dd>{{ bauwerk.bauwerksnummer || 'Nicht angegeben' }}</dd></div>
        <div><dt>Straße</dt><dd>{{ bauwerk.strasse || 'Nicht angegeben' }}</dd></div>
        <div><dt>Bauwerkstyp</dt><dd>{{ bauwerk.bauwerkstyp || 'Nicht angegeben' }}</dd></div>
        <div><dt>Bauweise</dt><dd>{{ bauwerk.bauweise || 'Nicht angegeben' }}</dd></div>
        <div v-if="bauwerk.beschreibung" class="gate-workspace-facts__wide">
          <dt>Beschreibung</dt><dd>{{ bauwerk.beschreibung }}</dd>
        </div>
        <div v-if="bauwerk.bemerkung" class="gate-workspace-facts__wide">
          <dt>Bemerkung</dt><dd>{{ bauwerk.bemerkung }}</dd>
        </div>
      </dl>
    </v-card-text>
  </v-card>
  <v-dialog v-model="show" max-width="680" :persistent="saving">
    <v-card class="gate-card gate-form" v-if="draft">
      <v-card-title>Bauwerk bearbeiten</v-card-title>
      <v-card-text>
        <v-alert v-if="formError" type="error" variant="tonal" class="mb-3">{{ formError }}</v-alert>
        <v-alert v-if="!serverAvailable" type="warning" variant="tonal" class="mb-3">Server nicht verfügbar. Eingaben bleiben erhalten.</v-alert>
        <v-text-field v-model="draft.bezeichnung" label="Bezeichnung *" maxlength="100" :disabled="saving" variant="outlined" />
        <v-row>
          <v-col cols="12" sm="6"><v-text-field v-model="draft.bauwerksnummer" label="Bauwerksnummer" maxlength="100" variant="outlined" :disabled="saving" /></v-col>
          <v-col cols="12" sm="6"><v-text-field v-model="draft.strasse" label="Straße" maxlength="100" variant="outlined" :disabled="saving" /></v-col>
          <v-col cols="12" sm="6"><v-text-field v-model="draft.bauwerkstyp" label="Bauwerkstyp" maxlength="100" variant="outlined" :disabled="saving" /></v-col>
          <v-col cols="12" sm="6"><v-select v-model="draft.bauweise" :items="bauweisen" label="Bauweise" variant="outlined" :disabled="saving" /></v-col>
        </v-row>
        <v-textarea v-model="draft.beschreibung" label="Beschreibung" rows="2" auto-grow variant="outlined" :disabled="saving" />
        <v-textarea v-model="draft.bemerkung" label="Bemerkung" rows="2" auto-grow variant="outlined" :disabled="saving" />
        <v-checkbox v-model="draft.archived" label="Archiviert" :disabled="saving" />
        <p class="text-caption">Projektzuordnungen und Untersuchungen bleiben unverändert.</p>
      </v-card-text>
      <v-card-actions class="flex-wrap ga-2">
        <v-spacer />
        <GateActionButton intent="quiet" :disabled="saving" @click="show = false">Abbrechen</GateActionButton>
        <GateActionButton :disabled="saving || !serverAvailable || !draft.bezeichnung.trim()" :loading="saving" @click="saveEdit">Speichern</GateActionButton>
      </v-card-actions>
    </v-card>
  </v-dialog>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue';
import { mdiPencil } from '@mdi/js';
import type { IBauwerk, Bauweise } from '@/types/apiInterfaces';
import { GateActionButton } from '@/components/common';
import { useDashboardStore } from '@/store/DashboardStore';
import { loadBauwerkForEdit, editBauwerkOnline, type BauwerkEdit } from '@/services/bauwerkOnlineSaving';
import { getErrorMessage } from '@/utils/errors';
const props = defineProps<{ bauwerk: IBauwerk }>();
const emit = defineEmits<{ saved: [warning: string | null] }>();
const dashboard = useDashboardStore();
const serverAvailable = computed(() => dashboard.serverState === 'available');
const show = ref(false);
const loading = ref(false);
const saving = ref(false);
const original = ref<IBauwerk | null>(null);
const draft = ref<BauwerkEdit | null>(null);
const notice = ref('');
const noticeType = ref<'success' | 'warning' | 'error'>('success');
const formError = ref('');
const bauweisen: { title: string; value: Bauweise }[] = [
  { title: 'Nicht angegeben', value: '' }, ...(['Holz', 'Stahl', 'Stahlbeton', 'Stahlverbund', 'Naturstein', 'Spannbeton'] as Bauweise[]).map(value => ({ title: value, value })),
];
async function openEdit() {
  if (!serverAvailable.value || loading.value || saving.value) return;
  notice.value = ''; formError.value = ''; loading.value = true;
  try {
    const current = await loadBauwerkForEdit(props.bauwerk);
    original.value = { ...current, projekt: [...current.projekt] };
    draft.value = { bezeichnung: current.bezeichnung, bauwerksnummer: current.bauwerksnummer ?? '',
      strasse: current.strasse ?? '', bauwerkstyp: current.bauwerkstyp ?? '', bauweise: current.bauweise ?? '',
      beschreibung: current.beschreibung ?? '', bemerkung: current.bemerkung ?? '', archived: current.archived };
    show.value = true;
  } catch (error) { noticeType.value = 'error'; notice.value = getErrorMessage(error, 'Bauwerk konnte nicht geladen werden.'); }
  finally { loading.value = false; }
}
async function saveEdit() {
  if (!serverAvailable.value || saving.value || !original.value || !draft.value) return;
  saving.value = true; formError.value = '';
  try {
    const result = await editBauwerkOnline(original.value, { ...draft.value });
    show.value = false;
    noticeType.value = result.localWarning ? 'warning' : 'success';
    notice.value = result.localWarning ?? 'Bauwerk online gespeichert und lokal bestätigt.';
    emit('saved', result.localWarning);
  } catch (error) { formError.value = getErrorMessage(error, 'Bauwerk konnte nicht gespeichert werden.'); }
  finally { saving.value = false; }
}
</script>
