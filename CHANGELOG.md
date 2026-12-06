# Changelog

## [Unreleased]

- Overte: `overte.scene_import` takes an http(s) `url` (16 MiB cap), closing the last gap to
  overte-mcp.
- Resonite driver, new crate `xrcraft-resonite` (ResoniteLink 0.13.1, port of resonite-mcp):
  UDP 12512 discovery, sync WebSocket link with replies matched by `sourceMessageId`, slots
  (depth capped at 3), components, component type list, box / sphere with material,
  mesh-JSON import. 14 `resonite.*` commands; 35 in total.
- egui: Resonite page (find and connect, add a shape, world-root list with remove).
- Skill `xrcraft-resonite` served next to `xrcraft-overte`.
- Tests: core and driver run against an in-memory fake ResoniteLink (feature `fake`);
  `just live-resonite` is the ignored live check. Not yet run live: BoxMesh `Size`,
  SphereMesh `Radius`, `isActive` in slot updates and the type-list reply shape are unverified.

## [0.1.0] - 2026-12-06 - Day one: Overte driver

- Workspace: `xrcraft-overte` (driver), `xrcraft-core` (bus, 21 commands), `xrcraft-mcp`
  (CLI + MCP stdio), `xrcraft-app` (egui window).
- Overte: domain status; bridge hub on port 14119 serving the bridge script with a handshake
  token, agent + Interface bridges side by side; bridge install / uninstall with read-back;
  entity spawn / get / update / delete; nearby with type and name filters; zones; scene
  import (parents first, id remapping); content backups; standard-rank permissions; client
  and server script inject; server-script status (Interface only).
- Ported from sandraschi/overte-mcp v0.3.0, including its live findings: settings vs content
  settings, dropped writes answered "success", agent crash on server-script status.
