# Proposal: Local agent CLI update planner and interactive modal

## Why

Coding-agent CLIs release frequently across Homebrew, global npm (sometimes needing `sudo`), Node version managers (`nvm`, `volta`, `pnpm`, `bun`, `mise`), and native self-updaters (`claude update`, `agy update`). Today the owner has to leave Headquarter, figure out how each CLI was installed, check for shadowed installs, run the upgrade manually, and then separately verify that Headquarter's OSC 7501 status and usage contracts still pass.

## What changes

- Add `hq_discovery::update` to detect each discovered agent's install method, privilege requirement (`sudo` only when global `node_modules` is not user-writable), shadowed PATH installs, and settings pins, producing an `UpdatePlan` with the exact upgrade command.
- Add a non-blocking daily cached upstream version check (npm registry for Claude Code and Codex) in `hq-app`, surfacing a calm dot in the Usage footer and an `Update…` action inside the Usage popover (zero sidebar banners, per D3.1).
- Add an `AgentUpdateModal` showing install metadata, an amber warning listing live/working sessions without blocking (per D3.3), a Copy button for the exact command, and—on local Unix hosts only—an interactive ephemeral PTY runner (supporting native `sudo`/TouchID prompts without logging credentials or output) followed by an automatic `CheckAgents` contract check on exit 0.
