---
name: xrcraft-overte
description: Building and administering Overte worlds with XRCraft
---
# Building Overte worlds with XRCraft

Overte is open-source social VR with self-hosted domains. XRCraft reaches a domain two ways:
the domain-server admin API (status, backups, permissions) and an in-world **bridge** script
that carries entity commands.

## First run

1. A domain-server and an assignment-client must be running (`assignment-client -n 9`).
2. `overte.bridge_install` registers the bridge as a persistent script. The domain restarts;
   the agent bridge connects within about a minute. Check with `overte.bridge_status`.
3. Headless (agent) bridges have no avatar: always pass `position`.

## Building

- `overte.zone_spawn` first: a zone gives the area its sky and light. A 2:1 panorama works as
  `skybox_url`, and lights the scene too.
- `overte.entity_spawn` for single objects; Models take GLB/FBX/OBJ. VRM is not a Model format.
- `overte.scene_import` for many objects at once; parents are created first. A failure lists
  what was already created. The scene comes inline (`entities`), from a file under the read
  root (`path`), or from an http(s) `url` (16 MiB cap).
- Read back with `overte.entity_get` or `overte.nearby` (filters: `entity_type`,
  `name_contains`). Entities persist across restarts by default: delete what you do not keep.

## Safety

- Take `overte.content_backup_create` before large changes. `overte.content_backup_restore`
  replaces everything built since: only with the user's go, and `confirm=true`.
- `overte.permissions_set` on `anonymous` or `logged-in` opens the domain to strangers:
  ask first.
- `overte.entity_delete` and backup deletion cannot be undone.

## Scripts

- `overte.script_inject` with `server=false` attaches a client script (runs for each visitor);
  `server=true` a server script (runs once on the entity-script-server).
- `overte.script_status` needs the bridge loaded in Interface. Headless it answers
  `needs_interface_bridge`: Overte's status call crashes agent bridges. Headless liveness
  check: let the server script write a heartbeat into `userData`, read it with
  `overte.entity_get`.
