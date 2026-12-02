//! The first-boot wizard (W1191, Q21/Q26): language and time zone, network, pair a phone, media servers, the remote
//! and admin PIN, a name for the box. The model only: which step is showing, what each step needs before Continue,
//! what may be skipped, and progress that survives an interruption (a power cut mid-setup resumes where it stopped).
//! Pure (R5); the screens, and the real work (joining Wi-Fi, pairing), are other tasks.

use leanback::settings::pin::is_valid_pin;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Step {
    Welcome,
    Language,
    Network,
    PairPhone,
    Servers,
    Remote,
    Name,
    Done,
}

impl Step {
    pub const ALL: [Step; 8] = [Step::Welcome, Step::Language, Step::Network, Step::PairPhone, Step::Servers, Step::Remote, Step::Name, Step::Done];

    pub fn title(self) -> &'static str {
        match self {
            Step::Welcome => "Let's set up your MDE TV",
            Step::Language => "Language, time zone and keyboard",
            Step::Network => "Connect to the network",
            Step::PairPhone => "Pair your phone",
            Step::Servers => "Add your media servers",
            Step::Remote => "Your remote and admin PIN",
            Step::Name => "Name this TV",
            Step::Done => "All set",
        }
    }

    /// Steps the viewer may pass over with "Skip" (they can be done later in Settings).
    pub fn skippable(self) -> bool {
        matches!(self, Step::PairPhone | Step::Servers)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Net {
    #[default]
    Unknown,
    Connected,
    /// The viewer chose to go on without a network (Q26); local media still works.
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answers {
    pub language: String,
    /// `auto` = from the network.
    pub timezone: String,
    pub keyboard: String,
    pub net: Net,
    pub phone_paired: bool,
    pub servers: Vec<String>,
    pub pin_set: bool,
    /// The viewer knowingly chose to have no admin PIN.
    pub no_pin: bool,
    pub name: String,
}

impl Default for Answers {
    fn default() -> Self {
        Answers { language: "en_US".into(), timezone: "auto".into(), keyboard: "us".into(), net: Net::Unknown, phone_paired: false, servers: Vec::new(), pin_set: false, no_pin: false, name: String::new() }
    }
}

/// Why Continue is not allowed yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    NeedsNetworkChoice,
    NeedsPin,
    NeedsName,
}

impl Block {
    pub fn message(self) -> &'static str {
        match self {
            Block::NeedsNetworkChoice => "Connect to a network, or choose to continue offline.",
            Block::NeedsPin => "Set an admin PIN, or choose to continue without one.",
            Block::NeedsName => "Give this TV a name.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wizard {
    pub answers: Answers,
    /// Steps already finished, in order. The first unfinished step is where a restart resumes.
    completed: Vec<Step>,
    index: usize,
}

impl Default for Wizard {
    fn default() -> Self {
        Wizard { answers: Answers::default(), completed: Vec::new(), index: 0 }
    }
}

/// `Living Room TV` -> `living-room-tv`: a valid host name (letters, digits, hyphens, at most 63).
pub fn hostname_from_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().to_lowercase().chars() {
        let c = if c == ' ' || c == '_' { '-' } else { c };
        if c.is_ascii_alphanumeric() || c == '-' {
            if !(c == '-' && out.ends_with('-')) {
                out.push(c);
            }
        }
    }
    let out: String = out.trim_matches('-').chars().take(63).collect();
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "mde-tv".into()
    } else {
        out
    }
}

impl Wizard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current(&self) -> Step {
        Step::ALL[self.index.min(Step::ALL.len() - 1)]
    }

    pub fn is_complete(&self) -> bool {
        self.completed.contains(&Step::Done)
    }

    /// 0.0..=1.0 for a progress bar.
    pub fn progress(&self) -> f32 {
        self.index as f32 / (Step::ALL.len() - 1) as f32
    }

    /// Whether Continue may be pressed on the current step, or why not.
    pub fn can_continue(&self) -> Result<(), Block> {
        match self.current() {
            Step::Network if self.answers.net == Net::Unknown => Err(Block::NeedsNetworkChoice),
            Step::Remote if !self.answers.pin_set && !self.answers.no_pin => Err(Block::NeedsPin),
            Step::Name if self.answers.name.trim().is_empty() || self.answers.name.trim().chars().count() > 32 => Err(Block::NeedsName),
            _ => Ok(()),
        }
    }

    pub fn next(&mut self) -> Result<Step, Block> {
        self.can_continue()?;
        self.finish_current();
        Ok(self.current())
    }

    /// Pass over the current step. False (and nothing happens) when it may not be skipped.
    pub fn skip(&mut self) -> bool {
        if !self.current().skippable() {
            return false;
        }
        self.finish_current();
        true
    }

    fn finish_current(&mut self) {
        let s = self.current();
        if !self.completed.contains(&s) {
            self.completed.push(s);
        }
        if self.index + 1 < Step::ALL.len() {
            self.index += 1;
        }
    }

    pub fn back(&mut self) -> bool {
        if self.index == 0 {
            return false;
        }
        self.index -= 1;
        true
    }

    /// The viewer chose a PIN (checked here: 4-8 digits, typed twice the same).
    pub fn set_pin(&mut self, pin: &str, again: &str) -> bool {
        if pin == again && is_valid_pin(pin) {
            self.answers.pin_set = true;
            self.answers.no_pin = false;
            true
        } else {
            false
        }
    }

    pub fn host_name(&self) -> String {
        hostname_from_name(&self.answers.name)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Resume from saved progress; damaged or empty input starts fresh. The position is the first unfinished step,
    /// so an edited or truncated file can never skip a required step.
    pub fn from_json(json: &str) -> Wizard {
        let mut w: Wizard = serde_json::from_str(json).unwrap_or_default();
        w.index = Step::ALL.iter().position(|s| !w.completed.contains(s)).unwrap_or(Step::ALL.len() - 1);
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through_to(w: &mut Wizard, target: Step) {
        while w.current() != target {
            // Satisfy whatever the step needs, then continue.
            w.answers.net = Net::Connected;
            w.answers.pin_set = true;
            w.answers.name = "TV".into();
            w.next().unwrap();
        }
    }

    #[test]
    fn it_starts_at_the_welcome_with_sensible_defaults() {
        let w = Wizard::new();
        assert_eq!(w.current(), Step::Welcome);
        assert_eq!((w.answers.language.as_str(), w.answers.timezone.as_str(), w.answers.net), ("en_US", "auto", Net::Unknown));
        assert!(!w.is_complete() && w.progress() == 0.0);
    }

    #[test]
    fn the_network_step_needs_a_connection_or_an_explicit_offline_choice() {
        let mut w = Wizard::new();
        w.next().unwrap(); // welcome
        w.next().unwrap(); // language has defaults
        assert_eq!(w.current(), Step::Network);
        assert_eq!(w.next(), Err(Block::NeedsNetworkChoice));
        assert_eq!(w.current(), Step::Network, "blocked: still here");
        w.answers.net = Net::Offline;
        assert_eq!(w.next(), Ok(Step::PairPhone));
    }

    #[test]
    fn only_the_phone_and_servers_steps_can_be_skipped() {
        let mut w = Wizard::new();
        assert!(!w.skip(), "welcome");
        through_to(&mut w, Step::PairPhone);
        assert!(w.skip() && w.current() == Step::Servers);
        assert!(w.skip() && w.current() == Step::Remote);
        assert!(!w.skip(), "the PIN step is not skippable");
    }

    #[test]
    fn a_pin_must_be_valid_and_typed_twice_or_the_viewer_opts_out() {
        let mut w = Wizard::new();
        through_to(&mut w, Step::Remote);
        w.answers.pin_set = false;
        assert_eq!(w.can_continue(), Err(Block::NeedsPin));
        assert!(!w.set_pin("12", "12"), "too short");
        assert!(!w.set_pin("1234", "1235"), "mismatch");
        assert!(!w.set_pin("12ab", "12ab"), "not digits");
        assert_eq!(w.can_continue(), Err(Block::NeedsPin));
        assert!(w.set_pin("2468", "2468"));
        assert_eq!(w.can_continue(), Ok(()));
        let mut o = Wizard::new();
        through_to(&mut o, Step::Remote);
        o.answers.pin_set = false;
        o.answers.no_pin = true;
        assert_eq!(o.can_continue(), Ok(()), "knowingly without a PIN");
    }

    #[test]
    fn the_name_is_required_and_becomes_a_valid_host_name() {
        let mut w = Wizard::new();
        through_to(&mut w, Step::Name);
        w.answers.name = "   ".into();
        assert_eq!(w.next(), Err(Block::NeedsName));
        w.answers.name = "x".repeat(33);
        assert_eq!(w.next(), Err(Block::NeedsName), "too long");
        w.answers.name = "Living Room TV".into();
        assert_eq!(w.host_name(), "living-room-tv");
        assert_eq!(w.next(), Ok(Step::Done));
        assert!(!w.is_complete(), "Done is shown, then finished");
        w.next().unwrap();
        assert!(w.is_complete());
    }

    #[test]
    fn host_names_are_cleaned_and_never_empty() {
        assert_eq!(hostname_from_name("Living Room TV"), "living-room-tv");
        assert_eq!(hostname_from_name("  Den__2  "), "den-2");
        assert_eq!(hostname_from_name("Caf\u{e9} & Bar!"), "caf-bar");
        assert_eq!(hostname_from_name("---"), "mde-tv");
        assert_eq!(hostname_from_name(""), "mde-tv");
        let long = hostname_from_name(&"a".repeat(100));
        assert_eq!(long.len(), 63);
        assert!(!hostname_from_name("-a-").starts_with('-') && !hostname_from_name("-a-").ends_with('-'));
    }

    #[test]
    fn back_goes_up_one_step_and_stops_at_the_first() {
        let mut w = Wizard::new();
        assert!(!w.back());
        w.next().unwrap();
        assert!(w.back() && w.current() == Step::Welcome);
    }

    #[test]
    fn an_interrupted_setup_resumes_at_the_first_unfinished_step() {
        let mut w = Wizard::new();
        through_to(&mut w, Step::Servers);
        w.answers.servers.push("jelly.home:8096".into());
        let saved = w.to_json();
        let r = Wizard::from_json(&saved);
        assert_eq!(r.current(), Step::Servers);
        assert_eq!(r.answers.servers, ["jelly.home:8096"]);
        assert_eq!(r.answers.net, Net::Connected, "earlier answers are kept");
    }

    #[test]
    fn damaged_progress_starts_fresh_and_cannot_skip_a_required_step() {
        assert_eq!(Wizard::from_json("{ broken").current(), Step::Welcome);
        assert_eq!(Wizard::from_json("").current(), Step::Welcome);
        // A hand-edited file that claims step 3 is finished but not the earlier ones resumes at the earlier one.
        let tampered = r#"{"answers":{},"completed":["Network"],"index":7}"#;
        assert_eq!(Wizard::from_json(tampered).current(), Step::Welcome);
    }
}
