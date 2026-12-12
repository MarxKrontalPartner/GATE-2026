<template>

    <v-autocomplete v-model="model" :items="materials" label="Material" item-title="name" :variant="props.variant"
        item-value="id" chips multiple :disabled="!props.enabled || loadingCatalogue" :density="props.density" :hide-details="props.hideDetails">
        <template v-slot:append-item>
            <div style="text-align: center;">
                <v-btn color="primary" :disabled="!props.enabled || !serverAvailable || loadingCatalogue" @click="openAddMaterial">+</v-btn>
                <div v-if="!serverAvailable" class="text-caption">Neue Materialien können nur online angelegt werden.</div>
            </div>
        </template>
    </v-autocomplete>
    <v-alert v-if="!loadingCatalogue && invalidSelection.length" type="warning" variant="tonal" density="compact">
      Ausgewählte Material-ID(s) {{ invalidSelection.join(', ') }} sind in der aktuellen Auswahl nicht verfügbar.
      Bitte entfernen und gültiges Material auswählen. Gespeicherte Daten werden nicht automatisch geändert.
      <v-btn v-if="props.enabled" size="small" variant="text" @click="removeUnavailable">Aus Auswahl entfernen</v-btn>
    </v-alert>
    <v-alert v-if="catalogueError" type="warning" variant="tonal" density="compact">{{ catalogueError }}</v-alert>

    <v-dialog v-model="showAddMaterialDialog" max-width="500px" :persistent="savingMaterial">
        <v-card>
            <v-card-title>
                <span class="headline">Neues Material Hinzufügen</span>
            </v-card-title>
            <v-card-text>
                <v-alert v-if="materialError" type="error" variant="tonal">{{ materialError }}</v-alert>
                <v-text-field v-if="!recoveryMode" v-model="newMaterial.name" label="Name" :disabled="savingMaterial"></v-text-field>
                <v-text-field v-if="!recoveryMode" v-model="newMaterial.beschreibung" label="Beschreibung" :disabled="savingMaterial"></v-text-field>
                <template v-if="recoveryMode">
                  <v-text-field v-model.number="recoveryId" type="number" min="1" label="Bereits gespeicherte Server-ID" />
                  <p class="text-caption">Keine neue Anlage. Unbenutzte lokale ID-Kollisionen werden vor der Übernahme gesichert; verknüpfte oder geänderte Datensätze bleiben geschützt.</p>
                </template>
                <v-btn v-if="!recoveryMode" variant="text" :disabled="savingMaterial" @click="recoveryMode = true">Vorhandenes Servermaterial übernehmen</v-btn>
                <v-btn v-else-if="!serverAlreadySaved" variant="text" :disabled="savingMaterial" @click="recoveryMode = false">Neues Material anlegen</v-btn>
            </v-card-text>
            <v-card-actions>
                <v-spacer></v-spacer>
                <v-btn color="blue darken-1"  @click="showAddMaterialDialog = false" :disabled="savingMaterial">Abbrechen</v-btn>
                <v-btn color="blue darken-1"  @click="addMaterial" :loading="savingMaterial" :disabled="savingMaterial || loadingCatalogue || !serverAvailable || (recoveryMode ? !(Number.isSafeInteger(Number(recoveryId)) && Number(recoveryId) > 0) : serverAlreadySaved || !newMaterial.name.trim())">{{ recoveryMode ? 'Übernehmen' : 'Hinzufügen' }}</v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

</template>

<script setup lang="ts">
import { apiConnector } from '@/utils/ApiConnector';
import { ref, computed, watch, onMounted, onUnmounted, type PropType } from 'vue';
import type { Material } from '@/types/Material';
import { localMode } from '@/repositories/localDomainRepository';
import { isServerOnline } from '@/services/connectivity';
import { getErrorMessage, ServerSavedLocalMirrorError } from '@/utils/errors';

const model = defineModel<any>()

/**
 * @type {{ enabled: boolean }}
 */
const props = defineProps(
    {
        enabled: Boolean,
        localOnly: { type: Boolean, default: false },
        variant: {
            type: String as () => 'outlined' | 'filled' | 'solo' | 'solo-inverted' | 'solo-filled' | 'plain' | 'underlined',
            default: 'filled'
        },
        density: {
            type: String as () => 'default' | 'comfortable' | 'compact',
            default: 'default'
        },
        hideDetails: {
            type: [Boolean, String] as PropType<boolean | 'auto'>,
            default: false
        }
    }
);


const materials = ref<Material[]>([]);


const showAddMaterialDialog = ref(false);
const newMaterial = ref({
    name: '',
    beschreibung: ''
});

const serverAvailable = ref(!localMode());
const catalogueError = ref('');
const materialError = ref('');
const savingMaterial = ref(false);
const serverAlreadySaved = ref(false);
const recoveryMode = ref(false);
const recoveryId = ref<number | null>(null);
const loadingCatalogue = ref(false);
const invalidSelection = computed<number[]>(() => Array.isArray(model.value) ? model.value.filter((id: number) => !materials.value.some(m => m.id === id)) : []);
function removeUnavailable() {
    if (Array.isArray(model.value)) model.value = model.value.filter((id: number) => !invalidSelection.value.includes(id));
}
let poll: ReturnType<typeof setInterval> | undefined;
let disposed = false;
async function checkConnection(forceCatalogue = false) {
    if (loadingCatalogue.value || savingMaterial.value || disposed) return;
    loadingCatalogue.value = true;
    catalogueError.value = '';
    try {
        const wasOnline = serverAvailable.value;
        serverAvailable.value = !localMode() || await isServerOnline(true);
        if (!forceCatalogue && wasOnline === serverAvailable.value) return;
        if (localMode() && (!serverAvailable.value || props.localOnly)) {
            materials.value = await apiConnector.getXResourceList<Material>('bwd', 'Material');
        } else {
            // Do not display stale offline-only catalogue IDs as online choices.
            const previous = materials.value;
            materials.value = await apiConnector.refreshMaterialCatalogue<Material>(ids => {
                if (ids.length) catalogueError.value = `Material-ID-Kollision(en): ${ids.join(', ')}. Nur bestätigte Servermaterialien sind auswählbar.`;
            });
            // An ID can be reused by an old local catalogue. Never silently
            // change the meaning of an already selected draft value.
            if (props.enabled && Array.isArray(model.value)) {
                const changed = previous.filter(old => materials.value.some(row => row.id === old.id && (row.name !== old.name || row.beschreibung !== old.beschreibung))).map(row => row.id);
                if (model.value.some((id: number) => changed.includes(id))) {
                    model.value = model.value.filter((id: number) => !changed.includes(id));
                    catalogueError.value = 'Materialdaten haben sich geändert. Bitte das gewünschte Material erneut auswählen.';
                }
            }
        }
    } catch (error) {
        materials.value = [];
        catalogueError.value = getErrorMessage(error, 'Materialliste konnte nicht aktualisiert werden.');
    } finally { loadingCatalogue.value = false; }
}
onMounted(() => {
    void checkConnection(true);
    poll = setInterval(() => void checkConnection(true), 15000);
});
onUnmounted(() => { disposed = true; if (poll) clearInterval(poll); });
watch(() => props.localOnly, () => { void checkConnection(true); });
watch(() => props.enabled, enabled => { if (enabled) void checkConnection(true); });
async function openAddMaterial() {
    await checkConnection();
    if (!props.enabled || !serverAvailable.value) return;
    materialError.value = '';
    showAddMaterialDialog.value = true;
}
async function addMaterial() {
    if (savingMaterial.value || loadingCatalogue.value || !props.enabled || (recoveryMode.value ? !(Number.isSafeInteger(Number(recoveryId.value)) && Number(recoveryId.value) > 0) : serverAlreadySaved.value || !newMaterial.value.name.trim())) return;
    materialError.value = '';
    savingMaterial.value = true;
    try {
        serverAvailable.value = !localMode() || await isServerOnline(true);
        if (!serverAvailable.value) throw new Error('Neue Materialien können nur online angelegt werden.');
        const previous = localMode() ? await apiConnector.getXResourceList<Material>('bwd', 'Material') : materials.value;
        const added: Material = recoveryMode.value
            ? await apiConnector.recoverServerChild<Material>('Material', Number(recoveryId.value))
            : await apiConnector.postxResource('bwd', 'Material', { ...newMaterial.value, name: newMaterial.value.name.trim() });
        const old = previous.find(m => m.id === added.id);
        if (old && (old.name !== added.name || old.beschreibung !== added.beschreibung) && Array.isArray(model.value) && model.value.includes(added.id)) {
            model.value = model.value.filter((id: number) => id !== added.id);
            catalogueError.value = 'Die bisherige lokale Material-ID wurde neu zugeordnet. Bitte das gewünschte Material bewusst neu auswählen.';
        }
        materials.value = [...materials.value.filter(m => m.id !== added.id), added];
        serverAlreadySaved.value = false;
        recoveryMode.value = false;
        recoveryId.value = null;
        showAddMaterialDialog.value = false;
        newMaterial.value = { name: '', beschreibung: '' };
    } catch (error) {
        if (error instanceof ServerSavedLocalMirrorError) {
            serverAlreadySaved.value = true;
            recoveryMode.value = true;
            recoveryId.value = Number(error.id);
        }
        materialError.value = getErrorMessage(error, 'Material konnte nicht gespeichert werden.');
    } finally { savingMaterial.value = false; }
}
</script>