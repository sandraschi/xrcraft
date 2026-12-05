---
created: 2026-12-06T00:20:00+01:00
agent: claude
status: done
tags: [xrcraft, overte, day-one, scaffold]
pinned_head: (first commits of this repo)
pinned_dirty: false
---

# XRCraft day one: Overte driver

## State

- Workspace: `xrcraft-overte` (driver), `xrcraft-core` (bus, 21 commands), `xrcraft-mcp`
  (CLI + MCP stdio), `xrcraft-app` (egui window).
- Gates on Goliath: `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features
  -D warnings` clean; `cargo test --workspace` 31 passed (overte 20, core 6, mcp 3, app 2) +
  1 ignored live test; `--smoke` ok; MCP stdio probe PASS (21 tools, stdout pure).
- **Live: 24/24** (`just live`) against Overte 2026.10.1 domain-server + assignment-client on
  Goliath, 2026-12-06 00:14-00:17: bridge install with read-back, headless agent connects
  (`can_rez`), zone reads back, scene import parent/child (child at y 0.8), nearby type and
  name filters, server-script status refused headless with the agent connection unchanged,
  permissions flip and restore with read-back, backup, restore removes a marker, backup
  delete, bridge uninstall with read-back. The run cleans up after itself.

## Found live today

- The domain-server drops the connection while answering `/api/backups/recover/<id>`; the
  restore still happens. Restore is now confirmed by reading back
  `installed_content.filename` / `install_time` (unit test reproduces the dropped reply).
  overte-mcp has the same exposure (it got a 200 in its runs); noted in its STATUS.
- After a settings change the assignment-client children sometimes die with exit code
  0xC0000409 and are respawned (upstream #2156 territory); the agent then takes 1-2 min to
  come back. The live test waits up to 180 s.

## Open

- Remote: no GitHub repo yet (public or private is Sandra's call; private repos bill CI).
- Server-script status through an Interface bridge: unit-tested only.
- Scene import from URL, Resonite and VRChat drivers, release: Planned (README matrix).
- Phase exit / verification by an agent other than claude (fleet rule).
