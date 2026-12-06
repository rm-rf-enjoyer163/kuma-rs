mod checker;
mod config;
mod server;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::Instant;

use clap::{Parser, Subcommand};
use tiny_http::{Response, Server};

use crate::checker::run_check;
use crate::config::{load_config, MonitorConfig, SAMPLE_CONFIG_TOML};
use crate::server::run_server;

#[derive(Parser)]
#[command(
    name = "kuma-rs",
    version,
    about = "Ultra-lightweight Uptime Kuma alternative in Rust (<5 MB RAM vs ~400 MB Node.js)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start background monitor workers and serve the monochrome Status Page & JSON API
    Serve {
        /// Path to monitors.toml (omit with --demo to use bundled sample monitors)
        #[arg(value_name = "CONFIG")]
        config: Option<PathBuf>,

        /// Run with the bundled demo monitors.toml
        #[arg(long)]
        demo: bool,

        /// Override bind host
        #[arg(long)]
        host: Option<String>,

        /// Override bind port
        #[arg(short, long)]
        port: Option<u16>,

        /// Optional JSONL file path to append check history
        #[arg(long)]
        data: Option<PathBuf>,
    },

    /// Run a one-shot parallel check of all configured monitors (ideal for CI/cron)
    Check {
        /// Path to monitors.toml (defaults to bundled sample)
        config: Option<PathBuf>,

        /// Output JSON array
        #[arg(long)]
        json: bool,

        /// Return exit code 2 if any monitor is DOWN
        #[arg(long)]
        exit_code: bool,
    },

    /// Write a starter monitors.toml configuration file
    Init {
        /// Output file path
        #[arg(default_value = "monitors.toml")]
        out: PathBuf,
    },

    /// Benchmark parallel HTTP check throughput against an embedded local server
    Benchmark {
        /// Number of HTTP monitor checks to run
        #[arg(long, default_value_t = 400)]
        checks: usize,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Commands::Serve {
            config,
            demo,
            host,
            port,
            data,
        } => {
            let cfg_path = if demo { None } else { config.as_deref() };
            if !demo && config.is_none() {
                eprintln!("Provide a monitors.toml path or pass `--demo` (or run `kuma-rs init`).");
                return ExitCode::from(1);
            }
            let mut app_cfg = match load_config(cfg_path) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Error: {e}");
                    return ExitCode::from(1);
                }
            };
            if let Some(h) = host {
                app_cfg.server.host = h;
            }
            if let Some(p) = port {
                app_cfg.server.port = p;
            }
            if let Err(e) = run_server(app_cfg, data) {
                eprintln!("Error: {e}");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }

        Commands::Check {
            config,
            json,
            exit_code,
        } => {
            let app_cfg = match load_config(config.as_deref()) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Error: {e}");
                    return ExitCode::from(1);
                }
            };

            let handles: Vec<_> = app_cfg
                .monitors
                .into_iter()
                .map(|m| thread::spawn(move || (m.clone(), run_check(&m))))
                .collect();

            let mut results = Vec::new();
            let mut any_down = false;
            for h in handles {
                if let Ok((mon, pt)) = h.join() {
                    if !pt.up {
                        any_down = true;
                    }
                    results.push((mon, pt));
                }
            }

            if json {
                let items: Vec<_> = results
                    .iter()
                    .map(|(m, p)| {
                        serde_json::json!({
                            "id": m.id,
                            "name": m.name,
                            "target": m.target,
                            "up": p.up,
                            "latency_ms": p.latency_ms,
                            "status_code": p.status_code,
                            "message": p.message
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items).unwrap_or_default()
                );
            } else {
                for (m, p) in &results {
                    let badge = if p.up { "UP  " } else { "DOWN" };
                    println!(
                        "  [{badge}] {:24} {:>5} ms  {} ({})",
                        m.name, p.latency_ms, p.message, m.target
                    );
                }
            }

            if exit_code && any_down {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            }
        }

        Commands::Init { out } => {
            if out.exists() {
                eprintln!("File '{}' already exists.", out.display());
                return ExitCode::from(1);
            }
            match fs::write(&out, SAMPLE_CONFIG_TOML) {
                Ok(_) => {
                    println!("Created starter config at '{}'. Run: kuma-rs serve {}", out.display(), out.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("Failed to write '{}': {e}", out.display());
                    ExitCode::from(1);
                }
            }
        }

        Commands::Benchmark { checks } => {
            let server = match Server::http("127.0.0.1:0") {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("Benchmark server bind error: {e}");
                    return ExitCode::from(1);
                }
            };
            let addr = server.server_addr().to_ip().expect("ip addr");
            let srv_handle = thread::spawn(move || {
                for _ in 0..checks {
                    if let Ok(req) = server.recv() {
                        let _ = req.respond(Response::from_string("ok"));
                    }
                }
            });

            let target = format!("http://{addr}/health");
            let mon = MonitorConfig {
                id: "bench".to_string(),
                name: "Bench".to_string(),
                kind: "http".to_string(),
                target,
                interval_secs: 30,
                timeout_secs: 5,
                expect_status: Some(200),
                expect_body: Some("ok".to_string()),
            };

            let started = Instant::now();
            let mut ok_count = 0usize;
            for _ in 0..checks {
                if run_check(&mon).up {
                    ok_count += 1;
                }
            }
            let elapsed = started.elapsed().as_secs_f64().max(0.0001);
            let _ = srv_handle.join();

            println!(
                "kuma-rs benchmark: {ok_count}/{checks} live HTTP checks completed in {:.3}s ({:.0} checks/sec)",
                elapsed,
                (ok_count as f64) / elapsed
            );
            ExitCode::SUCCESS
        }
    }
}
