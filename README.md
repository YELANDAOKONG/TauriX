# Tauri + Vue + TypeScript + .NET

A desktop application template that combines a Vue/TypeScript WebView with a Rust Tauri host. The host starts a bundled .NET CLR in the same process and loads the `Example` managed assembly. Java/JVM hosting is deferred.

## Current status

- The working desktop example is the `Example` library in `backend/Example`.
- At startup, the Rust host uses `hostfxr` to initialize CLR and load the Example entry points.
- The Example project uses the standalone Bridge router through an Example-owned native adapter.
- The Vue page demonstrates request/response, a cancellable backend progress stream, and a client notification that causes the backend to publish a counter event.
- Android and iOS are not currently supported by this repository's .NET host/build scripts.

## Prerequisites for desktop development

Install the tools required by Tauri and this repository:

- Node.js and pnpm
- Rust and the target platform's Tauri prerequisites
- .NET 10 SDK, because `backend/Example/Example.csproj` targets `net10.0`

The first Tauri build also needs network access to download the configured .NET package using Microsoft's official installer script.

## Run the desktop example

From the repository root:

```bash
pnpm install
pnpm tauri:dev
```

The first run prepares the configured runtime. Cargo's build script publishes the configured .NET backend projects before building Tauri. In the app window, try all three sections: send a message for request/response, start or cancel the progress stream, and send counter notifications that produce backend events.

For a release build:

```bash
pnpm tauri:build
```

To build the backend library without starting Tauri:

```bash
pnpm backend:build
```

## .NET solutions and project configuration

The repository has two .NET solutions:

```text
package.sln        # application/backend projects, currently Example
bridge.sln         # standalone Bridge framework project
```

Build either solution from the repository root:

```bash
dotnet build package.sln
dotnet build bridge.sln
```

Backend projects are listed in `tauri/dotnet-backend.json`. `base` and `outputBase` are relative to `tauri/`; each project's `project` path is relative to `base`. Projects publish to `outputBase/{name}`. Add new projects to that list to include them in development and Tauri builds. Each project that should be callable through the sample bridge must register routes through `IBridgeModule`; listing a project alone does not expose its APIs.

The sample currently registers `Example` routes explicitly. The Bridge framework also provides notifications, batches, streaming, cancellation, and backend-published events.

## Bundled .NET package

Edit `tauri/dotnet-runtime.json` to choose the exact runtime version and one package:

```json
{
  "version": "10.0.12",
  "package": "runtime"
}
```

`package` accepts `runtime`, `aspnetcore`, or `sdk`. The selection controls which official .NET files are bundled; CLR is still initialized through the Rust `hostfxr` host. Backend projects are published framework-dependent, not self-contained.

The wire codec is selected in `tauri/dotnet-bridge.json`:

```json
{
  "codec": "json",
  "host": {
    "project": "Example",
    "assembly": "Example",
    "type": "Example.ExampleBridgeHost",
    "methods": {
      "initialize": "Initialize",
      "dispatch": "Dispatch",
      "shutdown": "Shutdown"
    }
  }
}
```

Choose `json` or `messagepack`. The `host` block selects the project, assembly, managed type, and native entrypoint names; `host.project` must match a project `name` in `tauri/dotnet-backend.json`. The configured entrypoints must implement the bridge ABI used by the template; developers configure that contract without editing Rust. The Cargo build script applies the selected codec on both sides of the Rust-to-.NET bridge. The WebView-to-Rust Tauri command/event boundary still uses Tauri's own JSON serialization.

The configured methods must be static Cdecl `UnmanagedCallersOnly` entrypoints with these signatures:

```csharp
int Initialize(int codecKind, nint sendToHost, nint context);
int Dispatch(byte* payload, int payloadLength);
int Shutdown();
```

The callback supplied to `Initialize` has the signature `int callback(nint context, byte* payload, int payloadLength)`. Input and callback buffers are borrowed for the duration of each call. The selected codec determines the frame bytes passed through this ABI.

The build currently recognizes these desktop Rust targets:

- macOS: `x86_64-apple-darwin`, `aarch64-apple-darwin`
- Linux: x64/arm64 GNU and musl targets
- Windows: x64/arm64 MSVC targets

The runtime preparation script rejects cross-OS runtime preparation. Build on the target operating system. Universal macOS builds are not supported by the current single-RID resource layout.

## Android and CoreCLR

Microsoft documents that .NET 11 Android applications use CoreCLR by default; .NET 10 and earlier use Mono by default. Android development requires the .NET 11 SDK and Android workload, plus Android SDK/NDK tooling. See Microsoft's [.NET for Android build properties](https://learn.microsoft.com/dotnet/android/building-apps/build-properties) and [Tauri Android prerequisites](https://tauri.app/start/prerequisites/).

That does **not** make Android work with this template today. The current Rust target map does not include Android triples, and `scripts/prepare-dotnet.mjs` downloads desktop runtime packages rather than Android workload runtime packs. Android also needs an Android-specific runtime packaging and native-host startup path. Merely changing `dotnet-runtime.json` to a .NET 11 version is insufficient. Android CoreCLR support needs a separate implementation and device/emulator validation before it can be advertised as supported.

## IDE

Recommended setup: VS Code with Vue - Official, Tauri, and rust-analyzer extensions.
