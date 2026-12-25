# Tauri + Vue + TypeScript

This template should help get you started developing with Vue 3 and TypeScript in Vite. The template uses Vue 3 `<script setup>` SFCs, check out the [script setup docs](https://v3.vuejs.org/api/sfc-script-setup.html#sfc-script-setup) to learn more.

## .NET backend

The Tauri Rust host builds and loads configured .NET libraries in-process through `hostfxr` before creating the Tauri application. Set `base` and `outputBase` once in `tauri/dotnet-backend.json`, then list projects with paths relative to `base` (for example, `Example/Example.csproj`). Projects publish under `tauri/resources/backend/{name}/`. The Vue example calls `Example.Message(string? msg)` through a Tauri command and displays the managed result. Configure runtime package/version in `tauri/dotnet-runtime.json`.

- `pnpm backend:build` publishes the Example library for development.
- `pnpm tauri:dev` builds the library and runs the Tauri app with the CLR loaded.
- `pnpm tauri:build` builds the library and packages the configured .NET runtime.

Java/JVM hosting is deferred; this template currently supports the .NET/CLR path only.

## Recommended IDE Setup

- [VS Code](https://code.visualstudio.com/) + [Vue - Official](https://marketplace.visualstudio.com/items?itemName=Vue.volar) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)
