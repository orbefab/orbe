# AGENTS.md

- `docs/` holds only finalized docs. Raw plans, drafts and notes do not go into the repo.
- A core crate (`packages/cores`) never names a vendor's registers, and a chip crate (`packages/socs`) never decodes a CPU's instructions. [docs/engine/README.md](docs/engine/README.md#cores-and-chips) says why.
- Before each commit, run the tests that cover the change through `scripts/queue.sh`, which waits its turn on the machine's shared check lock, such as `scripts/queue.sh cargo nextest run -p orbe-scene` or the affected Block's tests. A change that only edits comments or Markdown runs nothing locally, and a change to tests alone runs only those tests. Put one heavy step in each call. Compile and run test suites with the default class, which runs each job on four cores of its own. Run what is already built, such as `orbe test`, `orbe run` or `orbe-run`, and browser checks with `scripts/queue.sh --light`. Run anything that times speed alone with `scripts/queue.sh --quiet`. Board and hardware sessions take no lock. CI runs the lint and Rust tests of `scripts/check.sh fast` on every pull request. Run it yourself only when you need its answer before CI does, such as after a change to a shared crate or a generated file.
- A release tag ships every part, Block and skill on main, and the catalog keeps a published part for good. So a feature that takes more than one PR lands its engine code unwired, where nothing a user runs reaches it. A new part or scene format, or an engine kind a part may name, stays behind the preview gate, which only `--features preview` opens ([docs/contributing.md](docs/contributing.md#unlaunched-features)). A test in `apps/orbe/tests/preview.rs` runs a scene that uses it through `orbe test` with the gate open, which is how it shows it works end to end. Its parts, Blocks, skill text and README lines then land together in one launch PR, which takes it out of the gate.

## Skills

Load the skill for the task before you start.

| Task | Skill |
| --- | --- |
| Writing or editing any skill | [write-skill](.agents/skills/write-skill/SKILL.md) |
| A release | [release](.agents/skills/release/SKILL.md) |
| A part or its 3D model | [write-part](.agents/skills/write-part/SKILL.md) |
| A Block | [write-block](.agents/skills/write-block/SKILL.md) |
| An engine model, a chip, a core, a network protocol or speed work | [engine-model](.agents/skills/engine-model/SKILL.md) |
