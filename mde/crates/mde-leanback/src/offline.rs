//! Offline resilience (W1194): what the box says and shows when the network or a server is gone. Home must stay
//! usable from cached pictures and stored media (the rail filters to what is on the box, W1187), and the viewer
//! is told plainly what is wrong with a retry, never a stack trace. Pure: the host feeds reachability in.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub reachable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Online,
    /// The network is up but some servers do not answer.
    Degraded,
    /// No network at all, or no server answers.
    Offline,
}

pub fn mode(network_up: bool, servers: &[Server]) -> Mode {
    if !network_up {
        return Mode::Offline;
    }
    if servers.is_empty() {
        return Mode::Online;
    }
    let up = servers.iter().filter(|s| s.reachable).count();
    match up {
        n if n == servers.len() => Mode::Online,
        0 => Mode::Offline,
        _ => Mode::Degraded,
    }
}

/// The banner on Home, or None when everything works.
pub fn banner(network_up: bool, servers: &[Server]) -> Option<String> {
    match mode(network_up, servers) {
        Mode::Online => None,
        Mode::Offline if !network_up => Some("No network. Showing what is stored on this TV.".into()),
        Mode::Offline => Some("Your servers are not answering. Showing what is stored on this TV.".into()),
        Mode::Degraded => {
            let down: Vec<&str> = servers.iter().filter(|s| !s.reachable).map(|s| s.name.as_str()).collect();
            Some(match down.as_slice() {
                [one] => format!("{one} is not answering."),
                [a, b] => format!("{a} and {b} are not answering."),
                many => format!("{} servers are not answering.", many.len()),
            })
        }
    }
}

/// Whether Home should filter to stored media only.
pub fn stored_only(network_up: bool, servers: &[Server]) -> bool {
    mode(network_up, servers) == Mode::Offline
}

/// Retry delay in seconds after `failures` in a row: 5, 10, 20, 40 ... capped at 5 minutes.
pub fn retry_delay_secs(failures: u32) -> u64 {
    (5u64 << failures.min(6)).min(300)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(name: &str, up: bool) -> Server {
        Server { name: name.into(), reachable: up }
    }

    #[test]
    fn the_mode_follows_the_network_and_how_many_servers_answer() {
        assert_eq!(mode(true, &[s("A", true), s("B", true)]), Mode::Online);
        assert_eq!(mode(true, &[]), Mode::Online, "no servers is not an outage");
        assert_eq!(mode(true, &[s("A", true), s("B", false)]), Mode::Degraded);
        assert_eq!(mode(true, &[s("A", false)]), Mode::Offline);
        assert_eq!(mode(false, &[s("A", true)]), Mode::Offline, "no network beats a stale reachable flag");
    }

    #[test]
    fn the_banner_says_what_is_wrong_in_plain_words() {
        assert_eq!(banner(true, &[s("A", true)]), None);
        assert_eq!(banner(false, &[]).as_deref(), Some("No network. Showing what is stored on this TV."));
        assert_eq!(banner(true, &[s("A", false)]).as_deref(), Some("Your servers are not answering. Showing what is stored on this TV."));
        assert_eq!(banner(true, &[s("Home", false), s("B", true)]).as_deref(), Some("Home is not answering."));
        assert_eq!(banner(true, &[s("Home", false), s("Music", false), s("C", true)]).as_deref(), Some("Home and Music are not answering."));
        assert_eq!(banner(true, &[s("a", false), s("b", false), s("c", false), s("d", true)]).as_deref(), Some("3 servers are not answering."));
    }

    #[test]
    fn only_a_full_outage_filters_home_to_stored_media() {
        assert!(stored_only(false, &[]));
        assert!(stored_only(true, &[s("A", false)]));
        assert!(!stored_only(true, &[s("A", true), s("B", false)]));
    }

    #[test]
    fn retries_back_off_and_stop_growing() {
        let d: Vec<_> = (0..9).map(retry_delay_secs).collect();
        assert_eq!(d, [5, 10, 20, 40, 80, 160, 300, 300, 300]);
    }
}
