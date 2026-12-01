//! The tour engine for WNY Now (W985): left alone, the screen tours by itself, spotlighting in turn the
//! weather, notable aircraft, bridge waits, alerts, headlines and cameras, with an overview beat every few
//! stops. Any input pauses it and hands over control; after 60 s of quiet it resumes from where the view is.
//!
//! This is the planner and clock only: it says WHICH stop is current and for how long. What a stop looks like
//! (the map flying to the subject, the card wiping in) is the view's job (W986). Pure, with injected time.

use super::aircraft::Aircraft;
use super::border::{Crossing, Wait};
use super::geo::miles_from_buffalo;
use super::weather::{Alert, Severity};

/// How long an ordinary stop lasts.
pub const BASE_MS: u64 = 12_000;
/// An alert, a lake-effect stop and an aircraft emergency get this much longer.
pub const URGENT_FACTOR: f64 = 1.5;
/// The overview beat and the opening title card.
pub const OVERVIEW_MS: u64 = 6_000;
pub const INTRO_MS: u64 = 8_000;
/// An overview beat is inserted after this many stops (3 or 4: alternating, so it does not feel metronomic).
pub const OVERVIEW_EVERY: [usize; 2] = [3, 4];
/// Input pauses the tour; it resumes after this long without any.
pub const RESUME_AFTER_MS: u64 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Stop {
    /// The whole scope, all layers, for orientation.
    Overview,
    /// The situation summary as a title card that opens each cycle.
    Intro,
    /// The weather hero: temperature, wind, the radar loop.
    Weather,
    /// A notable aircraft, by its hex code.
    Aircraft(String),
    /// The border crossings' waits.
    Bridges,
    /// An active alert, by id.
    Alert(String),
    /// Lake-effect snow mode (W993).
    LakeEffect,
    /// A headline, by its index in the ticker's list.
    Headline(usize),
    /// A live camera, by id.
    Camera(String),
    /// One border crossing, by name (a click or OK on its pin): every lane type, hours, and the last hours of waits.
    Bridge(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub stop: Stop,
    pub ms: u64,
}

/// What the planner can choose from.
#[derive(Debug, Clone, Default)]
pub struct Inputs<'a> {
    pub alerts: &'a [Alert],
    pub aircraft: &'a [Aircraft],
    pub crossings: &'a [Crossing],
    pub headlines: usize,
    /// Ids of cameras that are live (fresh picture), nearest first.
    pub cameras: &'a [String],
    pub radar: bool,
    pub have_weather: bool,
}

fn urgent(ms: u64) -> u64 {
    (ms as f64 * URGENT_FACTOR) as u64
}

/// Aircraft worth a stop, best first: an emergency, then low and close (an approach or departure), then
/// fast and high. At most `limit`.
pub fn notable_aircraft<'a>(list: &'a [Aircraft], limit: usize) -> Vec<&'a Aircraft> {
    let mut scored: Vec<(f64, &Aircraft)> = list
        .iter()
        .filter(|a| !a.on_ground)
        .map(|a| {
            let miles = miles_from_buffalo(a.pos);
            let alt = a.altitude_ft.unwrap_or(30_000) as f64;
            let mut score = 0.0;
            if a.emergency {
                score += 1000.0;
            }
            if alt < 8_000.0 && miles < 20.0 {
                score += 100.0 - alt / 100.0 - miles; // low and near: lower and closer is better
            }
            score += a.ground_speed_kt.unwrap_or(0.0) / 20.0 + alt / 5_000.0;
            (score, a)
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.1.hex.cmp(&b.1.hex)));
    scored.into_iter().take(limit).map(|(_, a)| a).collect()
}

fn has_wait(crossings: &[Crossing]) -> bool {
    crossings.iter().any(|c| matches!(c.passenger, Wait::Delay { .. }))
}

/// The stops of one cycle, in order. Empty things are left out (no bridges card without a known wait, no camera
/// stop without a live camera, no alert stop without an alert). `cycle` rotates which aircraft, headline and
/// camera are chosen, so successive cycles show different things. Every cycle opens with the Intro.
pub fn plan_cycle(i: &Inputs, cycle: u32) -> Vec<Planned> {
    let mut core: Vec<Planned> = Vec::new();
    let mut push = |stop: Stop, ms: u64| core.push(Planned { stop, ms });

    // Alerts lead (worst first); a Severe or worse alert is visited again mid-cycle.
    let mut alerts: Vec<&Alert> = i.alerts.iter().collect();
    alerts.sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.id.cmp(&b.id)));
    let lake_effect = alerts.iter().any(|a| super::weather::is_lake_effect(a));
    if lake_effect {
        push(Stop::LakeEffect, urgent(BASE_MS));
    }
    for a in alerts.iter().filter(|a| !super::weather::is_lake_effect(a)).take(3) {
        push(Stop::Alert(a.id.clone()), urgent(BASE_MS));
    }
    if i.have_weather {
        push(Stop::Weather, BASE_MS);
    }
    // Aircraft: up to two, rotated by cycle among the notable ones (an emergency is always first and longer).
    let pool = notable_aircraft(i.aircraft, 6);
    if let Some(first) = pool.first() {
        if first.emergency {
            push(Stop::Aircraft(first.hex.clone()), urgent(BASE_MS));
        } else {
            let k = cycle as usize % pool.len();
            push(Stop::Aircraft(pool[k].hex.clone()), BASE_MS);
        }
        if pool.len() > 1 && !first.emergency {
            let k = (cycle as usize + 1) % pool.len();
            if pool[k].hex != pool[cycle as usize % pool.len()].hex {
                push(Stop::Aircraft(pool[k].hex.clone()), BASE_MS);
            }
        }
    }
    if has_wait(i.crossings) {
        push(Stop::Bridges, BASE_MS);
    }
    if i.headlines > 0 {
        push(Stop::Headline(cycle as usize % i.headlines), BASE_MS);
    }
    if !i.cameras.is_empty() {
        for k in 0..i.cameras.len().min(2) {
            push(Stop::Camera(i.cameras[(cycle as usize + k) % i.cameras.len()].clone()), BASE_MS);
        }
    }
    // A Severe or worse alert gets a second visit near the middle of the cycle.
    if let Some(a) = alerts.iter().find(|a| a.severity >= Severity::Severe && !super::weather::is_lake_effect(a)) {
        let mid = core.len() / 2;
        core.insert(mid, Planned { stop: Stop::Alert(a.id.clone()), ms: urgent(BASE_MS) });
    }

    // The Intro opens the cycle; an overview beat after every 3rd or 4th stop.
    let mut out = vec![Planned { stop: Stop::Intro, ms: INTRO_MS }];
    let (mut since, mut which) = (0usize, 0usize);
    for p in core {
        out.push(p);
        since += 1;
        if since >= OVERVIEW_EVERY[which % 2] {
            out.push(Planned { stop: Stop::Overview, ms: OVERVIEW_MS });
            since = 0;
            which += 1;
        }
    }
    if out.last().is_some_and(|p| p.stop != Stop::Overview) {
        out.push(Planned { stop: Stop::Overview, ms: OVERVIEW_MS });
    }
    out
}

/// Where the tour is in its clock.
#[derive(Debug, Clone, PartialEq)]
enum Mode {
    /// Running.
    Touring,
    /// The user took over (input); it resumes `RESUME_AFTER_MS` after `since`.
    Paused { since: u64 },
    /// Switched off (the Play/Pause key or Settings); only the user turns it back on.
    Off,
}

#[derive(Debug)]
pub struct Tour {
    mode: Mode,
    plan: Vec<Planned>,
    idx: usize,
    started_ms: u64,
    /// How much of the current stop had elapsed when it was paused, so it resumes rather than restarts.
    held_ms: u64,
    cycle: u32,
}

impl Default for Tour {
    fn default() -> Self {
        Tour { mode: Mode::Touring, plan: vec![], idx: 0, started_ms: 0, held_ms: 0, cycle: 0 }
    }
}

impl Tour {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tour is running right now (not paused by input and not switched off).
    pub fn is_touring(&self) -> bool {
        self.mode == Mode::Touring
    }

    pub fn is_off(&self) -> bool {
        self.mode == Mode::Off
    }

    /// The map was opened: start the tour afresh from its first stop, whatever state a past visit left it in (paused by a key,
    /// part-way through a cycle). A tour the user switched off stays off.
    pub fn restart(&mut self) {
        if self.mode != Mode::Off {
            *self = Tour::new();
        }
    }

    pub fn cycle(&self) -> u32 {
        self.cycle
    }

    /// The Play/Pause key and the Menu's "Tour on/off": switches the tour off or back on.
    pub fn toggle(&mut self, now_ms: u64) {
        self.mode = match self.mode {
            Mode::Off => {
                self.started_ms = now_ms.saturating_sub(self.held_ms);
                Mode::Touring
            }
            _ => {
                self.held_ms = self.elapsed(now_ms);
                Mode::Off
            }
        };
    }

    /// Make the tour run now, from whatever it was doing: an off tour carries on where it was, a paused one begins
    /// a fresh stop. (The fullscreen console forces the tour on this way.)
    pub fn start(&mut self, now_ms: u64) {
        match self.mode {
            Mode::Touring => {}
            Mode::Off => {
                self.started_ms = now_ms.saturating_sub(self.held_ms);
                self.mode = Mode::Touring;
            }
            Mode::Paused { .. } => {
                self.held_ms = 0;
                self.started_ms = now_ms;
                self.mode = Mode::Touring;
            }
        }
    }

    /// Switch the tour off, keeping its place (the opposite of the Off case of `start`).
    pub fn stop(&mut self, now_ms: u64) {
        if self.mode != Mode::Off {
            self.held_ms = self.elapsed(now_ms);
            self.mode = Mode::Off;
        }
    }

    /// Any key or pointer input: pauses a running tour (an off tour stays off) and restarts the quiet timer
    /// of a paused one.
    pub fn input(&mut self, now_ms: u64) {
        match self.mode {
            Mode::Touring => {
                self.held_ms = self.elapsed(now_ms);
                self.mode = Mode::Paused { since: now_ms };
            }
            Mode::Paused { .. } => self.mode = Mode::Paused { since: now_ms },
            Mode::Off => {}
        }
    }

    fn elapsed(&self, now_ms: u64) -> u64 {
        match self.mode {
            Mode::Touring => now_ms.saturating_sub(self.started_ms),
            _ => self.held_ms,
        }
    }

    /// The stop now on and how far through it we are (0.0 to 1.0). `None` before the first `tick`.
    pub fn current(&self, now_ms: u64) -> Option<(&Planned, f64)> {
        let p = self.plan.get(self.idx)?;
        Some((p, (self.elapsed(now_ms) as f64 / p.ms.max(1) as f64).clamp(0.0, 1.0)))
    }

    /// Advance the clock. Plans a cycle when there is none, moves on when the stop's time is up (replanning from the
    /// fresh `inputs` at the end of a cycle), and resumes after the quiet period. Returns true when the current stop
    /// changed (the view should fly to the new one).
    pub fn tick(&mut self, now_ms: u64, inputs: &Inputs) -> bool {
        if let Mode::Paused { since } = self.mode {
            if now_ms.saturating_sub(since) >= RESUME_AFTER_MS {
                // Resume from the current view: begin a fresh stop rather than finishing a half-seen one.
                self.mode = Mode::Touring;
                self.held_ms = 0;
                self.started_ms = now_ms;
                return true;
            }
            return false;
        }
        if self.mode == Mode::Off {
            return false;
        }
        if self.plan.is_empty() {
            self.plan = plan_cycle(inputs, self.cycle);
            self.idx = 0;
            self.started_ms = now_ms;
            return true;
        }
        let ms = self.plan[self.idx].ms;
        if now_ms.saturating_sub(self.started_ms) >= ms {
            self.advance(now_ms, inputs);
            return true;
        }
        false
    }

    fn advance(&mut self, now_ms: u64, inputs: &Inputs) {
        self.idx += 1;
        self.held_ms = 0;
        self.started_ms = now_ms;
        if self.idx >= self.plan.len() {
            self.cycle = self.cycle.wrapping_add(1);
            self.plan = plan_cycle(inputs, self.cycle);
            self.idx = 0;
        }
    }

    /// Skip to the next stop now (Right on a remote while touring).
    pub fn skip(&mut self, now_ms: u64, inputs: &Inputs) {
        if self.plan.is_empty() {
            return;
        }
        self.advance(now_ms, inputs);
        if matches!(self.mode, Mode::Paused { .. } | Mode::Off) {
            self.held_ms = 0;
        }
    }

    /// Put a stop first right now (an alert takeover returns to the tour after it): the tour carries on from there
    /// with the rest of the plan.
    pub fn interrupt(&mut self, stop: Stop, ms: u64, now_ms: u64) {
        let at = self.idx.min(self.plan.len());
        self.plan.insert(at, Planned { stop, ms });
        self.idx = at;
        self.held_ms = 0;
        self.started_ms = now_ms;
        if self.mode != Mode::Off {
            self.mode = Mode::Touring;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::scenario::{build, Fixture, Scenario};

    fn inputs<'a>(f: &'a Fixture, cams: &'a [String]) -> Inputs<'a> {
        Inputs { alerts: &f.alerts, aircraft: &f.aircraft, crossings: &f.crossings, headlines: f.news.len(), cameras: cams, radar: true, have_weather: true }
    }

    fn cams() -> Vec<String> {
        vec!["cam:dt1".into(), "cam:peace".into(), "cam:niagara".into()]
    }

    fn kinds(p: &[Planned]) -> Vec<&Stop> {
        p.iter().map(|x| &x.stop).collect()
    }

    #[test]
    fn a_cycle_opens_with_the_intro_and_covers_weather_aircraft_bridges_headlines_and_cameras() {
        let f = build(Scenario::Calm);
        let c = cams();
        let p = plan_cycle(&inputs(&f, &c), 0);
        assert_eq!(p[0], Planned { stop: Stop::Intro, ms: INTRO_MS });
        let k = kinds(&p);
        assert!(k.contains(&&Stop::Weather) && k.contains(&&Stop::Bridges));
        assert!(k.iter().any(|s| matches!(s, Stop::Aircraft(_))));
        assert!(k.iter().any(|s| matches!(s, Stop::Headline(_))));
        assert!(k.iter().any(|s| matches!(s, Stop::Camera(_))));
        assert!(!k.iter().any(|s| matches!(s, Stop::Alert(_) | Stop::LakeEffect)), "a calm day has no alert stops");
        assert_eq!(k.last().unwrap(), &&Stop::Overview, "it ends on an overview beat");
        // An ordinary stop is 12 s.
        assert_eq!(p.iter().find(|x| x.stop == Stop::Weather).unwrap().ms, BASE_MS);
    }

    #[test]
    fn empty_things_are_skipped_not_shown_as_empty_cards() {
        let mut f = build(Scenario::Calm);
        f.crossings.iter_mut().for_each(|c| c.passenger = Wait::Unknown);
        f.aircraft.clear();
        f.news.clear();
        let none: Vec<String> = vec![];
        let p = plan_cycle(&inputs(&f, &none), 0);
        let k = kinds(&p);
        assert!(!k.contains(&&Stop::Bridges), "no known wait, no bridges card");
        assert!(!k.iter().any(|s| matches!(s, Stop::Aircraft(_) | Stop::Headline(_) | Stop::Camera(_))));
        assert!(k.contains(&&Stop::Weather) && k.contains(&&Stop::Intro), "weather and the intro always remain");
        // Nothing at all still plans a valid, short cycle (never empty, never a panic).
        let empty = Inputs::default();
        let q = plan_cycle(&empty, 0);
        assert_eq!(kinds(&q), vec![&Stop::Intro, &Stop::Overview]);
    }

    #[test]
    fn alerts_lead_get_more_time_and_a_severe_one_is_visited_twice() {
        let f = build(Scenario::Storm);
        let c = cams();
        let p = plan_cycle(&inputs(&f, &c), 0);
        let alert_stops: Vec<&Planned> = p.iter().filter(|x| matches!(x.stop, Stop::Alert(_))).collect();
        assert!(alert_stops.len() >= 3, "{} alert stops", alert_stops.len());
        assert!(alert_stops.iter().all(|x| x.ms == (BASE_MS as f64 * URGENT_FACTOR) as u64), "urgent stops last 18 s");
        // The first real stop after the intro is the worst alert.
        assert!(matches!(&p[1].stop, Stop::Alert(_)));
        // A Severe alert appears twice (once up front and once mid-cycle).
        let mut counts = std::collections::HashMap::new();
        for x in &p {
            if let Stop::Alert(id) = &x.stop {
                *counts.entry(id.clone()).or_insert(0) += 1;
            }
        }
        assert!(counts.values().any(|n| *n == 2), "{counts:?}");
    }

    #[test]
    fn lake_effect_gets_its_own_urgent_stop() {
        let f = build(Scenario::LakeEffect);
        let c = cams();
        let p = plan_cycle(&inputs(&f, &c), 0);
        assert_eq!(p[1].stop, Stop::LakeEffect);
        assert_eq!(p[1].ms, 18_000);
        assert!(!kinds(&p).iter().any(|s| matches!(s, Stop::Alert(id) if id == "le-1")), "the warning is the LakeEffect stop, not a second one");
    }

    #[test]
    fn an_emergency_aircraft_is_picked_first_and_stays_longer() {
        let f = build(Scenario::Emergency);
        let c = cams();
        let p = plan_cycle(&inputs(&f, &c), 0);
        let first = p.iter().find(|x| matches!(x.stop, Stop::Aircraft(_))).unwrap();
        assert_eq!(first.stop, Stop::Aircraft("c0ffee".into()));
        assert_eq!(first.ms, 18_000);
        let pick = notable_aircraft(&f.aircraft, 3);
        assert_eq!(pick[0].hex, "c0ffee");
        assert!(notable_aircraft(&[], 3).is_empty());
        // Planes on the ground are never notable.
        let mut g = f.aircraft.clone();
        g.iter_mut().for_each(|a| a.on_ground = true);
        assert!(notable_aircraft(&g, 3).is_empty());
    }

    #[test]
    fn an_overview_beat_comes_after_every_third_or_fourth_stop() {
        let f = build(Scenario::Storm);
        let c = cams();
        let p = plan_cycle(&inputs(&f, &c), 0);
        let mut gap = 0usize;
        let mut gaps = vec![];
        for x in p.iter().skip(1) {
            if x.stop == Stop::Overview {
                gaps.push(gap);
                gap = 0;
            } else {
                gap += 1;
            }
        }
        assert!(gaps.len() >= 2, "{gaps:?}");
        assert!(gaps.iter().take(gaps.len() - 1).all(|g| *g == 3 || *g == 4), "{gaps:?}");
        assert!(p.iter().filter(|x| x.stop == Stop::Overview).all(|x| x.ms == OVERVIEW_MS));
    }

    #[test]
    fn successive_cycles_rotate_the_aircraft_headline_and_cameras_and_are_deterministic() {
        let f = build(Scenario::Calm);
        let c = cams();
        let a = plan_cycle(&inputs(&f, &c), 0);
        assert_eq!(a, plan_cycle(&inputs(&f, &c), 0), "same inputs, same plan");
        let b = plan_cycle(&inputs(&f, &c), 1);
        assert_ne!(a, b, "the next cycle shows different things");
        let head = |p: &[Planned]| p.iter().find_map(|x| if let Stop::Headline(i) = x.stop { Some(i) } else { None });
        assert_ne!(head(&a), head(&b));
        let cam = |p: &[Planned]| p.iter().find_map(|x| if let Stop::Camera(c) = &x.stop { Some(c.clone()) } else { None });
        assert_ne!(cam(&a), cam(&b));
    }

    #[test]
    fn the_clock_steps_through_the_plan_at_each_stops_duration_and_replans_at_the_end() {
        let f = build(Scenario::Calm);
        let c = cams();
        let i = inputs(&f, &c);
        let mut t = Tour::new();
        assert!(t.current(0).is_none());
        assert!(t.tick(1_000, &i), "the first tick plans and starts the intro");
        assert_eq!(t.current(1_000).unwrap().0.stop, Stop::Intro);
        assert!(!t.tick(1_000 + INTRO_MS - 1, &i));
        let (p, prog) = t.current(1_000 + 4_000).unwrap();
        assert_eq!(p.stop, Stop::Intro);
        assert!((prog - 0.5).abs() < 1e-9, "half way through the 8 s intro");
        assert!(t.tick(1_000 + INTRO_MS, &i), "moves on when its time is up");
        assert_ne!(t.current(1_000 + INTRO_MS).unwrap().0.stop, Stop::Intro);
        // Run a whole cycle and into the next.
        let mut now = 1_000 + INTRO_MS;
        let cycle0 = t.cycle();
        for _ in 0..200 {
            now += 1_000;
            t.tick(now, &i);
            if t.cycle() > cycle0 {
                break;
            }
        }
        assert_eq!(t.cycle(), cycle0 + 1, "a new cycle begins");
        assert_eq!(t.current(now).unwrap().0.stop, Stop::Intro, "and opens with the intro again");
    }

    #[test]
    fn input_pauses_the_tour_and_it_resumes_after_sixty_quiet_seconds_with_a_fresh_stop() {
        let f = build(Scenario::Calm);
        let c = cams();
        let i = inputs(&f, &c);
        let mut t = Tour::new();
        t.tick(0, &i);
        t.tick(INTRO_MS, &i);
        let stop_before = t.current(INTRO_MS + 3_000).unwrap().0.stop.clone();
        t.input(INTRO_MS + 3_000);
        assert!(!t.is_touring());
        // While paused the stop does not advance, even long after its time.
        assert!(!t.tick(INTRO_MS + 30_000, &i));
        assert_eq!(t.current(INTRO_MS + 30_000).unwrap().0.stop, stop_before);
        // More input restarts the quiet timer.
        t.input(INTRO_MS + 50_000);
        assert!(!t.tick(INTRO_MS + 50_000 + 59_000, &i), "not yet: 59 s since the last input");
        assert!(t.tick(INTRO_MS + 50_000 + 60_000, &i), "60 s of quiet: it resumes");
        assert!(t.is_touring());
        let (_, prog) = t.current(INTRO_MS + 50_000 + 60_000).unwrap();
        assert_eq!(prog, 0.0, "from a fresh stop");
    }

    #[test]
    fn play_pause_switches_it_off_and_on_and_input_does_not_wake_an_off_tour() {
        let f = build(Scenario::Calm);
        let c = cams();
        let i = inputs(&f, &c);
        let mut t = Tour::new();
        t.tick(0, &i);
        t.toggle(2_000);
        assert!(t.is_off() && !t.is_touring());
        t.input(3_000);
        assert!(t.is_off(), "input leaves an off tour off");
        assert!(!t.tick(10_000_000, &i), "and it never resumes by itself");
        t.toggle(20_000);
        assert!(t.is_touring());
        let (_, prog) = t.current(20_000).unwrap();
        assert!((prog - 2_000.0 / INTRO_MS as f64).abs() < 1e-9, "it carries on from where it was: {prog}");
    }

    #[test]
    fn start_runs_an_off_tour_from_where_it_was_and_a_paused_one_from_a_fresh_stop_and_stop_keeps_the_place() {
        let f = build(Scenario::Calm);
        let c = cams();
        let i = inputs(&f, &c);
        let mut t = Tour::new();
        t.tick(0, &i);
        t.stop(3_000);
        assert!(t.is_off());
        t.start(50_000);
        assert!(t.is_touring());
        assert!((t.current(50_000).unwrap().1 - 3_000.0 / INTRO_MS as f64).abs() < 1e-9, "carries on from 3 s in");
        // Paused by input: starts a fresh stop.
        t.input(51_000);
        t.start(52_000);
        assert!(t.is_touring());
        assert_eq!(t.current(52_000).unwrap().1, 0.0);
        // Already running: nothing changes. Stopping twice is harmless.
        t.start(53_000);
        assert!((t.current(53_000).unwrap().1 - 1_000.0 / INTRO_MS as f64).abs() < 1e-9);
        t.stop(54_000);
        t.stop(90_000);
        assert!((t.current(99_000).unwrap().1 - 2_000.0 / INTRO_MS as f64).abs() < 1e-9, "the second stop did not move the place");
    }

    #[test]
    fn skip_moves_to_the_next_stop_and_interrupt_puts_a_stop_first() {
        let f = build(Scenario::Calm);
        let c = cams();
        let i = inputs(&f, &c);
        let mut t = Tour::new();
        t.tick(0, &i);
        t.skip(1_000, &i);
        assert_eq!(t.current(1_000).unwrap().1, 0.0);
        assert_ne!(t.current(1_000).unwrap().0.stop, Stop::Intro);
        let after = t.current(1_000).unwrap().0.stop.clone();
        t.interrupt(Stop::Alert("w-1".into()), 18_000, 2_000);
        let (p, prog) = t.current(2_000).unwrap();
        assert_eq!((p.stop.clone(), p.ms, prog), (Stop::Alert("w-1".into()), 18_000, 0.0));
        // When the takeover ends, the tour carries on with the stop that was next.
        t.tick(2_000 + 18_000, &i);
        assert_eq!(t.current(20_000).unwrap().0.stop, after);
        // An interrupt wakes a paused tour (an alert takes the screen) but not an off one.
        t.input(21_000);
        t.interrupt(Stop::Alert("w-2".into()), 18_000, 22_000);
        assert!(t.is_touring());
        t.toggle(23_000);
        t.interrupt(Stop::Alert("w-3".into()), 18_000, 24_000);
        assert!(t.is_off());
    }

    #[test]
    fn opening_the_map_restarts_a_paused_tour_but_never_turns_an_off_tour_on() {
        let mut t = Tour::new();
        t.input(1_000);
        assert!(!t.is_touring(), "a key paused it");
        t.restart();
        assert!(t.is_touring(), "reopening starts it again");
        t.toggle(2_000);
        assert!(t.is_off());
        t.restart();
        assert!(t.is_off(), "the owner's off switch is respected");
    }
}
