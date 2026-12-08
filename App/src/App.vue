<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue';
import LoginView from '@/views/LoginView.vue';
import { startSessionMonitor } from '@/services/sessionMonitor';
import { sessionLocked } from '@/services/sessionLock';
import { RouterView, useRoute } from 'vue-router';
import TopBar from './components/TopBar.vue';
import { useBauwerkStore } from '@/store/BauwerkStore';
import { useDrawerStore } from '@/store/sideDrawerStore';


const drawerStore = useDrawerStore();
const route = useRoute();

// A little bit of a dirty workaround to ensure a router beforeResolve hook 
// inside the store is completely set up before the store is used in any RouterView for the first time.
// Without this, the router hook might not be triggered when the page, thats initially loaded,
// is inside a bauwerk, resulting in some errors.
useBauwerkStore();
let stopSessionMonitor: (() => void) | undefined;

onMounted(() => {
  stopSessionMonitor = startSessionMonitor({
    isActive: () =>
      typeof route.name === 'string' && route.name !== 'login',
    isLocked: () => sessionLocked.value,
    onExpired: () => {
      sessionLocked.value = true;
    },
    onRenewed: () => {
      sessionLocked.value = false;
    },
  });
});

onUnmounted(() => {
  stopSessionMonitor?.();
});
</script>

<template>
  <v-app>
    <TopBar
      v-if="route.name !== 'login'"
      :toggleDrawer="drawerStore.toggleDrawer"
    />

    <component
      v-if="route.name !== 'login'"
      :is="drawerStore.drawerComponent"
      v-model="drawerStore.showDrawer"
    />

    <v-main>
      <RouterView />
    </v-main>

    <v-dialog
      :model-value="sessionLocked && route.name !== 'login'"
      persistent
      fullscreen
      :transition="false"
    >
      <v-card rounded="0">
        <v-alert type="warning" variant="tonal">
          Ihre Sitzung ist abgelaufen. Bitte melden Sie sich erneut an.
          Die geöffnete Seite bleibt währenddessen erhalten.
        </v-alert>

        <LoginView
          embedded
          @authenticated="sessionLocked = false"
        />
      </v-card>
    </v-dialog>
  </v-app>
</template>
