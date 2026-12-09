//! Podcast playback state on the set-top: what is playing (for the full-screen episode card), where to resume, the speed and
//! the sleep timer. The window's media layer drives [`Session`] about twice a second; the Podcasts screen reads [`status`].

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What the episode card needs to know about the episode that is playing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub track_id: String,
    pub pos: u64,
    pub dur: u64,
    pub playing: bool,
    pub rate: f64,
    /// The sleep length chosen (0 = off) and the minutes left of it.
    pub sleep_min: u32,
    pub sleep_left_min: Option<u32>,
}

static STATUS: Mutex<Option<Status>> = Mutex::new(None);

pub fn publish(s: Option<Status>) {
    if let Ok(mut g) = STATUS.lock() {
        *g = s;
    }
}

static ART: Mutex<Option<String>> = Mutex::new(None);

/// The artwork of the episode (or its show) that was last started, for the corner player.
pub fn set_art(url: Option<String>) {
    if let Ok(mut g) = ART.lock() {
        *g = url;
    }
}

pub fn art() -> Option<String> {
    ART.lock().ok().and_then(|g| g.clone())
}

/// The playing podcast episode's state, if one is playing or paused.
pub fn status() -> Option<Status> {
    STATUS.lock().ok().and_then(|g| g.clone())
}

/// One listening session. The speed and the sleep timer outlive a single episode (they are the listener's, not the episode's).
pub struct Session {
    pub track_id: String,
    pub rate: f64,
    pub sleep_min: u32,
    sleep_deadline: Option<Instant>,
    resume_done: bool,
    /// Ticks to wait after a resume seek before changing speed (a rate change seeks from the current position).
    rate_wait: u8,
    finished: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self { track_id: String::new(), rate: 1.0, sleep_min: 0, sleep_deadline: None, resume_done: false, rate_wait: 0, finished: false }
    }
}

/// What a tick asks the media layer to do.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub seek_to: Option<u64>,
    pub set_rate: Option<f64>,
    pub mark_played: bool,
    pub sleep_now: bool,
}

impl Session {
    /// A new episode starts: its resume position is armed and the per-episode flags reset.
    pub fn start(&mut self, track_id: &str) {
        self.track_id = track_id.to_string();
        self.resume_done = false;
        self.rate_wait = 0;
        self.finished = false;
        nm::podcasts::arm_resume(track_id);
    }

    pub fn active(&self) -> bool {
        !self.track_id.is_empty()
    }

    pub fn stop(&mut self) {
        self.track_id.clear();
        publish(None);
    }

    /// Step the speed; returns the new rate.
    pub fn cycle_speed(&mut self) -> f64 {
        self.rate = nm::leanback::podcasts::next_speed(self.rate);
        self.rate_wait = 1;
        self.rate
    }

    /// Step the sleep timer; returns the minutes now set (0 = off).
    pub fn cycle_sleep(&mut self, now: Instant) -> u32 {
        self.sleep_min = nm::leanback::podcasts::next_sleep(self.sleep_min);
        self.sleep_deadline = (self.sleep_min > 0).then(|| now + Duration::from_secs(self.sleep_min as u64 * 60));
        self.sleep_min
    }

    /// Minutes left on the sleep timer, rounded up.
    pub fn sleep_left_min(&self, now: Instant) -> Option<u32> {
        self.sleep_deadline.map(|d| (d.saturating_duration_since(now).as_secs() as u32).div_ceil(60))
    }

    /// Decide what to do now, given the position, the length (0 until known) and the time. Pure: the caller does the work.
    pub fn plan(&mut self, pos: u64, dur: u64, now: Instant) -> Plan {
        let mut plan = Plan::default();
        if !self.active() {
            return plan;
        }
        if dur > 0 && !self.resume_done {
            self.resume_done = true;
            plan.seek_to = nm::podcasts::take_resume(&self.track_id, pos, dur);
            self.rate_wait = if plan.seek_to.is_some() { 3 } else { 1 };
        }
        if self.resume_done && self.rate_wait > 0 {
            self.rate_wait -= 1;
            if self.rate_wait == 0 && (self.rate - 1.0).abs() > 0.01 {
                plan.set_rate = Some(self.rate);
            }
        }
        if !self.finished && nm::leanback::podcasts::is_finished(pos, dur) {
            self.finished = true;
            plan.mark_played = true;
        }
        if self.sleep_deadline.is_some_and(|d| now >= d) {
            self.sleep_deadline = None;
            self.sleep_min = 0;
            plan.sleep_now = true;
        }
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_episode_resets_what_belongs_to_it_but_keeps_the_listeners_speed_and_sleep() {
        let mut s = Session::default();
        s.start("pc:a");
        s.cycle_speed();
        let now = Instant::now();
        s.cycle_sleep(now);
        s.finished = true;
        s.start("pc:b");
        assert_eq!(s.track_id, "pc:b");
        assert!(!s.finished && !s.resume_done);
        assert_eq!((s.rate, s.sleep_min), (1.25, 15));
    }

    #[test]
    fn the_speed_is_applied_once_the_episode_length_is_known_and_a_changed_speed_applies_next_tick() {
        let mut s = Session::default();
        s.start("pc:no-saved-position");
        s.rate = 1.5;
        let now = Instant::now();
        assert_eq!(s.plan(0, 0, now), Plan::default(), "length not known yet: nothing to do");
        assert_eq!(s.plan(1, 600, now).set_rate, Some(1.5), "known: speed applied");
        assert_eq!(s.plan(2, 600, now).set_rate, None, "once only");
        s.cycle_speed();
        assert_eq!(s.plan(3, 600, now).set_rate, Some(1.75));
    }

    #[test]
    fn finishing_marks_played_once_and_the_sleep_timer_fires_once() {
        let mut s = Session::default();
        s.start("pc:x");
        let t0 = Instant::now();
        s.cycle_sleep(t0);
        assert_eq!(s.sleep_left_min(t0), Some(15));
        let p = s.plan(3590, 3600, t0);
        assert!(p.mark_played && !p.sleep_now);
        assert!(!s.plan(3595, 3600, t0).mark_played, "only once");
        let later = t0 + Duration::from_secs(16 * 60);
        assert!(s.plan(100, 3600, later).sleep_now);
        assert!(!s.plan(101, 3600, later).sleep_now, "once");
        assert_eq!(s.sleep_min, 0);
    }

    #[test]
    fn nothing_happens_without_an_episode() {
        let mut s = Session::default();
        assert_eq!(s.plan(10, 100, Instant::now()), Plan::default());
        s.cycle_sleep(Instant::now());
        s.stop();
        assert!(status().is_none());
    }
}
