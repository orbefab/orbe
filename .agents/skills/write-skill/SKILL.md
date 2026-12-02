---
name: write-skill
description: How to write or edit an orbe skill, either a CLI skill that `orbe skills get` prints or a contributor skill in `.agents/skills/`. Load it before you add, cut or move a line in any skill.
metadata:
  internal: true
---

# Write a skill

## The two kinds

A CLI skill is for a user's agent that builds a circuit with orbe.

- `apps/orbe/skills/<name>.md` is compiled into the binary, and `orbe skills get <name>` prints it. So the text always matches the installed version.
- `apps/orbe/src/skills.rs` lists the skills in order, each with its one-line `about`. A new skill needs a row there.
- The five skills are `core`, `arduino`, `esp32`, `scenes` and `testing`. `AGENTS.md` says what `core` holds and where a new feature goes.
- `skills/orbe/SKILL.md` is the stub `npx skills add orbefab/orbe` installs. It points to `orbe skills get core` and holds no usage of its own. It stays the only skill a user can install, and a test fails on any other `SKILL.md` outside `.agents/skills/`.

A contributor skill is for an agent working on orbe itself.

- It lives in `.agents/skills/<name>/SKILL.md` and opens with this frontmatter.

```yaml
---
name: <name>
description: <what it covers and when to load it, in one or two sentences>
metadata:
  internal: true
---
```

- `name` equals the folder. The description is what an agent reads to decide whether to load the skill, so it names the task.
- `internal: true` hides the skill from `npx skills add`, so a user never installs it.
- Each skill has one symlink, `.claude/skills/<name>` to `../../.agents/skills/<name>`, for hosts that read only that folder. Make it with `ln -s ../../.agents/skills/<name> .claude/skills/<name>`.
- `AGENTS.md` routes each task to its skill with one table row.

## What a skill holds

Write for a capable engineer who has never seen orbe, and who gets more capable each release. Give three things, in this order.

1. The interface and the facts a reader cannot infer. Commands, real output, file contracts and units. This is most of a skill, and it ages slowest.
2. The check loop. How to verify each kind of change, and what a clean check does not establish.
3. Habits, only where real runs failed without them. One or two sentences each.

A plannable task needs no numbered script. A capable reader plans its own order once it knows the interface and the checks.

## The gate

Before you add a line, ask these in order and stop at the first yes.

1. Can `--help`, an error's `hint:`, a lint or a test say it? Change the tool instead. Prose is a workaround a reader can miss.
2. Does `orbe part <id>` or a doc already hold it? Point to it. A copy drifts.
3. Does only some work need it? Put it in a topic skill and add one routing row.
4. Would a capable engineer do it anyway? Leave it out.
5. Is there no evidence a run failed without it? Leave it out.

A line that gets five noes goes in.

## orbe's bounds

- Real hardware knowledge misleads where orbe differs, so those facts stay. Time is paused between commands. A read sees the state just before its time. What a whole chip family leaves unsimulated stays too. The toolchain contract names the board, the core version and the file the scene loads.
- A part's facts live on its card, `parts/<id>/part.jsonc`, which `orbe part <id>` prints. A skill holds no part-specific fact and no part list. It points to `orbe search` and `orbe part <id>`. `arduino` and `esp32` may describe their own boards.
- orbe behaves like the bench or fails loudly. A skill never teaches a way around a model that is silently wrong. Fix the model, or make it refuse with a hint.
- No hidden actions. `docs/decisions.md` says why. A skill never asks an agent to guess or quietly fix what orbe refused.

## Where each fact goes

| Fact | Home |
| --- | --- |
| A CLI, scene, test or session contract, a simulator-wide limit, a check's blind spot | CLI skill |
| A repo contract, a check loop or an authoring habit no lint enforces | contributor skill |
| A part's pins, ratings, timing quirks and what it leaves out | the part card |
| A flag, a reload rule, how to recover from one error | `--help` or the error's `hint:` |
| Architecture, schemas, formats and design decisions | `docs/` |

A contributor skill points to the doc that owns a contract, such as `docs/registry.md`, and holds the steps and the checks around it.

## Style

- Short declarative sentences, one thought each.
- No long dash, and no colon that joins two halves of a sentence. Use two sentences.
- No long decimals. Round to what the reader acts on.
- Give the reason with a rule. A reason lets the reader judge a case the rule did not foresee.
- Keep it short by judgment. Cut a line the gate rejects, not a condition.
- A rewrite can drop a condition without anyone noticing. Read the old text against the new one twice, once for facts and once for every "unless", "only when" and "except".
- Repo text never names other products, private notes, internal process, approvals or pull request numbers.

## The check loop

For a CLI skill, run `cargo nextest run -p orbe --test skills` and `cargo nextest run -p orbe skills::`.

- Each ```` ```console ```` block runs, and its output must match. A `...` line stands for any lines. A block that names a file, such as ```` ```jsonc scene.jsonc ````, writes it, and ```` ```diff <file> ```` patches it, before the blocks after it run.
- `core`'s worked example runs from an empty folder. Each topic's examples run from that example's folder.
- Every `orbe …` line and inline span in the skills and the stub must parse as a command.
- `each_skill_stays_within_its_budget` holds a loose byte ceiling per skill. It catches a pasted catalog, and it is not a target.

A clean run does not establish that the prose is true. A claim outside a console block is checked by nobody, so run it once by hand against the binary. Nor does it establish that a reader will find the line. Read the skill once as a fresh agent would, starting from `core`'s routing table.

For a contributor skill, run `cargo nextest run -p orbe --test skills contributor`. It checks the frontmatter and the symlink, and that the stub is the only `SKILL.md` outside `.agents/skills/`. Then run `npx skills add . --list` from the repo root. It must list `orbe` and nothing else. Run every command the skill shows, since no test runs them.
