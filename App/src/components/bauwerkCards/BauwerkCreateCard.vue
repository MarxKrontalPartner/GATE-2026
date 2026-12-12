<template>
  <div v-if="compact">
    <GateActionButton :disabled="!serverAvailable || saving" @click="openCreateNew()">Neues Bauwerk</GateActionButton>
    <p v-if="!serverAvailable" class="text-caption text-medium-emphasis mt-1">Nur online verfügbar</p>
  </div>
  <BauwerkCardBase v-else class="px-3 py-2" :hover="false">
    <v-card-title class="px-1">
      <span class="text-body-1 font-weight-regular text-secondary">Neues Bauwerk anlegen</span>
    </v-card-title>

    <GateActionButton :disabled="!serverAvailable || saving" @click="openCreateNew()">Neu</GateActionButton>
    <p v-if="!serverAvailable" class="text-caption text-medium-emphasis mt-1">Nur online verfügbar</p>

  </BauwerkCardBase>
  <DialogComponent class="gate-form" max-width="600" :show="showDialog" :persistent="saving" @update:modelValue="closeCreateNew()">
      <template #title>
        <span class="font-weight-regular text-secondary">Neues Bauwerk</span>
      </template>
      <template #text>
        <v-alert v-if="!serverAvailable" type="warning" variant="tonal" class="mb-3">
          Bauwerke können nur bei bestehender Serververbindung gespeichert werden.
        </v-alert>
        <v-alert v-if="formError" type="error" variant="tonal" class="mb-3">{{ formError }}</v-alert>
        <v-text-field
          class="text-secondary"
          v-model="bauwerkBezeichnung"
          label="Bauwerk Name"
          required
          :disabled="saving"
          @keyup.enter="addBauwerk()"
        />
        <v-autocomplete
          v-model="selectedProjekte"
          :items="projektList"
          :loading="loadingProjects"
          :disabled="saving || loadingProjects"
          :item-title="(projekt: IProjekt) => `${projekt.projektnummer} ${projekt.name}`"
          item-value="id"
          label="Projekte"
          chips
          closable-chips
          multiple
          hint="Projekte werden im Django-Admin gepflegt"
          persistent-hint
        />
        <GateActionButton v-if="!projectsReady && !loadingProjects" intent="secondary"
          :disabled="!serverAvailable || saving" @click="loadProjects()">Projekte erneut laden</GateActionButton>
        <v-alert v-if="similarBauwerke.length > 0" type="warning" variant="tonal" density="compact" class="mt-4">
          {{ similarBauwerke.length > 1 ? "Ähnliche Bauwerke vorhanden" : "Ähnliches Bauwerk vorhanden" }}
          <ul>
            <li v-for="bauwerk in similarBauwerke" :key="bauwerk.id">
              • <strong>{{ bauwerk.bezeichnung }}</strong>
            </li>
          </ul>
        </v-alert>
      </template>
      <template #actions>
        <GateActionButton intent="quiet" :disabled="saving" @click="closeCreateNew()">Abbrechen</GateActionButton>
        <GateActionButton :disabled="!serverAvailable || !projectsReady || loadingProjects || saving"
          :loading="saving" @click="addBauwerk()">Bauwerk hinzufügen</GateActionButton>
      </template>
    </DialogComponent>
</template>
<script setup lang="ts">
import { computed, ref, type Ref } from "vue";
import { createBauwerkOnline } from "@/services/bauwerkOnlineSaving";

import BauwerkCardBase from "./BauwerkCardBase.vue";
import { GateActionButton } from "@/components/common";
import { DialogComponent } from "@/components/dialogs";
import { useFeedbackStore } from "@/store/FeedbackStore";
import { apiConnector } from "@/utils/ApiConnector";
import { getErrorMessage } from "@/utils/errors";
import type { IBauwerk, IProjekt } from "@/types/apiInterfaces";
import { useBauwerkStore } from "@/store/BauwerkStore";


const props = withDefaults(defineProps<{ compact?: boolean; serverAvailable?: boolean }>(), {
  compact: false, serverAvailable: true,
});
const emit = defineEmits<{ created: [] }>();

const bauwerkStore = useBauwerkStore();
const projektList = ref<IProjekt[]>([]);


const feedbackStore = useFeedbackStore();

const showDialog: Ref<boolean> = ref(false);
const bauwerkBezeichnung: Ref<string> = ref("");
const selectedProjekte: Ref<number[]> = ref([]);
const similarBauwerke = computed(() => searchSimilar(bauwerkBezeichnung.value));

const saving = ref(false);
const loadingProjects = ref(false);
const projectsReady = ref(false);
const formError = ref('');

async function loadProjects() {
  if (loadingProjects.value || !props.serverAvailable) return;
  loadingProjects.value = true;
  projectsReady.value = false;
  formError.value = '';
  try {
    const projects = await apiConnector.getServerProjekte();
    if (!Array.isArray(projects)) throw new Error('Ungültige Projektliste.');
    projektList.value = projects.sort((a, b) => a.projektnummer.localeCompare(b.projektnummer, 'de', { numeric: true }));
    selectedProjekte.value = selectedProjekte.value.filter(id => projects.some(p => p.id === id));
    projectsReady.value = true;
  } catch (error) {
    formError.value = getErrorMessage(error, 'Projekte konnten nicht vom Server geladen werden.');
  } finally { loadingProjects.value = false; }
}

async function openCreateNew() {
  if (!props.serverAvailable || saving.value || loadingProjects.value) return;
  showDialog.value = true;
  await loadProjects();
}

const addBauwerk = async () => {
  if (saving.value || loadingProjects.value || !projectsReady.value || !props.serverAvailable) return;
  const name = bauwerkBezeichnung.value.trim();
  formError.value = '';
  if (!name) {
    formError.value = 'Bitte geben Sie einen Bauwerknamen ein.';
    return;
  }
  saving.value = true;
  try {
    // Django validates uniqueness against ALL server records, not only local copies.
    const result = await createBauwerkOnline(
      { bezeichnung: name, projekt: [...selectedProjekte.value] }, projektList.value,
    );
    if (result.localWarning) feedbackStore.addWarning(result.localWarning, 'Speichern');
    else feedbackStore.addSuccess(`Bauwerk „${result.record.bezeichnung}“ gespeichert.`, 'Speichern');
    // A committed server save must never be retried because refreshing the UI failed.
    saving.value = false;
    closeCreateNew();
    try { await bauwerkStore.setBauwerkList(); }
    catch (error) { feedbackStore.addWarning('Auf dem Server gespeichert. Die Bauwerksliste konnte nicht aktualisiert werden.', 'Speichern'); }
    emit('created');
  } catch (error) {
    // Keep the dialog and all inputs for correction/retry after a rejected POST.
    formError.value = getErrorMessage(error, 'Bauwerk konnte nicht gespeichert werden.');
  } finally { saving.value = false; }
};

function closeCreateNew() {
  if (saving.value) return;
  showDialog.value = false;
  bauwerkBezeichnung.value = '';
  selectedProjekte.value = [];
  projektList.value = [];
  projectsReady.value = false;
  formError.value = '';
}

function simplifyString(characters: string) {
  // replace all non space and non alphabetic characters
  let simplified = characters.trim().toLowerCase().replaceAll(/[^a-z\s]/g, "")
  // normalize spaces to single space
  simplified = simplified.replaceAll(/\s+/g, " ");
  return simplified.trim();  // single space to empty string
}

function splitAtSpaces(str: string) {
  return str.split(/\s+/);
}

function searchSimilar(bezeichnung: string): IBauwerk[] {
  /**
   * Searches for bauwerke with similar names based on the user's input.
   * Returns an array of matching bauwerke.
   * 
   * Uses a simple string similarity check:
   * 1. string is normalized to only include lowercase alphabetic characters and spaces.
   * 2. string is split into parts based on spaces.
   * 3. each part is compared with parts of existing bauwerke to find matches.
   * 
   * Basically matches full words instead of partial matches.
   * 
   * Example:
   *   > searchSimilar("Neues Bauwerk");
   *   match: "Anderes Bauwerk", "bauwerk"
   *   no match: "Brückenbauwerk", "Neue Brücke"
   */
  if (!bezeichnung) return [];

  const userInputParts = new Set(splitAtSpaces(simplifyString(bezeichnung)));

  const matchingBauwerke = bauwerkStore.bauwerke.filter(bauwerk => {
    const simplified = simplifyString(bauwerk.bezeichnung);
    const existingBauwerkParts = splitAtSpaces(simplified);
    return existingBauwerkParts.some(part => part && userInputParts.has(part));
  });
  return matchingBauwerke ?? [];
}
</script>
