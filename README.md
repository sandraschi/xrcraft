# XRCraft

Build and run XR worlds from an agent, the command line, or a small desktop window.
Pure Rust craft app (L1 command bus, L2 CLI + MCP stdio server, L3 egui window).
Overte (open-source, self-hosted social VR) is the first platform; Resonite and VRChat are
planned as further drivers on the same bus.

XRCraft takes over the Overte part of `sandraschi/overte-mcp` (Python), where the same
paths were built and verified live first (v0.3.0, 2026-12-05).

## How it reaches Overte

- **Domain admin API** (domain-server, port 40100): node status, content backups,
  permissions, persistent scripts. Every write is read back, because the domain answers
  "success" even to writes it drops.
- **Bridge**: a small script (`crates/xrcraft-overte/assets/overte-bridge.js`) that XRCraft
  serves on port 14119. `overte.bridge_install` registers it as a domain persistent script,
  so an assignment-client runs it headless ("agent" bridge) and it connects back. Loaded in
  the desktop client instead it is an "interface" bridge (it has an avatar). Both may be
  connected at once. The served script carries a handshake token; copies without it are
  refused.

Only one XRCraft process (window or MCP server) can hold port 14119 at a time.

## Feature matrix

| Feature | State | Notes |
|---|---|---|
| Domain status (`overte.domain_status`) | Implemented | Live-tested |
| Bridge hub, install / uninstall / status | Implemented | Headless agent + Interface side by side, token, routing |
| Entities: spawn, get, update, delete | Implemented | Headless spawns need a position |
| Nearby search with type / name filters | Implemented | |
| Zones: skybox (panorama, cube map, color), sun, ambient, haze | Implemented | |
| Scene import (list or Overte export, parents first, id remapping) | Implemented | JSON or a file under the read root |
| Scene import from a URL | Implemented | http(s) only, 16 MiB cap; unit-tested against a fake server |
| Content backups: list, create, restore (confirm), delete | Implemented | The domain's own archives |
| Standard-rank permissions read / set | Implemented | Read back before success |
| Script inject (client or server script) | Implemented | |
| Server-script status | Partial | Needs the Interface bridge; Overte's call crashes headless agents, so headless it is refused (`needs_interface_bridge`). Not yet run live through Interface |
| MCP stdio server, skill resource | Implemented | `--automation-read-root` / `--automation-write-root` required |
| egui window: status, zone, find, backups, permissions, Resonite | Implemented | High contrast, Ctrl+wheel zoom |
| Resonite: discover / connect (ResoniteLink 0.13.1) | Partial | UDP 12512 announce or a port; localhost only. Unit-tested against a fake link, live run pending (`just live-resonite`) |
| Resonite: slots and components (get, add, update, remove; type list) | Partial | 14 `resonite.*` commands; slot reads capped at depth 3 (deeper kills the link). Live run pending |
| Resonite: box / sphere with material, mesh-JSON import | Partial | Importer drops UVs and vertex colors; no template or file spawning in ResoniteLink. Live run pending |
| VRChat driver | Planned | OSC only |
| Avatars, splats, VRM pipeline | Planned | with splatcraft / vroidstudio-mcp |
| Release (exe + installer) | Planned | pre-release until the test floor and a week of use |

## Use

```
just test                 # unit tests
just live                 # against a running domain-server + assignment-client
cargo run -p xrcraft-mcp -- commands
cargo run -p xrcraft-mcp -- run overte.domain_status
cargo run -p xrcraft-mcp -- run overte.zone_spawn --args '{"position": [0,0,0], "skybox_url": "http://host/pano.png"}'
cargo run -p xrcraft-mcp -- mcp --automation-read-root D:\scenes --automation-write-root D:\scenes
cargo run -p xrcraft-app  # the window
```

Environment: `OVERTE_DOMAIN_HOST` / `OVERTE_DOMAIN_ADMIN_PORT` (default localhost:40100),
`OVERTE_ADMIN_USER` / `OVERTE_ADMIN_PASSWORD` (default admin/admin),
`XRCRAFT_DATA_DIR` (token), `XRCRAFT_BRIDGE_TOKEN` (override).

## Licence

MIT OR Apache-2.0.
