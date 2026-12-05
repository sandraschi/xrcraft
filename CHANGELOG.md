# Changelog

## [Unreleased]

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
