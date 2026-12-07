//! Runs the HDMI-CEC commands of [`crate::cec`] (W1350/W1351). The box has an adapter when the kernel made a `/dev/cec*`
//! device (a DisplayPort or HDMI port that tunnels CEC) or a Pulse-Eight USB-CEC adapter (USB vendor 2548) is plugged in.
//! Without one every call is a quiet no-op that says why. `cec-client -s` runs one command and exits, so each command is its
//! own short process with a time limit (a stuck adapter never hangs the TV).

use crate::cec::{Cmd, Prefs};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PULSE_EIGHT: &str = "2548";

/// What the adapter is, from what the system shows: `/dev/cec*` names and the USB vendor ids. `None` = no adapter.
pub fn adapter_from(cec_devices: &[String], usb_vendors: &[String]) -> Option<String> {
    if let Some(d) = cec_devices.first() {
        return Some(format!("Built in ({d})"));
    }
    usb_vendors.iter().any(|v| v.trim().eq_ignore_ascii_case(PULSE_EIGHT)).then(|| "Pulse-Eight USB adapter".to_string())
}

/// Look at `/dev` and `/sys/bus/usb` (two cheap directory reads, no process).
pub fn adapter() -> Option<String> {
    let cec: Vec<String> = std::fs::read_dir("/dev").into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("cec")).map(|n| format!("/dev/{n}")).collect();
    let usb: Vec<String> = std::fs::read_dir("/sys/bus/usb/devices").into_iter().flatten().flatten().filter_map(|e| std::fs::read_to_string(e.path().join("idVendor")).ok()).collect();
    adapter_from(&cec, &usb)
}

/// The row text for Settings.
pub fn adapter_line() -> String {
    if cfg!(test) {
        return "No adapter found".into();
    }
    adapter().unwrap_or_else(|| "No adapter found (needs a Pulse-Eight USB-CEC adapter or a DisplayPort adapter that carries CEC)".into())
}

/// Run one command; `Err` says why it did not happen.
fn run_one(c: Cmd) -> Result<(), String> {
    let mut child = Command::new("cec-client").args(["-s", "-d", "1"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|_| "cec-client is not installed".to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = writeln!(stdin, "{}", c.stdin_line());
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(_)) => return Err("The adapter did not answer".into()),
            Ok(None) if start.elapsed() > Duration::from_secs(12) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The TV did not answer in time".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return Err("Could not run cec-client".into()),
        }
    }
}

/// Send the commands in order (blocking; call it off the UI thread). A TV that was just switched on needs a moment before
/// it takes `active source`. Returns a sentence for the viewer.
pub fn send(cmds: &[Cmd]) -> Result<String, String> {
    if cmds.is_empty() {
        return Ok(String::new());
    }
    if adapter().is_none() {
        return Err("No CEC adapter found".into());
    }
    for (i, c) in cmds.iter().enumerate() {
        run_one(*c)?;
        if *c == Cmd::PowerOnTv && i + 1 < cmds.len() {
            std::thread::sleep(Duration::from_secs(3));
        }
    }
    Ok("Sent to the TV".into())
}

/// A Settings test action (`cec.test_on` / `cec.test_standby` / `cec.test_input`) as its command.
pub fn test_cmd(row_id: &str) -> Option<Cmd> {
    match row_id {
        "cec.test_on" => Some(Cmd::PowerOnTv),
        "cec.test_standby" => Some(Cmd::StandbyTv),
        "cec.test_input" => Some(Cmd::ActiveSource),
        _ => None,
    }
}

/// Fire-and-forget: send on a thread, log (never show) a failure. Used at start-up, where no adapter is the normal case.
pub fn send_background(cmds: Vec<Cmd>, p: &Prefs) {
    let _ = p;
    if cmds.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        if let Err(e) = send(&cmds) {
            eprintln!("mde-leanback: cec: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adapter_is_a_cec_device_or_a_pulse_eight_usb_stick_and_nothing_else() {
        assert_eq!(adapter_from(&["/dev/cec0".into()], &[]).as_deref(), Some("Built in (/dev/cec0)"));
        assert_eq!(adapter_from(&[], &["1d6b\n".into(), "2548\n".into()]).as_deref(), Some("Pulse-Eight USB adapter"));
        assert_eq!(adapter_from(&[], &["1d6b\n".into(), "0471\n".into(), "0a5c\n".into()]), None, "the IR receiver and Bluetooth are not CEC");
        assert_eq!(adapter_from(&[], &[]), None);
    }

    #[test]
    fn the_test_rows_map_to_commands() {
        assert_eq!(test_cmd("cec.test_on"), Some(Cmd::PowerOnTv));
        assert_eq!(test_cmd("cec.test_standby"), Some(Cmd::StandbyTv));
        assert_eq!(test_cmd("cec.test_input"), Some(Cmd::ActiveSource));
        assert_eq!(test_cmd("cec.tv_power"), None);
    }

    #[test]
    fn with_no_commands_nothing_runs() {
        assert_eq!(send(&[]), Ok(String::new()));
    }
}
