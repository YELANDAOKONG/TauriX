import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const projectRoot = fileURLToPath(new URL("../", import.meta.url));
const tauriRoot = join(projectRoot, "src-tauri");
const config = JSON.parse(readFileSync(join(tauriRoot, "dotnet-runtime.json"), "utf8"));

if (!/^\d+\.\d+\.\d+$/.test(config.version)) {
  throw new Error("dotnet-runtime.json version must be an exact three-part version");
}
if (Number(config.version.split(".")[0]) < 6) {
  throw new Error("The embedded host requires .NET 6 or later");
}

if (!["runtime", "aspnetcore", "sdk"].includes(config.package)) {
  throw new Error("dotnet-runtime.json package must be runtime, aspnetcore, or sdk");
}

const target = process.env.TAURI_ENV_TARGET_TRIPLE ?? process.env.CARGO_BUILD_TARGET;
const rid = target ? ridFromTriple(target) : ridFromHost();
const targetOs = rid.startsWith("linux-musl-") ? "linux-musl" : rid.split("-")[0];
const hostOs = { darwin: "osx", win32: "win", linux: "linux" }[process.platform];
if (targetOs === "linux-musl" ? hostOs !== "linux" : targetOs !== hostOs) {
  throw new Error(`Cannot prepare ${rid} on a ${process.platform} build host`);
}
const resourcesDir = join(tauriRoot, "resources");
const dotnetRoot = join(resourcesDir, "dotnet");
const installDir = join(dotnetRoot, rid);
const profileMarker = join(installDir, ".tauri-dotnet-profile");
const expectedProfile = `dotnet-profile-v2\n${config.package}\n${config.version}\n${rid}\n`;
mkdirSync(dotnetRoot, { recursive: true });
removeLegacyFlatRuntime();
const isWindows = process.platform === "win32";
const installerName = isWindows ? "dotnet-install.ps1" : "dotnet-install.sh";
const installerUrl = `https://dot.net/v1/${installerName}`;

const cached = hasValidRuntimeCache();

if (cached) {
  console.log(`Using cached .NET ${config.package} ${config.version} for ${rid}`);
} else {
    const stageDir = mkdtempSync(join(resourcesDir, ".dotnet-stage-"));
    const stagedInstallDir = join(stageDir, "dotnet");
    mkdirSync(stagedInstallDir);

    try {
      const response = await fetch(installerUrl);
      if (!response.ok) {
        throw new Error(`Failed to download the official .NET installer: HTTP ${response.status}`);
      }

      const installerPath = join(stageDir, installerName);
      writeFileSync(installerPath, Buffer.from(await response.arrayBuffer()));

      if (!isWindows) {
        chmodSync(installerPath, 0o700);
      }

      const installerOs = isWindows ? [] : ["--os", targetOs];
      const args = isWindows
        ? ["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", installerPath,
          "-Version", config.version, "-Architecture", architectureFromRid(rid), "-InstallDir", stagedInstallDir,
          ...(config.package === "sdk" ? [] : ["-Runtime", config.package === "runtime" ? "dotnet" : "aspnetcore"])]
        : [installerPath, "--version", config.version, "--architecture", architectureFromRid(rid), "--install-dir", stagedInstallDir,
          ...(config.package === "sdk" ? [] : ["--runtime", config.package === "runtime" ? "dotnet" : "aspnetcore"]),
          ...installerOs,
          "--no-path"];
      const command = isWindows ? "powershell.exe" : "bash";
      const result = spawnSync(command, args, { stdio: "inherit" });
      if (result.error) throw result.error;
      if (result.status !== 0) throw new Error(`The official .NET installer exited with status ${result.status}`);

      const [major, minor] = config.version.split(".");
      const frameworkNames = config.package === "runtime"
        ? ["Microsoft.NETCore.App"]
        : ["Microsoft.NETCore.App", "Microsoft.AspNetCore.App"];
      const frameworks = frameworkNames.map((name) => ({
        name,
        version: installedFrameworkVersion(stagedInstallDir, name),
      }));
      writeFileSync(join(stagedInstallDir, "RuntimeHost.runtimeconfig.json"), JSON.stringify({
        runtimeOptions: {
          tfm: `net${major}.${minor}`,
          frameworks,
          rollForward: "Disable",
        },
      }, null, 2) + "\n");
      if (process.platform === "darwin" && config.package !== "sdk") {
        const dotnetHost = join(stagedInstallDir, "dotnet");
        const dotnetCli = join(stagedInstallDir, "sdk", config.version, "dotnet.dll");
        if (!existsSync(dotnetCli)) rmSync(dotnetHost, { force: true });
      }
      writeFileSync(join(stagedInstallDir, ".tauri-dotnet-profile"), expectedProfile);
      publishRuntime(stagedInstallDir, installDir, resourcesDir);
    } finally {
      rmSync(stageDir, { recursive: true, force: true });
    }
}

function hasValidRuntimeCache() {
  try {
    if (readFileSync(profileMarker, "utf8") !== expectedProfile) return false;
    const runtimeConfig = JSON.parse(readFileSync(join(installDir, "RuntimeHost.runtimeconfig.json"), "utf8"));
    const frameworks = runtimeConfig.runtimeOptions?.frameworks;
    const requiredNames = config.package === "runtime"
      ? ["Microsoft.NETCore.App"]
      : ["Microsoft.NETCore.App", "Microsoft.AspNetCore.App"];
    const frameworkFilesExist = requiredNames.every((name) => {
      const framework = frameworks?.find((entry) => entry.name === name);
      return framework && existsSync(join(installDir, "shared", name, framework.version));
    });
    const hostfxrName = isWindows ? "hostfxr.dll" : process.platform === "darwin" ? "libhostfxr.dylib" : "libhostfxr.so";
    const coreFramework = frameworks?.find((entry) => entry.name === "Microsoft.NETCore.App");
    const [major, minor] = coreFramework?.version.split(".") ?? [];
    const hostfxrRoot = join(installDir, "host", "fxr");
    const hostfxrExists = readdirSync(hostfxrRoot).some((version) =>
      (version === coreFramework?.version || version.startsWith(`${major}.${minor}.`))
      && existsSync(join(hostfxrRoot, version, hostfxrName)));
    const coreclrName = isWindows ? "coreclr.dll" : process.platform === "darwin" ? "libcoreclr.dylib" : "libcoreclr.so";
    const coreclrExists = coreFramework
      && existsSync(join(installDir, "shared", "Microsoft.NETCore.App", coreFramework.version, coreclrName));
    const dotnetHost = isWindows ? "dotnet.exe" : "dotnet";
    const dotnetHostExists = process.platform === "darwin" && config.package !== "sdk"
      && !existsSync(join(installDir, "sdk", config.version, "dotnet.dll"))
      ? !existsSync(join(installDir, dotnetHost))
      : existsSync(join(installDir, dotnetHost));
    return frameworkFilesExist && hostfxrExists && coreclrExists && dotnetHostExists;
  } catch {
    return false;
  }
}

function removeLegacyFlatRuntime() {
  const marker = join(dotnetRoot, ".tauri-dotnet-profile");
  if (!existsSync(marker)) return;
  const knownRids = new Set([
    "osx-x64", "osx-arm64", "linux-x64", "linux-arm64", "linux-musl-x64", "linux-musl-arm64", "win-x64", "win-arm64",
  ]);
  for (const entry of readdirSync(dotnetRoot)) {
    if (!knownRids.has(entry)) rmSync(join(dotnetRoot, entry), { recursive: true, force: true });
  }
}

function ridFromTriple(triple) {
  if (triple === "universal-apple-darwin") {
    throw new Error("Universal macOS builds are not supported by the single-RID runtime bundle");
  }
  const mappings = new Map([
    ["x86_64-apple-darwin", "osx-x64"],
    ["aarch64-apple-darwin", "osx-arm64"],
    ["x86_64-unknown-linux-gnu", "linux-x64"],
    ["aarch64-unknown-linux-gnu", "linux-arm64"],
    ["x86_64-unknown-linux-musl", "linux-musl-x64"],
    ["aarch64-unknown-linux-musl", "linux-musl-arm64"],
    ["x86_64-pc-windows-msvc", "win-x64"],
    ["aarch64-pc-windows-msvc", "win-arm64"],
  ]);
  const resolved = mappings.get(triple);
  if (!resolved) throw new Error(`Unsupported .NET target triple: ${triple}`);
  return resolved;
}

function ridFromHost() {
  let os = { darwin: "osx", win32: "win", linux: "linux" }[process.platform];
  if (!os) throw new Error(`Unsupported host operating system: ${process.platform}`);
  if (process.platform === "linux" && !process.report.getReport().header.glibcVersionRuntime) {
    os = "linux-musl";
  }
  const arch = architectureFromRid(process.arch);
  return `${os}-${arch}`;
}

function architectureFromRid(value) {
  const architecture = value.split("-").at(-1);
  if (architecture === "x86_64" || architecture === "x64") return "x64";
  if (architecture === "aarch64" || architecture === "arm64") return "arm64";
  throw new Error(`Unsupported .NET target architecture: ${value}`);
}

function installedFrameworkVersion(runtimeDir, name) {
  const frameworkDir = join(runtimeDir, "shared", name);
  const versions = readdirSync(frameworkDir)
    .filter((version) => /^\d+\.\d+\.\d+$/.test(version))
    .sort(compareVersions);
  const version = versions.at(-1);
  if (!version) throw new Error(`The selected package did not install ${name}`);
  return version;
}

function publishRuntime(sourceDir, targetDir, resourcesDir) {
  const backupDir = join(resourcesDir, `.dotnet-backup-${process.pid}`);
  const hadExistingRuntime = existsSync(targetDir);
  if (hadExistingRuntime) renameSync(targetDir, backupDir);
  try {
    renameSync(sourceDir, targetDir);
  } catch (error) {
    if (hadExistingRuntime) renameSync(backupDir, targetDir);
    throw error;
  }
  if (hadExistingRuntime) rmSync(backupDir, { recursive: true, force: true });
}

function compareVersions(left, right) {
  const leftParts = left.split(".").map(Number);
  const rightParts = right.split(".").map(Number);
  for (let index = 0; index < 3; index += 1) {
    if (leftParts[index] !== rightParts[index]) return leftParts[index] - rightParts[index];
  }
  return 0;
}
