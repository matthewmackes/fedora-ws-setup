//! The running side of the Bluetooth screen: one long-lived `bluetoothctl` (it is the pairing agent, so it can ask "is this
//! number the same?" and carry out scan / pair / trust / connect), plus a refresher that looks at the adapter and every
//! device every couple of seconds. Everything that comes back is an [`Event`] on one queue the window drains.
//!
//! Commands only ever reach `bluetoothctl` through [`Cmd::line`] (fixed words and a checked address). The session is closed
//! (scan off, process ended) when it is dropped, which the window does as soon as the screen is no longer on top.

use crate::host::bluetooth::{self as bt, Cmd, Event};
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct BtSession {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    rx: Receiver<Event>,
    tx: Sender<Event>,
    stop: Arc<AtomicBool>,
}

/// Run a one-shot command and return its stdout; `None` when it fails or takes longer than `limit`.
fn capture(program: &str, args: &[&str], limit: Duration) -> Option<String> {
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return st.success().then(|| reader.join().unwrap_or_default()),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The adapter and every known device as they are right now.
pub fn snapshot() -> Event {
    let limit = Duration::from_secs(4);
    let show = capture("bluetoothctl", &["show"], limit).unwrap_or_default();
    let adapter = bt::parse_show(&show);
    if !adapter.present {
        return Event::Snapshot(adapter, Vec::new());
    }
    let listed = capture("bluetoothctl", &["devices"], limit).map(|t| bt::parse_devices(&t)).unwrap_or_default();
    let devices = listed
        .iter()
        .take(80)
        .filter_map(|(mac, name)| capture("bluetoothctl", &["info", mac], limit).and_then(|t| bt::parse_info(mac, name, &t)))
        .collect();
    Event::Snapshot(adapter, devices)
}

impl BtSession {
    /// Start `bluetoothctl` as the agent. `None` when it cannot be started (not installed).
    pub fn start() -> Option<Self> {
        let mut child = Command::new("bluetoothctl").args(["--agent", "KeyboardDisplay"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let mut stdout = child.stdout.take()?;
        let stdin = Arc::new(Mutex::new(child.stdin.take()?));
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));

        // Reader: split the output into lines (the terminal writes \r and \n), and also look at a prompt that is still waiting
        // for an answer ("Confirm passkey 123456 (yes/no): " has no newline).
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut pending = String::new();
                let mut buf = [0u8; 2048];
                loop {
                    let n = match stdout.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    pending.push_str(&String::from_utf8_lossy(&buf[..n]));
                    let (lines, rest) = split_lines(&pending);
                    for l in &lines {
                        if let Some(e) = bt::parse_event(l) {
                            let _ = tx.send(e);
                        }
                    }
                    pending = rest;
                    if let Some(e) = bt::parse_event(&pending).filter(|e| matches!(e, Event::Confirm(_) | Event::PinRequest | Event::Authorize)) {
                        let _ = tx.send(e);
                        pending.clear();
                    }
                }
                let _ = tx.send(Event::NoAdapter);
            });
        }

        // Refresher.
        {
            let tx = tx.clone();
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if tx.send(snapshot()).is_err() {
                        break;
                    }
                    for _ in 0..20 {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            });
        }

        let me = Self { child, stdin, rx, tx, stop };
        me.send_line("pairable on");
        Some(me)
    }

    fn send_line(&self, line: &str) {
        if let Ok(mut w) = self.stdin.lock() {
            let _ = writeln!(w, "{line}");
            let _ = w.flush();
        }
    }

    /// Carry out the screen's commands.
    pub fn run(&self, cmds: Vec<Cmd>) {
        for c in cmds {
            match &c {
                Cmd::Power(true) => {
                    // A soft block (rfkill) stops the adapter powering on; lifting it is allowed for the local session.
                    let _ = Command::new("rfkill").args(["unblock", "bluetooth"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
                    self.send_line("power on");
                }
                Cmd::UseForSound(mac) => self.use_for_sound(mac.clone()),
                Cmd::Rename(mac, name) => {
                    // The device's alias lives on D-Bus (bluetoothctl only renames the adapter). The address was checked and
                    // the name is passed as one argument, never through a shell.
                    if bt::valid_mac(mac) && bt::valid_alias(name) {
                        let path = format!("/org/bluez/hci0/dev_{}", mac.replace(':', "_").to_uppercase());
                        let name = name.trim().to_string();
                        std::thread::spawn(move || {
                            let _ = capture("busctl", &["--system", "set-property", "org.bluez", &path, "org.bluez.Device1", "Alias", "s", &name], Duration::from_secs(4));
                        });
                    }
                }
                other => {
                    if let Some(l) = other.line() {
                        self.send_line(&l);
                    }
                }
            }
        }
    }

    /// Make the device's sink the default output. The sink appears a moment after the connection, so look for it for a few seconds.
    fn use_for_sound(&self, mac: String) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for _ in 0..12 {
                if let Some(sinks) = capture("pactl", &["list", "short", "sinks"], Duration::from_secs(3)) {
                    if let Some(name) = bt::find_sink(&sinks, &mac) {
                        let ok = capture("pactl", &["set-default-sink", &name], Duration::from_secs(3)).is_some();
                        let _ = tx.send(Event::SinkSet(ok));
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(700));
            }
            let _ = tx.send(Event::SinkSet(false));
        });
    }

    /// Everything that happened since the last call.
    pub fn drain(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }
}

impl Drop for BtSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.send_line("scan off");
        self.send_line("quit");
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Complete lines (split at \n or \r) and the unfinished rest.
fn split_lines(s: &str) -> (Vec<String>, String) {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if c == '\n' || c == '\r' {
            if !cur.trim().is_empty() {
                lines.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        } else {
            cur.push(c);
        }
    }
    (lines, cur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_cut_at_both_kinds_of_line_end_and_the_open_prompt_is_kept() {
        let (l, rest) = split_lines("Agent registered\r\n[NEW] Device X\n\r[agent] Confirm passkey 1 (yes/no): ");
        assert_eq!(l, ["Agent registered", "[NEW] Device X"]);
        assert_eq!(rest, "[agent] Confirm passkey 1 (yes/no): ");
    }

    /// With a real adapter: `cargo test -p mde-leanback --lib -- --ignored real_session --nocapture`. Reads only.
    #[test]
    #[ignore]
    fn real_session_registers_the_agent_and_sees_the_adapter() {
        let s = BtSession::start().expect("bluetoothctl");
        let start = Instant::now();
        let (mut ready, mut snap) = (false, false);
        while start.elapsed() < Duration::from_secs(12) && !(ready && snap) {
            for e in s.drain() {
                match e {
                    Event::Ready => ready = true,
                    Event::Snapshot(a, d) => {
                        eprintln!("adapter {:?}, {} devices", a, d.len());
                        for x in d.iter().filter(|x| x.has_real_name()).take(8) {
                            eprintln!("  {} | {:?} | paired {} | rssi {:?}", x.name, x.kind, x.paired, x.rssi);
                        }
                        snap = a.present;
                    }
                    other => eprintln!("event {other:?}"),
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(ready && snap, "ready {ready}, snapshot {snap}");
    }
}
