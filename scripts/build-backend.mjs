import { readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const projectRoot = fileURLToPath(new URL("../", import.meta.url));
const tauriRoot = join(projectRoot, "tauri");
const configPath = join(tauriRoot, "dotnet-backend.json");
const config = JSON.parse(readFileSync(configPath, "utf8"));
const configuration = process.argv[2] ?? "Release";

if (!config.base || !config.outputBase || !Array.isArray(config.projects) || config.projects.length === 0) {
  throw new Error("dotnet-backend.json requires a non-empty projects array");
}
if (isAbsolute(config.base) || isAbsolute(config.outputBase)) {
  throw new Error("dotnet-backend.json base paths must be relative to the Tauri directory");
}

const backendBase = resolve(tauriRoot, config.base);
const outputBase = resolve(tauriRoot, config.outputBase);
const outputRelativePath = relative(resolve(tauriRoot, "resources/backend"), outputBase);
if (outputRelativePath === ".." || outputRelativePath.startsWith(`..${process.platform === "win32" ? "\\" : "/"}`) || isAbsolute(outputRelativePath)) {
  throw new Error("The .NET output base must be under resources/backend/");
}

const names = new Set();
for (const project of config.projects) {
  if (!project.name || !project.project) {
    throw new Error("Each .NET project requires name and project values");
  }
  if (names.has(project.name)) {
    throw new Error(`Duplicate .NET project name: ${project.name}`);
  }
  names.add(project.name);
  if (isAbsolute(project.project)) {
    throw new Error("Project paths must be relative to the configured base");
  }
  const projectPath = resolve(backendBase, project.project);
  if (!relative(backendBase, projectPath) || relative(backendBase, projectPath).startsWith("..")) {
    throw new Error(`Project ${project.name} must be inside the configured base directory`);
  }
}

if (configuration !== "Debug" && configuration !== "Release") {
  throw new Error("The .NET build configuration must be Debug or Release");
}

for (const project of config.projects) {
  const result = spawnSync("dotnet", [
    "publish",
    resolve(backendBase, project.project),
    "--configuration",
    configuration,
    "--no-self-contained",
    "--output",
    join(outputBase, project.name),
  ], { stdio: "inherit" });

  if (result.error) throw result.error;
  if (result.status !== 0) {
    process.exitCode = result.status ?? 1;
    break;
  }
}
