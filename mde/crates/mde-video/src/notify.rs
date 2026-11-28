//! Desktop notifications through `org.freedesktop.Notifications` (W788).

use std::collections::HashMap;
use zbus::zvariant::Value;

/// Arguments of `Notify`, built separately so they can be checked without a bus.
pub fn notify_args<'a>(summary: &'a str, body: &'a str) -> (&'static str, u32, &'static str, &'a str, &'a str, Vec<&'static str>, HashMap<&'static str, Value<'a>>, i32) {
    let mut hints: HashMap<&'static str, Value<'a>> = HashMap::new();
    hints.insert("desktop-entry", Value::from("neighbourhood-video"));
    ("Neighbourhood Video", 0, "video-display", summary, body, vec![], hints, 6000)
}

/// Show a notification; failures (no session bus, no daemon) are ignored: it is a courtesy.
pub fn send(summary: &str, body: &str) {
    let (summary, body) = (summary.to_string(), body.to_string());
    std::thread::spawn(move || {
        let Ok(conn) = zbus::blocking::Connection::session() else { return };
        let Ok(proxy) = zbus::blocking::Proxy::new(&conn, "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications") else { return };
        let _ = proxy.call::<_, _, u32>("Notify", &notify_args(&summary, &body));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn notify_arguments_follow_the_spec() {
        let (app, replaces, icon, summary, body, actions, hints, timeout) = super::notify_args("Download finished", "Sintel");
        assert_eq!((app, replaces, icon, summary, body, timeout), ("Neighbourhood Video", 0, "video-display", "Download finished", "Sintel", 6000));
        assert!(actions.is_empty() && hints.contains_key("desktop-entry"));
    }
}
