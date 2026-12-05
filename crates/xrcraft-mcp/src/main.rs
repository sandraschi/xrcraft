//! xrcraft-mcp: CLI and MCP stdio server over the XRCraft command bus.
//!
//!   xrcraft-mcp commands [--json]
//!   xrcraft-mcp run <command-id> [--args '{"k": "v"}'] [--wait-bridge SECS]
//!   xrcraft-mcp mcp --automation-read-root DIR --automation-write-root DIR [--bridge-port N]
//!
//! The process hosts the bridge hub (default port 14119) so the Overte bridge can connect to
//! it; only one XRCraft process (app or MCP) can hold the port at a time.

mod server;

use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use xrcraft_core::{catalog, data_dir, load_or_create_token, Config, Session, DEFAULT_BRIDGE_PORT};

#[derive(Parser)]
#[command(
    name = "xrcraft-mcp",
    version,
    about = "XRCraft: build and run XR worlds (Overte first) from the CLI or as an MCP server"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the commands of the bus.
    Commands {
        #[arg(long)]
        json: bool,
    },
    /// Run one command and print its JSON result.
    Run {
        id: String,
        /// Arguments as a JSON object.
        #[arg(long, default_value = "{}")]
        args: String,
        /// Seconds to wait for a bridge to connect before a bridge command (headless agents
        /// reconnect within about 30 s).
        #[arg(long, default_value_t = 40)]
        wait_bridge: u64,
        #[arg(long, default_value_t = DEFAULT_BRIDGE_PORT)]
        bridge_port: u16,
        /// Directory scene files may be read from.
        #[arg(long)]
        read_root: Option<PathBuf>,
    },
    /// Serve MCP on stdio.
    Mcp {
        /// Files are read only under this directory (required).
        #[arg(long)]
        automation_read_root: Option<PathBuf>,
        /// Files are written only under this directory (required; nothing writes files yet).
        #[arg(long)]
        automation_write_root: Option<PathBuf>,
        /// Bridge hub port; 0 picks a free one.
        #[arg(long, default_value_t = DEFAULT_BRIDGE_PORT)]
        bridge_port: u16,
    },
}

fn session(port: u16, read_root: Option<PathBuf>, wait: Duration) -> Session {
    Session::new(Config {
        bridge_bind: Some(SocketAddr::from(([127, 0, 0, 1], port))),
        token: load_or_create_token(&data_dir()),
        read_root,
        bridge_wait: wait,
        ..Default::default()
    })
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Commands { json } => {
            if json {
                let list: Vec<Value> = catalog()
                    .iter()
                    .map(|c| json!({ "id": c.id, "label": c.label, "read_only": c.read_only, "destructive": c.destructive, "input_schema": c.input_schema() }))
                    .collect();
                println!("{}", Value::Array(list));
            } else {
                for c in catalog() {
                    println!("{:32} {}", c.id, c.label);
                }
            }
            ExitCode::SUCCESS
        }
        Cmd::Run {
            id,
            args,
            wait_bridge,
            bridge_port,
            read_root,
        } => {
            let args: Value = match serde_json::from_str(&args) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("--args is not JSON: {e}");
                    return ExitCode::from(2);
                }
            };
            let mut s = session(bridge_port, read_root, Duration::from_secs(wait_bridge));
            match s.execute(&id, &args) {
                Ok(v) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string())
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    println!("{}", json!({ "success": false, "error": e.to_string() }));
                    ExitCode::FAILURE
                }
            }
        }
        Cmd::Mcp {
            automation_read_root,
            automation_write_root,
            bridge_port,
        } => {
            let (Some(read_root), Some(_write_root)) =
                (automation_read_root, automation_write_root)
            else {
                eprintln!("xrcraft-mcp mcp: --automation-read-root and --automation-write-root are required");
                return ExitCode::from(2);
            };
            let mut s = session(bridge_port, Some(read_root), Duration::ZERO);
            if let Some(h) = s.hub() {
                eprintln!(
                    "xrcraft-mcp: bridge hub on {} (script {})",
                    h.addr(),
                    h.script_url()
                );
            }
            let stdin = std::io::stdin();
            let stdout = std::io::stdout();
            let mut exec = |id: &str, args: &Value| s.execute(id, args).map_err(|e| e.to_string());
            match server::serve(stdin.lock(), stdout.lock(), &mut exec) {
                Ok(_) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("xrcraft-mcp: stdio error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
