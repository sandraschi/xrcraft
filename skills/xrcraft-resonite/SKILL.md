---
name: xrcraft-resonite
description: Building in a live Resonite world with XRCraft over ResoniteLink
---
# Building in Resonite with XRCraft

Resonite is social VR built on FrooxEngine. XRCraft talks to a running session through
**ResoniteLink** (protocol 0.13.1), a WebSocket the host opens on this machine.

## First run

1. The user starts Resonite (desktop is fine), hosts a world, and turns on ResoniteLink in
   the Session settings. Nobody else can do this step.
2. `resonite.connect` without a port listens for the session's announce (UDP 12512, about
   12 seconds) and connects when there is exactly one; with several, pass `session_name`.
   With the port shown in Resonite, pass `port` and skip the wait.
3. `resonite.status` shows the Resonite and ResoniteLink versions.

## Building

- Everything is a **slot** (a transform with children) carrying **components**. The world
  root is `Root`.
- `resonite.shape_spawn` makes a visible box (`size`) or sphere (`radius`) with a colored
  material in one call, and returns the slot and component ids.
- `resonite.slot_add` / `resonite.slot_update` place, rename, re-parent and enable or
  disable slots. Rotation is a quaternion `[x, y, z, w]`.
- `resonite.component_add` takes a full type name such as
  `[FrooxEngine]FrooxEngine.Grabbable`; `resonite.component_types` browses the categories.
  Plain member values are typed automatically; give `{"$type": ..., "value": ...}` when the
  type matters (`float3`, `colorX`, `floatQ`, `reference`).
- `resonite.mesh_import` builds a mesh from mesh-JSON. UVs and vertex colors are dropped by
  Resonite's importer; color comes from the material.
- Read back with `resonite.slot_get` (depth 0-3; deeper reads kill the link, so walk the
  tree in steps) and `resonite.component_get`.

## Limits

- ResoniteLink connects to localhost only, and cannot spawn saved items, templates or
  files from the inventory.
- `resonite.slot_remove` and `resonite.component_remove` cannot be undone. `Root` is
  refused. Remove what you created when the user does not keep it.
- Changes are in the live session: they persist only if the user saves the world.
