set windows-shell := ["powershell.exe", "-NoProfile", "-Command"]

default:
    @just --list

# Everything CI checks, in order. Stops at the first failure.
ci: fmt-check check test smoke probe

check:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo clippy --workspace --all-targets --all-features -- -D warnings

test:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo test --workspace

fmt-check:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo fmt --all --check

# Start the app binary without a window and check its parts are wired.
smoke:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo run -q -p xrcraft-app -- --smoke; if ($LASTEXITCODE -ne 0) { exit 1 }

# Real stdio probe of the MCP server (needs mcp-central-docs next to this repo).
probe:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo build -q -p xrcraft-mcp; & ..\\mcp-central-docs\\scripts\\Test-RustMcpStdio.ps1 -Exe target\\debug\\xrcraft-mcp.exe -McpArgs @('mcp','--automation-read-root','.','--automation-write-root','.','--bridge-port','0') -ProbeTool craft_health -MinTools 35; if ($LASTEXITCODE -ne 0) { exit 1 }

# Live check against a running Overte domain (domain-server + assignment-client) on this machine.
live:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo test -p xrcraft-core --test live -- --ignored --nocapture

# Live check against Resonite desktop hosting a world with ResoniteLink enabled.
# Set XRCRAFT_RESONITE_PORT to skip discovery.
live-resonite:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo test -p xrcraft-core --test live_resonite -- --ignored --nocapture

run-app:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo run -p xrcraft-app

run-mcp:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo run -p xrcraft-mcp -- mcp --automation-read-root . --automation-write-root .

run-cli *ARGS:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo run -p xrcraft-mcp -- {{ARGS}}

build-release:
    $env:Path = "$env:USERPROFILE\\.cargo\\bin;$env:Path"; cargo build --release --workspace
