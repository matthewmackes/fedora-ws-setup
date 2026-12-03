//! The update flow (W1192): check, ask, snapshot, download, apply on reboot, and a way back. A state machine so
//! the order cannot be got wrong: on a Btrfs box **no update starts without a snapshot first** (a failed snapshot
//! stops it); on a box without snapshots the update goes on but says so (`warned_no_snapshot`); the viewer must
//! confirm before anything is downloaded (Q18); after the reboot a failed health check offers the rollback.
//! Pure: the host runs snapper/dnf and reports each step's result here.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available { version: String },
    Snapshotting { version: String },
    Downloading { version: String, pct: u8 },
    /// Downloaded and staged: applies at the next reboot (offline update).
    NeedsReboot { version: String },
    /// The updated system started and passed its health check.
    Done { version: String },
    Failed { reason: String },
    /// The updated system did not come up healthy: offer to go back to the snapshot.
    OfferRollback { version: String },
    RolledBack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrongStep {
    pub from: &'static str,
    pub action: &'static str,
}

pub struct Flow {
    pub state: State,
    snapshots_supported: bool,
    pub warned_no_snapshot: bool,
}

impl Flow {
    pub fn new(snapshots_supported: bool) -> Self {
        Flow { state: State::Idle, snapshots_supported, warned_no_snapshot: false }
    }

    fn name(&self) -> &'static str {
        match self.state {
            State::Idle => "idle",
            State::Checking => "checking",
            State::UpToDate => "up to date",
            State::Available { .. } => "available",
            State::Snapshotting { .. } => "snapshotting",
            State::Downloading { .. } => "downloading",
            State::NeedsReboot { .. } => "needs reboot",
            State::Done { .. } => "done",
            State::Failed { .. } => "failed",
            State::OfferRollback { .. } => "offer rollback",
            State::RolledBack => "rolled back",
        }
    }

    fn wrong(&self, action: &'static str) -> WrongStep {
        WrongStep { from: self.name(), action }
    }

    pub fn start_check(&mut self) -> Result<(), WrongStep> {
        match self.state {
            State::Idle | State::UpToDate | State::Failed { .. } | State::Done { .. } | State::RolledBack | State::Available { .. } => {
                self.state = State::Checking;
                Ok(())
            }
            _ => Err(self.wrong("check")),
        }
    }

    /// The check finished: `Some(version)` when a newer one exists.
    pub fn check_result(&mut self, newer: Option<&str>) -> Result<(), WrongStep> {
        if self.state != State::Checking {
            return Err(self.wrong("check result"));
        }
        self.state = match newer {
            Some(v) => State::Available { version: v.to_string() },
            None => State::UpToDate,
        };
        Ok(())
    }

    /// The viewer said yes. With snapshots the next step is the snapshot; without, straight to the download.
    pub fn confirm(&mut self) -> Result<(), WrongStep> {
        let State::Available { version } = self.state.clone() else { return Err(self.wrong("confirm")) };
        if self.snapshots_supported {
            self.state = State::Snapshotting { version };
        } else {
            self.warned_no_snapshot = true;
            self.state = State::Downloading { version, pct: 0 };
        }
        Ok(())
    }

    /// The snapshot step ended. A failure stops the update: never update without the safety net.
    pub fn snapshot_result(&mut self, ok: Result<(), String>) -> Result<(), WrongStep> {
        let State::Snapshotting { version } = self.state.clone() else { return Err(self.wrong("snapshot result")) };
        self.state = match ok {
            Ok(()) => State::Downloading { version, pct: 0 },
            Err(e) => State::Failed { reason: format!("Could not make a restore point first: {e}. Nothing was changed.") },
        };
        Ok(())
    }

    pub fn progress(&mut self, pct: u8) -> Result<(), WrongStep> {
        match &mut self.state {
            State::Downloading { pct: p, .. } => {
                *p = pct.min(100).max(*p);
                Ok(())
            }
            _ => Err(self.wrong("progress")),
        }
    }

    pub fn download_result(&mut self, ok: Result<(), String>) -> Result<(), WrongStep> {
        let State::Downloading { version, .. } = self.state.clone() else { return Err(self.wrong("download result")) };
        self.state = match ok {
            Ok(()) => State::NeedsReboot { version },
            Err(e) => State::Failed { reason: format!("The update could not be downloaded: {e}") },
        };
        Ok(())
    }

    /// After the reboot: did the updated system pass its health check (the session came up, no crash loop)?
    pub fn boot_result(&mut self, healthy: bool) -> Result<(), WrongStep> {
        let State::NeedsReboot { version } = self.state.clone() else { return Err(self.wrong("boot result")) };
        self.state = if healthy || !self.snapshots_supported { State::Done { version } } else { State::OfferRollback { version } };
        Ok(())
    }

    pub fn rollback_done(&mut self) -> Result<(), WrongStep> {
        match self.state {
            State::OfferRollback { .. } => {
                self.state = State::RolledBack;
                Ok(())
            }
            _ => Err(self.wrong("rollback")),
        }
    }

    /// Cancel before anything has been downloaded.
    pub fn cancel(&mut self) -> bool {
        if matches!(self.state, State::Available { .. }) {
            self.state = State::Idle;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up_to_available(f: &mut Flow) {
        f.start_check().unwrap();
        f.check_result(Some("2026.2")).unwrap();
    }

    #[test]
    fn the_happy_path_with_snapshots_goes_through_the_snapshot_first() {
        let mut f = Flow::new(true);
        up_to_available(&mut f);
        assert_eq!(f.state, State::Available { version: "2026.2".into() });
        f.confirm().unwrap();
        assert!(matches!(f.state, State::Snapshotting { .. }), "snapshot BEFORE download");
        f.snapshot_result(Ok(())).unwrap();
        f.progress(40).unwrap();
        f.progress(20).unwrap();
        assert_eq!(f.state, State::Downloading { version: "2026.2".into(), pct: 40 }, "progress never goes backwards");
        f.download_result(Ok(())).unwrap();
        assert!(matches!(f.state, State::NeedsReboot { .. }));
        f.boot_result(true).unwrap();
        assert_eq!(f.state, State::Done { version: "2026.2".into() });
        assert!(!f.warned_no_snapshot);
    }

    #[test]
    fn a_failed_snapshot_stops_the_update_and_nothing_is_downloaded() {
        let mut f = Flow::new(true);
        up_to_available(&mut f);
        f.confirm().unwrap();
        f.snapshot_result(Err("disk full".into())).unwrap();
        match &f.state {
            State::Failed { reason } => assert!(reason.contains("restore point") && reason.contains("Nothing was changed")),
            s => panic!("{s:?}"),
        }
        assert!(f.progress(10).is_err() && f.download_result(Ok(())).is_err(), "no download step after a failed snapshot");
    }

    #[test]
    fn without_snapshot_support_it_goes_on_but_says_so() {
        let mut f = Flow::new(false);
        up_to_available(&mut f);
        f.confirm().unwrap();
        assert!(matches!(f.state, State::Downloading { pct: 0, .. }) && f.warned_no_snapshot);
        f.download_result(Ok(())).unwrap();
        f.boot_result(false).unwrap();
        assert!(matches!(f.state, State::Done { .. }), "no snapshot, so no rollback to offer");
    }

    #[test]
    fn an_unhealthy_first_boot_offers_the_rollback() {
        let mut f = Flow::new(true);
        up_to_available(&mut f);
        f.confirm().unwrap();
        f.snapshot_result(Ok(())).unwrap();
        f.download_result(Ok(())).unwrap();
        f.boot_result(false).unwrap();
        assert_eq!(f.state, State::OfferRollback { version: "2026.2".into() });
        f.rollback_done().unwrap();
        assert_eq!(f.state, State::RolledBack);
        assert!(f.start_check().is_ok(), "a new check can follow a rollback");
    }

    #[test]
    fn steps_out_of_order_are_refused_and_change_nothing() {
        let mut f = Flow::new(true);
        for r in [f.confirm(), f.snapshot_result(Ok(())), f.download_result(Ok(())), f.boot_result(true), f.rollback_done(), f.check_result(None), f.progress(5)] {
            assert!(r.is_err());
        }
        assert_eq!(f.state, State::Idle);
        up_to_available(&mut f);
        f.confirm().unwrap();
        assert!(f.start_check().is_err(), "no new check while an update is in flight");
        assert_eq!(f.start_check().unwrap_err().from, "snapshotting");
    }

    #[test]
    fn the_viewer_can_decline_and_a_download_failure_is_reported() {
        let mut f = Flow::new(true);
        up_to_available(&mut f);
        assert!(f.cancel() && f.state == State::Idle);
        assert!(!f.cancel());
        up_to_available(&mut f);
        f.confirm().unwrap();
        f.snapshot_result(Ok(())).unwrap();
        f.download_result(Err("connection lost".into())).unwrap();
        assert!(matches!(&f.state, State::Failed { reason } if reason.contains("connection lost")));
        f.start_check().unwrap();
        f.check_result(None).unwrap();
        assert_eq!(f.state, State::UpToDate);
    }
}
