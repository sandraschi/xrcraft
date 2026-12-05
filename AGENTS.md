# Agent rules for XRCraft

Fleet rules apply first: `mcp-central-docs/standards/CRAFT_FLEET_RULES.md`. Admission and
scope: `mcp-central-docs/projects/xrcraft/PRD.md`.

## Repo rules

1. LF line endings only (`.gitattributes`). Single trunk (`main`): no agent branches or WIP
   left behind; a short-lived branch is merged and deleted in the same session.
   Max 10 files per commit.
2. No em dash character anywhere.
3. Honesty: a path that is not built returns an explicit error; the README feature matrix is
   updated in the same commit as the code. Report test counts as measured.
4. Read the newest `HANDOVER_*.md` before starting; write a new one when you stop.
5. Every user-visible action is a command in `crates/xrcraft-core/src/lib.rs` (`catalog`).
   The window, the CLI and the MCP server all call `Session::execute`.
6. Gates: `just ci` (fmt, clippy -D warnings, tests, smoke, MCP stdio probe). `just live`
   against a real domain before claiming anything about Overte behaviour.

## Domain rules

1. Every domain-server write is read back (`DomainAdmin::write_and_verify`). The domain
   answers "success" to writes it drops; never trust the POST reply.
2. Persistent scripts are content settings (`/content-settings.json`); permissions are domain
   settings (`/settings.json`). Do not mix them up.
3. Never send `server_script_status` (or any avatar call) to a headless agent bridge:
   `Entities.getServerScriptStatus` crashes agents. The hub refuses it; keep it that way.
4. `crates/xrcraft-overte/assets/overte-bridge.js` is shared with sandraschi/overte-mcp
   (`scripts/overte-mcp-bridge.js`). Change both, ES5 only (Overte's script engine).
5. Restoring content and opening `anonymous` / `logged-in` permissions need the user's
   explicit go (`confirm`, a dialog in the window).
