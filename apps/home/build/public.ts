// Writes .scratch/home/public, the folder Vite serves at / and copies into the build: the brand's
// files, apps/home/public, the orbe skill with the index an agent finds it by, and commit.txt.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const REPO = resolve(import.meta.dirname, "../../..");
const SKILLS = "/.well-known/agent-skills";
export const PUBLIC = join(REPO, ".scratch/home/public");

/** The skill's entry in the index: https://github.com/cloudflare/agent-skills-discovery-rfc */
function entry(skill: Buffer, url: string) {
  const front = /^---\n([\s\S]*?)\n---\n/.exec(skill.toString())?.[1] ?? "";
  // One plain line each. Quoted or folded YAML would need a parser, so it stops the build.
  const read = (key: string) => {
    const value = new RegExp(`^${key}: ([^"'>|\\s].*)$`, "m").exec(front)?.[1];
    if (value === undefined) throw new Error(`home: skills/orbe/SKILL.md has no plain "${key}" line`);
    return value;
  };
  return {
    name: read("name"),
    type: "skill-md",
    description: read("description"),
    url,
    digest: `sha256:${createHash("sha256").update(skill).digest("hex")}`,
  };
}

export function writePublic() {
  rmSync(PUBLIC, { recursive: true, force: true });
  cpSync(join(REPO, "packages/brand/public"), PUBLIC, { recursive: true });
  cpSync(join(REPO, "apps/home/public"), PUBLIC, { recursive: true });

  // The commit this build is of, which scripts/home-deployed.sh reads from the live page. A build of
  // changed files ends in -dirty.
  const describe = ["describe", "--always", "--dirty", "--abbrev=40", "--exclude=*"];
  writeFileSync(join(PUBLIC, "commit.txt"), execFileSync("git", describe, { cwd: REPO }));

  const skill = readFileSync(join(REPO, "skills/orbe/SKILL.md"));
  const url = `${SKILLS}/orbe/SKILL.md`;
  const index = {
    $schema: "https://schemas.agentskills.io/discovery/0.2.0/schema.json",
    skills: [entry(skill, url)],
  };
  mkdirSync(dirname(join(PUBLIC, url)), { recursive: true });
  writeFileSync(join(PUBLIC, url), skill);
  writeFileSync(join(PUBLIC, SKILLS, "index.json"), `${JSON.stringify(index, null, 2)}\n`);
}
