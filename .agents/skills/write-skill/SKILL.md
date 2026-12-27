---
name: write-skill
description: Write or edit an orbe skill, a CLI skill in apps/orbe/skills/ or skills/orbe/SKILL.md, or a contributor skill in .agents/skills/. Load it before you add, cut or move a line in any skill. Not for a part card or a doc in docs/.
metadata:
  internal: "true"
---

# Write a skill

Before a new skill or a major rewrite, read the current [skill authoring guide](https://platform.claude.com/docs/en/agents-and-tools/agent-skills/best-practices). Where it has moved on from this page and the change fits orbe, update this page too.

## The two kinds

A CLI skill is for a user's agent that builds a circuit with orbe.

- `apps/orbe/skills/<name>.md` is compiled into the binary, and `orbe skills get <name>` prints it. So the text always matches the installed version.
- `apps/orbe/src/skills.rs` lists the skills in order, each with its one-line `about`. A new skill needs a row there.
- `core` is read before every build, so it holds only the rules, the check loop, one worked example, troubleshooting and the routing table. A new feature goes in its topic skill, with a routing row when it needs one. Each fact lives in one skill.
- `skills/orbe/SKILL.md` is the stub `npx skills add orbefab/orbe` installs. It points to `orbe skills get core` and holds no usage of its own. `plugin/skills/orbe/SKILL.md` is the same stub for the plugin, with no web address and no install command. They stay the only skills a user can install, and a test fails on any other `SKILL.md` outside `.agents/skills/`.

A contributor skill is for an agent working on orbe itself.

- It lives in `.agents/skills/<name>/SKILL.md`. Copy this skill's frontmatter.
- `name` is lowercase letters, digits and hyphens, at most 64 characters, and equals the folder.
- `description` is one line of about 150 to 300 characters, and the test caps it at 1024. An agent reads only this to decide whether to load the skill, and it more often misses a skill than loads one too many. So use the words a person would use for the task, and no "I" or "you". Lead with the task and the paths it touches, say when to load it, and end with "Not for" a neighbouring skill's task where two could match. Write no angle brackets, since some hosts reject them.
- `metadata` holds `internal: "true"`, quoted, so a strict parser reads a string. It hides the skill from `npx skills add`, so a user never installs it.
- A skill with side effects, such as a release, adds `disable-model-invocation: true`, so a host that reads it loads the skill only when asked. Other hosts ignore that field and other host-only fields. So discovery rests on the description, and safety rests on the skill asking before each outward step.
- Each skill has one symlink, `.claude/skills/<name>` to `../../.agents/skills/<name>`, for hosts that read only that folder. Make it with `ln -s ../../.agents/skills/<name> .claude/skills/<name>`.
- `AGENTS.md` routes each task to its skill with one table row.

## What a skill holds

Write for a capable engineer who has never seen orbe, and who gets more capable each release. Leave out general programming and electronics. Give three things, in this order.

1. The interface and the facts a reader cannot infer. Commands, real output, file contracts and units. This is most of a skill, and it ages slowest.
2. The check loop. How to verify each kind of change, and what a clean check does not establish.
3. Habits, only where real runs failed without them. One or two sentences each.

A habit is either lasting or temporary. A lasting one follows from a contract and stays. A temporary one makes up for what today's models get wrong. Start it with "For now," so a later run can test it and retire it.

Give exact commands where a step is fragile, such as a build or a release. A plannable task needs no numbered script, since a capable reader plans its own order once it knows the interface and the checks. Put each trap in the skill body, where it is read, not in a file the reader may skip. A skill covers one job. A reference file sits one level below it, named with when to load it. One over 100 lines opens with a list of its parts.

- Put what matters most first. An agent reads a skill once, and in a long session a host may keep only its start.
- Write a rule so it holds for the whole task. "Run the test after each edit" does, and "Run the test" may be done once.
- Give one way to do a thing. Name a second only with the case the first does not fit.
- When trial runs each write the same helper, put it in the skill's `scripts/` and say whether to run it or read it.

## The gate

Before you add a line, ask these in order and stop at the first yes.

1. Can `--help`, an error's `hint:`, a lint or a test say it? Change the tool instead. Prose is a workaround a reader can miss.
2. Does `orbe part <id>` or a doc already hold it? Point to it. A copy drifts.
3. Does only some work need it? Put it in a topic skill and add one routing row.
4. Would a capable engineer do it anyway? Leave it out.
5. Is there no evidence a run failed without it? Leave it out.
6. Does it name what to leave out, or the least that will do? Say the aim and the limit instead. A strong agent stops at the least a line names. Name something to leave out only with the reason, such as what it costs.

A line that gets six noes goes in.

## orbe's bounds

- Real hardware knowledge misleads where orbe differs, so those facts stay. Time is paused between commands. A read sees the state just before its time. What a whole chip family leaves unsimulated stays too. The toolchain contract names the board, the core version and the file the scene loads.
- A part's facts live on its card, `parts/<id>/part.jsonc`, which `orbe part <id>` prints. A skill holds no part-specific fact and no part list. It points to `orbe search` and `orbe part <id>`.
- A board is a part too. Its pins, supplies, on-board parts and quirks go on its card, and a skill points the reader at `orbe part <board>`. `arduino` and `esp32` keep what the chip family does, with runnable examples, since that holds on every board it sits on.
- orbe checks against each part's datasheet and says what it simplified or did not check. A skill never teaches a way around a model that is silently wrong. Fix the model, or make it refuse with a hint.
- A skill never tells the agent to change the maker's circuit or firmware to make orbe faster, to design a damage case unasked, or to hide or silence a warning.
- No hidden actions. `docs/decisions.md` says why. A skill never asks an agent to guess or quietly fix what orbe refused.

## Where each fact goes

| Fact | Home |
| --- | --- |
| A CLI, scene, test or session contract, a simulator-wide limit, a check's blind spot | CLI skill |
| A repo contract, a check loop or an authoring habit no lint enforces | contributor skill |
| A part's or a board's pins, supplies, ratings, quirks and what it leaves out | the part card |
| A flag, a reload rule, how to recover from one error | `--help` or the error's `hint:` |
| Architecture, schemas, formats and design decisions | `docs/` |

A contributor skill points to the doc that owns a contract, such as `docs/registry.md`, and holds the steps and the checks around it.

## Style

- Short declarative sentences, one thought each, in the imperative where they instruct.
- No long dash, and no colon that joins two halves of a sentence. Use two sentences.
- No long decimals. Round to what the reader acts on.
- Give the reason with a rule. A reason lets the reader judge a case the rule did not foresee.
- Keep it short by judgment, well under 500 lines. Cut a line the gate rejects, not a condition.
- A rewrite can drop a condition without anyone noticing. Read the old text against the new one twice, once for facts and once for every "unless", "only when" and "except".
- Repo text never names other products, private notes, internal process, approvals or pull request numbers.

## The check loop

For a CLI skill, run `scripts/queue.sh cargo nextest run -p orbe skills::`.

- Each ```` ```console ```` block runs, and its output must match. A `...` line stands for any lines. A block that names a file, such as ```` ```jsonc scene.jsonc ````, writes it, and ```` ```diff <file> ```` patches it, before the blocks after it run.
- `core`'s worked example runs from an empty folder. Each topic's examples run from that example's folder.
- Every `orbe …` line and inline span in the skills and the two stubs must parse as a command.
- `each_skill_stays_within_its_budget` holds a loose byte ceiling per skill. It catches a pasted catalog, and it is not a target.

For a contributor skill, run `scripts/queue.sh cargo nextest run -p orbe skills::contributor`. It checks the name, the description and the flag, the symlink, and that the two stubs are the only `SKILL.md` files outside `.agents/skills/`. Then run `npx skills add . --list` from the repo root. It must list `orbe` and nothing else. Run every command and open every path the skill cites, since no test does. Check that `AGENTS.md` has its row.

A clean run does not establish that the prose is true or that a reader finds it. A claim outside a console block is checked by nobody, so run it once by hand against the binary. Then read the skill once as a fresh agent would, from the routing row that leads to it.

A new skill or a major rewrite starts with the task done without it, in a fresh session. Write for what went wrong there. It gets two more checks before merge, in fresh sessions again.

- Give 3 to 5 realistic prompts, 1 or 2 of them near misses. The skill loads for each one it should and stays quiet for the rest.
- Do one real task with the skill and once without it. Keep the skill only if the run with it does better. Try it on a small model as well as a strong one, since users bring both.
