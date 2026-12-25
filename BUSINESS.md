# Business Overview

## Project goal

This repository is a desktop application template for developers. It combines Tauri as the desktop host, Vue/TypeScript for the user interface, and a full .NET CLR embedded in the Tauri Rust host. The intent is to let developers implement substantial application logic in .NET instead of putting that logic in the frontend or running a separate backend service.

Target runtime structure:

```text
Vue / TypeScript (WebView UI)
        │ Tauri commands / events
        ▼
Rust (desktop host, runtime lifecycle, native bridge)
        │ in-process hostfxr / CLR calls
        ▼
One or more .NET projects (application logic)
```

Rust hosts Tauri and CLR; it is not a separate business backend service. Tauri and CLR run in the same operating-system process. The template does not depend on launching a standalone .NET server for communication.

## Intended use

Developers start from this template when they want to:

- Build the user interface with Vue/TypeScript.
- Implement complex application logic in .NET with the full CLR, including reflection, assembly loading, and dynamic capabilities.
- Distribute the CLR runtime files with the desktop application.
- Build one or more .NET projects as part of development and release workflows.
- Call backend logic from the frontend through the application's Tauri boundary.

## Responsibility boundaries

### Frontend

The frontend renders the interface, collects user input, and presents results. It requests operations through Tauri commands/events. It does not own complex domain logic or start the CLR directly.

### Rust / Tauri host

The Rust host locates the bundled runtime and starts the CLR through `hostfxr` before initializing the Tauri UI. It owns the CLR and managed-assembly lifecycle. Tauri commands form the bridge between the frontend and managed logic; they should not become a second home for business rules.

### .NET backend

.NET projects own application rules and computation. They are built as ordinary framework-dependent managed assemblies, not as self-contained applications. The already-running CLR loads those assemblies in-process; they are not launched as a separate service.

## Runtime and project configuration

Developers select the runtime version and package in `tauri/dotnet-runtime.json`. The available package choices are:

- `runtime`: .NET Runtime.
- `aspnetcore`: ASP.NET Core Runtime.
- `sdk`: .NET SDK.

The selected package is optional configuration and does not change the hostfxr mechanism used to start CLR in-process. The template obtains the selected version from Microsoft's official .NET installer scripts and prepares a runtime for the target platform. Runtime files and build outputs are not committed to Git.

.NET projects are configured in `tauri/dotnet-backend.json`:

- `base`: backend project root, relative to `tauri/`.
- `outputBase`: publish output root, under `tauri/resources/backend/`.
- `projects`: the projects to build. Each `project` path is relative to `base`; each project is published to `outputBase/{name}`.

## Current example and development workflow

The example project is `backend/Example/Example.csproj`. It exposes `Message(string? msg)`, which returns `Hello, ` followed by the input. The Vue UI calls this method through a Tauri command and displays the result, demonstrating the frontend-to-.NET business call path.

Common commands:

- `pnpm backend:build`: publish all .NET projects listed in the backend JSON configuration.
- `pnpm tauri:dev`: start Tauri development mode; Cargo builds the backend and prepares the runtime.
- `pnpm tauri:build`: build and package the desktop application with the configured runtime.

## Scope and deferred work

- The current template implements the .NET / CLR path only.
- Java / JVM support is deferred. JNI hosting, JDK/JRE configuration, and Java project builds are not currently provided.
- Multiple projects can be configured and built. The current example bridge is still wired to the `Example` project; adding a project to the build list does not automatically expose its API to the frontend. Each additional project needs an explicit managed entry point and call contract.
- The current Tauri command is a minimal integration example, not a commitment to a particular future application-level in-process communication API.

## Demonstration acceptance criteria

1. On application startup, the Tauri host loads CLR and the `Example` assembly in-process.
2. When the frontend submits a string, the .NET `Message` method processes it and the UI displays the result.
3. Null and Unicode inputs are handled by the current bridge path.
4. CLR and the managed backend do not run as a separate service process.
