# XRCraft Help

XRCraft builds and runs XR worlds from an agent, the command line or a small desktop window.
Overte (open-source, self-hosted social VR) is the first platform; Resonite is partly there and
VRChat is planned.

## Get Started

### First steps

1. **Run your Overte domain-server and an assignment-client** (default admin API on
   localhost:40100).
2. **Start the window** with `cargo run -p xrcraft-app` and check the domain status.
3. **Install the bridge** (`overte.bridge_install`) so XRCraft can create and change entities.
4. **Spawn a zone** with a skybox, sun, ambient light and haze.
5. **Make a content backup** before larger changes.

## Functions

- **Domain status** and **content backups** (list, create, restore with confirm, delete).
- **Bridge**: a script served on port 14119, as a headless agent and as an Interface bridge.
- **Entities**: spawn, get, update, delete, and nearby search with filters.
- **Zones**: skybox (panorama, cube map, colour), sun, ambient light, haze.
- **Scene import** from a list, an Overte export, a file or a URL.
- **Permissions** for the standard ranks, read back after each change.
- **Script inject** (client or server scripts).
- **Resonite** (partial): discover, connect, slots and components, simple shapes, mesh import.

## Usage (GUI, CLI & MCP)

### In the window

Status, Zone, Nearby, Backups, Permissions and Resonite pages. High contrast; Ctrl+wheel zooms.

### CLI

```powershell
xrcraft-mcp commands
xrcraft-mcp run overte.domain_status
xrcraft-mcp run overte.zone_spawn --args '{"position": [0,0,0], "skybox_url": "http://host/pano.png"}'
```

### MCP

`xrcraft-mcp mcp --automation-read-root <folder> --automation-write-root <folder>` serves the
commands as tools, with a skill resource. Both roots are required.

## Tips & Tricks

- Run `commands` to see every command with its arguments.
- Give headless spawns a position; without the Interface bridge there is no avatar to spawn at.
- Keep scenes as JSON files under the read root and import them.
- Back up before a restore or a big import.
- Use `just live` against a running domain to check the whole path.

## Common Pitfalls & Safety

- **Change the default admin login.** The domain admin defaults to admin/admin; set
  `OVERTE_ADMIN_USER` and `OVERTE_ADMIN_PASSWORD`.
- **Restoring a backup replaces the world content**; it asks for confirmation.
- **Only one XRCraft process** (window or MCP server) can hold the bridge port 14119.
- **Bridge copies without the handshake token are refused**; keep the token private.
- **Server-script status needs the Interface bridge**; headless it is refused, because Overte's
  call crashes headless agents.
- **Scene import from a URL** fetches over http(s), capped at 16 MiB.
- **Resonite is localhost only** and not yet run live.

## Planned Extensions

From the README feature matrix (as of 2026-12-13):

- Live runs of the Resonite driver.
- A VRChat driver over OSC.
- Avatars, splats and a VRM pipeline with SplatCraft and vroidstudio-mcp.
- A release (exe and installer) after the test floor and a week of use.

## Other Crafts

- **overte-mcp** (Python) is the predecessor; XRCraft takes over its Overte part.
- **SplatCraft** is the planned partner for splats in worlds.
- No data is exchanged with other crafts yet (as of 2026-12-13).
