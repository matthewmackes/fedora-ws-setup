//! W1186: the service and client talk over a real, private session bus (a throw-away `dbus-daemon`), never the user's bus.

use mediacache::api::Api;
use mediacache::dbus::{serve, Client};
use mediacache::evict::Class;
use mediacache::index::{Entry, Index};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

struct Bus {
    child: Child,
    address: String,
}

impl Bus {
    fn start() -> Option<Bus> {
        let mut child = Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let mut line = String::new();
        BufReader::new(child.stdout.take()?).read_line(&mut line).ok()?;
        Some(Bus { child, address: line.trim().to_string() })
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn entry(item: &str, size: u64, pinned: bool) -> Entry {
    Entry { key: format!("jf:{item}"), server_id: "jf".into(), item_id: item.into(), version: "v1".into(), quality: "original".into(), path: format!("objects/{item}"), size, sha256: String::new(), added_ms: 1, last_played_ms: None, pinned, finished: false, class: Class::Auto, policy: "t".into(), server_removed: false }
}

#[test]
fn a_client_resolves_pins_and_lists_through_the_bus_and_gets_errors_as_plain_answers() {
    let Some(bus) = Bus::start() else {
        eprintln!("dbus-daemon is not installed here; skipping the bus test");
        return;
    };
    let root = std::env::temp_dir().join(format!("mc-bus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("objects")).unwrap();
    std::fs::write(root.join("objects/a"), vec![0u8; 10]).unwrap();
    let index = Index::open_in_memory().unwrap();
    index.upsert(&entry("a", 10, false)).unwrap();
    index.upsert(&entry("ghost", 7, false)).unwrap(); // in the index, no file

    let _service = serve(Api::new(index, root.clone()), Some(&bus.address)).expect("the service takes its name");
    let c = Client::connect(Some(&bus.address)).expect("client connects");

    assert_eq!(c.resolve("jf", "a", "v1").unwrap(), ("local".into(), root.join("objects/a").to_string_lossy().into_owned()));
    assert_eq!(c.resolve("jf", "a", "v9").unwrap(), ("stream".into(), "Stale".into()));
    assert_eq!(c.resolve("jf", "a", "").unwrap().0, "local", "empty version = offline");
    assert_eq!(c.resolve("jf", "ghost", "v1").unwrap(), ("stream".into(), "FileMissing".into()));
    assert_eq!(c.resolve("jf", "never", "v1").unwrap(), ("stream".into(), "NotCached".into()));

    assert_eq!(c.stats().unwrap(), (17, 2, 0));
    assert!(c.pin("jf", "a", true).unwrap());
    assert_eq!(c.stats().unwrap().2, 1);
    assert!(!c.pin("jf", "nope", true).unwrap());
    assert_eq!(c.on_this_box().unwrap(), vec![("jf".to_string(), "a".to_string())], "the ghost has no file, so it is not on the box");
    let _ = std::fs::remove_dir_all(root);
}
