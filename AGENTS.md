# AGENTS.md

- `docs/` holds only finalized docs. Raw plans, drafts and notes do not go into the repo.
- orbe checks a maker's build against each part's datasheet. A change may simplify anything as long as no verdict changes and every held reading stays within the bar. [docs/decisions.md](docs/decisions.md#accuracy-dec-16-2026) says what that means and what a PR must show.
- A core crate (`packages/cores`) never names a vendor's registers, and a chip crate (`packages/socs`) never decodes a CPU's instructions. [docs/engine/README.md](docs/engine/README.md#cores-and-chips) says why.
- Tests are split between your machine and CI. A change that only edits comments or Markdown runs nothing locally, and a change to tests alone runs only those tests.
  - While you edit, run only the tests of the change, by name, such as `scripts/queue.sh cargo nextest run -p orbe-scene <name>`. `scripts/queue.sh` waits its turn on the machine's shared check lock, and its header says which lock class each kind of step takes.
  - Before you push a change to code or scripts, run the tests of the crates you changed once, and `scripts/check.sh lint`, which takes the lock itself. For a change to a page, run the browser tests it touches.
  - CI runs the whole suite and every browser suite on a pull request, for what the change can reach. Run them locally only to chase a CI failure.
- A change that pushes CI over its time budget (`scripts/ci-budget.mjs`) says why in the PR body.
- A release tag ships every part, Block and skill on main. So a feature that takes more than one PR lands its engine code unwired, where nothing a user runs reaches it, and each such PR sets the GitHub milestone the feature launches in. A new file shape, or an engine kind a part may name, stays behind the preview gate ([docs/contributing.md](docs/contributing.md#unlaunched-features)). Its parts, Blocks, skill text and README lines land together in one launch PR. By its milestone's release, an unwired feature is launched or deleted.

## Skills

Load the skill for the task before you start.

| Task | Skill |
| --- | --- |
| Writing or editing any skill | [write-skill](.agents/skills/write-skill/SKILL.md) |
| A release | [release](.agents/skills/release/SKILL.md) |
| A part | [write-part](.agents/skills/write-part/SKILL.md) |
| How a part looks, its 3D model | [draw-part](.agents/skills/draw-part/SKILL.md) |
| A Block | [write-block](.agents/skills/write-block/SKILL.md) |
| An engine model, a chip, a core, a network protocol or speed work | [engine-model](.agents/skills/engine-model/SKILL.md) |
