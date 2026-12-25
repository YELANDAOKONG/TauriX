<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

const message = ref("");
const response = ref<string | null>(null);
const errorMessage = ref("");
const counter = ref(0);
const progress = ref<string | null>(null);
const streamId = ref<string | null>(null);
const events = ref<string[]>([]);
const pending = new Map<string, (frame: BridgeFrame) => void>();
let nextId = 0;
let unlisten: UnlistenFn | undefined;
let resolveListener: (() => void) | undefined;
let rejectListener: ((error: unknown) => void) | undefined;
const listenerReady = new Promise<void>((resolve, reject) => {
  resolveListener = resolve;
  rejectListener = reject;
});

interface BridgeFrame {
  type: string;
  id?: string;
  method?: string;
  sequence?: number;
  result?: { message?: string };
  error?: { message?: string };
  params?: { value?: number; completed?: number; total?: number };
}

onMounted(() => {
  void listen<BridgeFrame>("dotnet-bridge-frame", ({ payload }) => {
    if (payload.type === "response" && payload.id) {
      const resolve = pending.get(payload.id);
      if (resolve) {
        resolve(payload);
      } else if (payload.id === streamId.value && payload.error) {
        progress.value = payload.error.message ?? "Stream failed";
        streamId.value = null;
      }
      pending.delete(payload.id);
      return;
    }

    if (payload.type === "event" && payload.method === "example.counter.changed") {
      counter.value = payload.params?.value ?? counter.value;
      addEvent(`Backend counter changed to ${counter.value}`);
      return;
    }

    if (payload.type === "event" && payload.method === "example.progress") {
      progress.value = `${payload.params?.completed ?? 0} / ${payload.params?.total ?? 0}`;
      return;
    }

    if (payload.type === "stream_end" && payload.id === streamId.value) {
      streamId.value = null;
    }
  }).then((stop) => {
    unlisten = stop;
    resolveListener?.();
  }).catch((error: unknown) => {
    rejectListener?.(error);
  });
});

onUnmounted(() => unlisten?.());

async function sendMessage() {
  errorMessage.value = "";
  response.value = null;
  try {
    const reply = await request("example.message", { msg: message.value });
    response.value = reply.result?.message ?? "";
  } catch (error) {
    errorMessage.value = String(error);
  }
}

async function request(method: string, params: Record<string, unknown>): Promise<BridgeFrame> {
  await listenerReady;
  const id = `request-${++nextId}`;
  const reply = new Promise<BridgeFrame>((resolve, reject) => {
    const timeout = window.setTimeout(() => {
      pending.delete(id);
      reject(new Error("Timed out waiting for the .NET response."));
    }, 10_000);
    pending.set(id, (frame) => {
      window.clearTimeout(timeout);
      if (frame.error) reject(new Error(frame.error.message));
      else resolve(frame);
    });
  });

  try {
    await invoke("bridge_send", {
      frame: { version: 0, type: "request", id, method, params }
    });
  } catch (error) {
    pending.delete(id);
    throw error;
  }
  return reply;
}

async function incrementCounter() {
  try {
    await listenerReady;
    await invoke("bridge_send", {
      frame: { version: 0, type: "notification", method: "example.counter.increment", params: {} }
    });
  } catch (error) {
    errorMessage.value = String(error);
  }
}

async function startProgress() {
  try {
    await listenerReady;
    const id = `stream-${++nextId}`;
    streamId.value = id;
    progress.value = "Starting…";
    await invoke("bridge_send", {
      frame: { version: 0, type: "stream", id, method: "example.progress", params: { steps: 20 } }
    });
  } catch (error) {
    streamId.value = null;
    errorMessage.value = String(error);
  }
}

async function cancelProgress() {
  if (!streamId.value) return;
  const id = streamId.value;
  try {
    await invoke("bridge_send", { frame: { version: 0, type: "cancel", id } });
    streamId.value = null;
    progress.value = "Cancelled";
  } catch (error) {
    errorMessage.value = String(error);
  }
}

function addEvent(message: string) {
  events.value = [message, ...events.value].slice(0, 5);
}
</script>

<template>
  <main class="container">
    <h1>Tauri + .NET Bridge</h1>
    <p>Request/response, streaming events, and client notifications over the in-process bridge.</p>

    <section>
      <h2>Request / response</h2>
      <form class="row" @submit.prevent="sendMessage">
        <input id="message-input" v-model="message" placeholder="Enter a message..." />
        <button type="submit">Send request</button>
      </form>
      <br />
      <p v-if="response !== null" role="status">{{ response }}</p>
    </section>

    <section>
      <h2>Backend stream</h2>
      <div class="row">
        <button type="button" :disabled="streamId !== null" @click="startProgress">Start progress stream</button>
        <button type="button" :disabled="streamId === null" @click="cancelProgress">Cancel</button>
      </div>
      <br />
      <p v-if="progress !== null" role="status">{{ progress }}</p>
    </section>

    <section>
      <h2>Bidirectional messages</h2>
      <p>Counter: {{ counter }}</p>
      <button type="button" @click="incrementCounter">Send notification to .NET</button>
      <br />
      <ul aria-live="polite">
        <li v-for="event in events" :key="event">{{ event }}</li>
      </ul>
    </section>

    <p v-if="errorMessage" role="alert">{{ errorMessage }}</p>
  </main>
</template>

<style>
:root {
  font-family: Inter, Avenir, Helvetica, Arial, sans-serif;
  font-size: 16px;
  line-height: 24px;
  font-weight: 400;

  color: #0f0f0f;
  background-color: #f6f6f6;

  font-synthesis: none;
  text-rendering: optimizeLegibility;
  -webkit-font-smoothing: antialiased;
  -moz-osx-font-smoothing: grayscale;
  -webkit-text-size-adjust: 100%;
}

.container {
  max-width: 760px;
  margin: 0 auto;
  padding: 32px 24px;
  display: flex;
  flex-direction: column;
  gap: 18px;
}

.row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

section {
  padding: 16px;
  border: 1px solid #d8d8d8;
  border-radius: 8px;
}

h1,
h2,
p {
  margin-top: 0;
}

input,
button {
  border-radius: 6px;
  border: 1px solid #c8c8c8;
  padding: 0.6em 1.2em;
  font-size: 1em;
  font-weight: 500;
  font-family: inherit;
  color: #0f0f0f;
  background-color: #ffffff;
  transition: border-color 0.25s;
  box-shadow: 0 2px 2px rgba(0, 0, 0, 0.2);
}

button {
  cursor: pointer;
}

button:hover {
  border-color: #396cd8;
}
button:active {
  border-color: #396cd8;
  background-color: #e8e8e8;
}

input {
  min-width: 220px;
  flex: 1;
}

@media (prefers-color-scheme: dark) {
  :root {
    color: #f6f6f6;
    background-color: #2f2f2f;
  }

  a:hover {
    color: #24c8db;
  }

  input,
  button {
    color: #ffffff;
    background-color: #0f0f0f98;
    border-color: #555555;
  }
  section {
    border-color: #555555;
  }
  button:active {
    background-color: #0f0f0f69;
  }
}

</style>