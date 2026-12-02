//! `mde-privileged` — system actions authorized through polkit.
//! Prefer existing D-Bus services; this binary covers MDE-specific gaps.

mod tv;

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use std::process::Command;

#[derive(Parser, Debug)]
#[command(name = "mde-privileged", about = "MDE privileged helper (polkit-gated)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run a self-check (no privileged work).
    Selftest,
    /// Trigger PackageKit offline update prepare (reboot/power-off).
    OfflineTrigger { mode: String },
    /// Ask systemd to reboot / poweroff / suspend (via logind).
    Power { action: String },
    /// MDE TV appliance actions (W1149); every argument is validated first (see `tv.rs`).
    Tv {
        #[command(subcommand)]
        action: TvCmd,
    },
}

#[derive(Subcommand, Debug)]
enum TvCmd {
    SetHostname { name: String },
    SetTimezone { zone: String },
    /// open|close one of: kdeconnect, ssh
    Firewall { state: String, service: String },
    /// on|off
    Ssh { state: String },
    Snapshot { description: String },
    UpdateStage,
    UpdateApply,
    /// Wired connection IPv4: <connection> <auto|manual> <addresses> <gateway> <dns> (empty strings allowed)
    NetSet { conn: String, method: String, addresses: String, gateway: String, dns: String },
    /// Import a VPN config (.conf WireGuard / .ovpn OpenVPN) from a USB drive
    VpnImport { path: String },
    /// Connect or disconnect an existing VPN: up|down <name>
    VpnSet { action: String, name: String },
}

/// Run each command in turn; stop at the first that fails.
fn run_all(plan: Vec<tv::Command>) -> Result<()> {
    for (program, args) in plan {
        tracing::info!("running {program} {}", args.join(" "));
        let status = Command::new(&program).args(&args).status()?;
        if !status.success() {
            bail!("{program} failed ({status})");
        }
    }
    Ok(())
}

fn on_off(s: &str) -> Result<bool> {
    match s {
        "on" | "open" => Ok(true),
        "off" | "close" => Ok(false),
        _ => bail!("expected on/off (or open/close), got {s:?}"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Selftest => {
            println!("{{\"ok\":true,\"service\":\"mde-privileged\"}}");
            Ok(())
        }
        Cmd::OfflineTrigger { mode } => {
            // polkit prompt is owned by PackageKit; we only invoke the well-known API.
            let method = match mode.as_str() {
                "reboot" | "power-off" => mode,
                _ => bail!("mode must be reboot or power-off"),
            };
            let status = Command::new("gdbus")
                .args([
                    "call",
                    "--system",
                    "--dest",
                    "org.freedesktop.PackageKit",
                    "--object-path",
                    "/org/freedesktop/PackageKit",
                    "--method",
                    "org.freedesktop.PackageKit.Offline.Trigger",
                    &method,
                ])
                .status()?;
            if !status.success() {
                bail!("PackageKit Offline.Trigger failed");
            }
            Ok(())
        }
        Cmd::Tv { action } => {
            let plan = match action {
                TvCmd::SetHostname { name } => tv::set_hostname(&name),
                TvCmd::SetTimezone { zone } => tv::set_timezone(&zone, std::path::Path::new("/usr/share/zoneinfo")),
                TvCmd::Firewall { state, service } => tv::firewall(on_off(&state)?, &service),
                TvCmd::Ssh { state } => Ok(tv::ssh(on_off(&state)?)),
                TvCmd::Snapshot { description } => tv::snapshot(&description),
                TvCmd::UpdateStage => Ok(tv::update_stage()),
                TvCmd::UpdateApply => Ok(tv::update_apply()),
                TvCmd::VpnImport { path } => {
                    let plan = tv::vpn_file_type(&path).and_then(|_| tv::require_small_regular_file(&path)).and_then(|_| tv::vpn_import(&path));
                    // Import first (strictly); then, best effort, take the new connection down (import brings WireGuard up).
                    if let Ok(p) = &plan {
                        run_all(p.clone())?;
                        if let Some((prog, args)) = tv::vpn_after_import_down(&path) {
                            let _ = Command::new(prog).args(args).status();
                        }
                        return Ok(());
                    }
                    plan
                }
                TvCmd::VpnSet { action, name } => tv::require_vpn(&name).and_then(|_| tv::vpn_set(&action, &name)),
                TvCmd::NetSet { conn, method, addresses, gateway, dns } => tv::require_wired(&conn).and_then(|_| tv::net_set(&conn, &method, &addresses, &gateway, &dns)),
            };
            match plan {
                Ok(p) => run_all(p),
                Err(e) => bail!("refused: {e}"),
            }
        }
        Cmd::Power { action } => {
            let unit = match action.as_str() {
                "reboot" => "reboot",
                "poweroff" | "shutdown" => "poweroff",
                "suspend" => "suspend",
                _ => bail!("unknown power action"),
            };
            let status = Command::new("systemctl").arg(unit).status()?;
            if !status.success() {
                bail!("systemctl {unit} failed");
            }
            Ok(())
        }
    }
}
