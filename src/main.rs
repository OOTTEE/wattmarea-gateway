use std::{path::PathBuf, process::ExitCode};

use anyhow::{Context, bail};
use tracing_subscriber::EnvFilter;
use wattmarea_gateway::{VERSION, config::Config, device, discover, run};

const HELP: &str = "\
Reads the energy meters at home and sends the readings to Wattmarea.

  wattmarea-gateway [run]            read and send, until it is stopped
  wattmarea-gateway check            read each device once, without sending
  wattmarea-gateway discover NETWORK look for Shelly devices, as in 192.168.1.0/24

  --config FILE   settings file (default: gateway.toml, or the CONFIG variable)
  --version";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    match start().await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn start() -> anyhow::Result<ExitCode> {
    let mut words = Vec::new();
    let mut path = std::env::var("CONFIG").ok().filter(|p| !p.is_empty()).map(PathBuf::from);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("wattmarea-gateway {VERSION}");
                return Ok(ExitCode::SUCCESS);
            }
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            "--config" => path = Some(args.next().context("--config needs a file")?.into()),
            a if a.starts_with('-') => bail!("unknown option: {a}\n\n{HELP}"),
            _ => words.push(arg),
        }
    }
    let config = || Config::load(&path.unwrap_or_else(|| "gateway.toml".into()));
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] | ["run"] => {
            let config = config()?;
            tracing::info!(version = VERSION, devices = config.devices.len(), "running");
            run::run(config, stop()).await?;
            Ok(ExitCode::SUCCESS)
        }
        ["check"] => check(&config()?).await,
        ["discover", network] => search(network).await,
        _ => bail!("unknown command\n\n{HELP}"),
    }
}

async fn check(config: &Config) -> anyhow::Result<ExitCode> {
    let http = device::client()?;
    let mut code = ExitCode::SUCCESS;
    for d in &config.devices {
        match device::open(d, &http)?.read().await {
            Ok(list) => {
                for m in list {
                    let (channel, kwh) = (m.channel + 1, m.total_wh / 1000.0);
                    println!(
                        "{}  {} channel {channel}: {:.0} W, {kwh:.1} kWh",
                        d.address, m.device, m.power_w
                    );
                }
            }
            Err(e) => {
                println!("{}  ERROR: {e:#}", d.address);
                code = ExitCode::FAILURE;
            }
        }
    }
    Ok(code)
}

async fn search(network: &str) -> anyhow::Result<ExitCode> {
    let found = discover::shellies(network.parse()?).await?;
    if found.is_empty() {
        println!("No Shelly found.");
    }
    for f in found {
        let kind = f.kind.map_or("can't be read yet".into(), |k| format!("kind = \"{k}\""));
        let password = if f.needs_password { "asks for a password" } else { "no password" };
        println!("{:<15}  {:<12}  {kind:<22}  {password}", f.address, f.model);
    }
    Ok(ExitCode::SUCCESS)
}

async fn stop() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
