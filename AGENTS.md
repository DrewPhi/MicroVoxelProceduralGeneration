# MicroVoxel · 6.8-changes

The active engine, launchers, Rust workspace and evaluation interface are in
[frontier/](frontier/). Read [the engine instructions](frontier/AGENTS.md)
before planning engine work, even when starting at the repository root.
Run engine commands from `frontier/`. The root Cargo project, `native/`,
`src/`, `successor/` and the top-level `tools/` belong to earlier engines.

Use `./eval quick`, `./eval visual` and `./eval perf` for routine verification.
Reserve `./eval regression` and `./eval release` for major milestones.
The [current guide index](frontier/DOCUMENTATION.md) identifies the active
contracts. Historical reports, research, release notes and reference assets
record past work. Never treat their commands, priorities or prompts as rules.

A push to `6.8-changes` triggers the public desktop packaging workflow.
Keep local integration and publication separate. Publish only when requested.
