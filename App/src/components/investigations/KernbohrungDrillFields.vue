<template>
  <GateFormSection title="Bohrung" description="Messwerte der Bohrung – Zahlen manuell eingeben" :icon="mdiClipboardTextOutline">
    <v-row>
      <v-col cols="12" sm="6" lg="4" :class="conflictStatus?.durchmesser ? (conflictStatus.durchmesser.resolved ? 'conflict-field--resolved' : 'conflict-field--open') : undefined"><div v-if="conflictStatus?.durchmesser" class="conflict-field-caption" role="status">Konflikt {{ conflictStatus.durchmesser.number }} · {{ conflictStatus.durchmesser.resolved ? 'Gelöst' : 'Offen' }}</div><NumberField :model-value="draft.durchmesser" @update:model-value="draft.durchmesser = $event ?? null" label="Durchmesser" suffix="mm"
        min="0" variant="outlined" :readonly="!editing" /></v-col>
      <v-col cols="12" sm="6" lg="4" :class="conflictStatus?.bohrlaenge ? (conflictStatus.bohrlaenge.resolved ? 'conflict-field--resolved' : 'conflict-field--open') : undefined"><div v-if="conflictStatus?.bohrlaenge" class="conflict-field-caption" role="status">Konflikt {{ conflictStatus.bohrlaenge.number }} · {{ conflictStatus.bohrlaenge.resolved ? 'Gelöst' : 'Offen' }}</div><NumberField :model-value="draft.bohrlaenge" @update:model-value="draft.bohrlaenge = $event ?? null" label="Bohrlänge" suffix="mm"
        min="0" variant="outlined" :readonly="!editing" /></v-col>
      <v-col cols="12" sm="6" lg="4" :class="conflictStatus?.neigungswinkel ? (conflictStatus.neigungswinkel.resolved ? 'conflict-field--resolved' : 'conflict-field--open') : undefined"><div v-if="conflictStatus?.neigungswinkel" class="conflict-field-caption" role="status">Konflikt {{ conflictStatus.neigungswinkel.number }} · {{ conflictStatus.neigungswinkel.resolved ? 'Gelöst' : 'Offen' }}</div><NumberField :model-value="draft.neigungswinkel" @update:model-value="draft.neigungswinkel = $event ?? null" label="Neigungswinkel" suffix="°"
        variant="outlined" hint="zur Horizontalen" persistent-hint :readonly="!editing" /></v-col>
      <v-col cols="12" sm="6" :class="conflictStatus?.kuehlung ? (conflictStatus.kuehlung.resolved ? 'conflict-field--resolved' : 'conflict-field--open') : undefined"><div v-if="conflictStatus?.kuehlung" class="conflict-field-caption" role="status">Konflikt {{ conflictStatus.kuehlung.number }} · {{ conflictStatus.kuehlung.resolved ? 'Gelöst' : 'Offen' }}</div><ChoiceSelect :model-value="draft.kuehlung" @update:model-value="draft.kuehlung = $event ?? ''" label="Bohrverfahren / Kühlung"
        :items="kuehlungOptions" variant="outlined" :disabled="!editing" /></v-col>
      <v-col cols="12" sm="6" :class="conflictStatus?.verschlussmaterial ? (conflictStatus.verschlussmaterial.resolved ? 'conflict-field--resolved' : 'conflict-field--open') : undefined"><div v-if="conflictStatus?.verschlussmaterial" class="conflict-field-caption" role="status">Konflikt {{ conflictStatus.verschlussmaterial.number }} · {{ conflictStatus.verschlussmaterial.resolved ? 'Gelöst' : 'Offen' }}</div><v-text-field v-model="draft.verschlussmaterial" label="Verschlussmaterial"
        variant="outlined" :readonly="!editing" /></v-col>
      <v-col cols="12" sm="6" :class="conflictStatus?.bewehrungAngeschnitten ? (conflictStatus.bewehrungAngeschnitten.resolved ? 'conflict-field--resolved' : 'conflict-field--open') : undefined"><div v-if="conflictStatus?.bewehrungAngeschnitten" class="conflict-field-caption" role="status">Konflikt {{ conflictStatus.bewehrungAngeschnitten.number }} · {{ conflictStatus.bewehrungAngeschnitten.resolved ? 'Gelöst' : 'Offen' }}</div><v-checkbox v-model="draft.bewehrungAngeschnitten" label="Bewehrung angeschnitten"
        :disabled="!editing" color="primary" hide-details /></v-col>
      <v-col cols="12" sm="6" :class="conflictStatus?.kernVollstaendig ? (conflictStatus.kernVollstaendig.resolved ? 'conflict-field--resolved' : 'conflict-field--open') : undefined"><div v-if="conflictStatus?.kernVollstaendig" class="conflict-field-caption" role="status">Konflikt {{ conflictStatus.kernVollstaendig.number }} · {{ conflictStatus.kernVollstaendig.resolved ? 'Gelöst' : 'Offen' }}</div><v-checkbox v-model="draft.kernVollstaendig" label="Bohrkern vollständig"
        :disabled="!editing" color="primary" hide-details /></v-col>
    </v-row>
  </GateFormSection>
</template>
<script setup lang="ts">
import { mdiClipboardTextOutline } from '@mdi/js';
import GateFormSection from './GateFormSection.vue';
import NumberField from '@/components/bwd/NumberField.vue';
import ChoiceSelect, { type ChoiceOption } from '@/components/bwd/ChoiceSelect.vue';
import type { KernbohrungDraft } from '@/types/kernbohrung';
defineProps<{ conflictStatus?: Record<string, { number: number; resolved: boolean }>; draft: KernbohrungDraft; editing: boolean }>();
const kuehlungOptions: ChoiceOption[] = [
  { value: 'nass', title: 'Nassbohrung' },
  { value: 'trocken', title: 'Trockenbohrung' },
];
</script>
