# Handover 2026-12-06 01:25 - claude - phase two: Resonite driver

## Done

- `overte.scene_import` accepts `url` (http/https, 16 MiB cap). Fake domain server serves
  `/public/scene.json` for the test. XRCraft now covers everything overte-mcp v0.3.0 does.
- New crate `crates/xrcraft-resonite` (port of resonite-mcp v1.1.0, ResoniteLink 0.13.1):
  - `discover.rs`: listens on UDP 12512 for session announces.
  - `link.rs`: sync tungstenite client, `request(type, fields)` matching `sourceMessageId`,
    `success:false` becomes `Link(errorInfo)`. `link::fake` is an in-memory world behind
    `cfg(test)` or feature `fake` (core uses it as a dev-dependency).
  - `build.rs`: slots (get capped at depth 3: depth -1 kills the connection), components,
    type list, `spawn_shape` (BoxMesh/SphereMesh + MeshRenderer + PBS_Metallic),
    `spawn_mesh` (importMeshJSON, StaticMesh, renderer, optional material).
- Core: 14 `resonite.*` commands (35 total). `Session.resonite` holds the link.
- egui: Resonite page. Skill `skills/xrcraft-resonite/SKILL.md`, served as a resource.
- `just live-resonite` (ignored test `crates/xrcraft-core/tests/live_resonite.rs`).
- Gates green: fmt, clippy -D warnings, tests (app 2, core 7, mcp 3, overte 21,
  resonite 7, 2 ignored live), smoke (35 commands), stdio probe (35 tools).

## Not verified (honest list)

Nothing on the Resonite side has run against a real client. Resonite has no headless
build here; the desktop client must host a world with ResoniteLink enabled. The live test
checks exactly the guesses:
- BoxMesh member `Size`, SphereMesh member `Radius`;
- `isActive` as the field name in `updateSlot`;
- the `getComponentTypeList` reply shape;
- whether `Materials` as a `list` of references is accepted on MeshRenderer.

## Next

1. Sandra: start Resonite, host a world, Session > enable ResoniteLink. Then
   `just live-resonite` (or set `XRCRAFT_RESONITE_PORT`). Fix whatever fails, update the
   README matrix rows from Partial to Implemented.
2. Port XRCraft's restore verification (dropped recover reply) back to overte-mcp, or mark
   overte-mcp as superseded.
3. Phase three candidates: VRChat over OSC; release pipeline (exe + NSIS setup, no zip).
4. Have a different agent verify this phase.
