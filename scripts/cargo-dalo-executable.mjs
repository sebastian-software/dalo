import { readFileSync } from "node:fs";
import { join } from "node:path";

const [messagesPath, root] = process.argv.slice(2);
const manifestPath = join(root, "Cargo.toml");
const executables = new Set();

for (const line of readFileSync(messagesPath, "utf8").split("\n")) {
  // Cargo cannot prevent other build tools from writing non-JSON lines.
  if (!line.startsWith("{")) {
    continue;
  }

  const message = JSON.parse(line);
  if (
    message.reason === "compiler-artifact" &&
    message.manifest_path === manifestPath &&
    message.target.name === "dalo" &&
    message.target.kind.includes("bin") &&
    message.executable
  ) {
    executables.add(message.executable);
  }
}

if (executables.size !== 1) {
  console.error(`Expected one Dalo executable from Cargo, found ${executables.size}.`);
  process.exitCode = 1;
} else {
  console.log([...executables][0]);
}
