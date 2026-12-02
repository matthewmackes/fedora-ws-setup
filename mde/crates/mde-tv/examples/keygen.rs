//! Generate the MDE TV release signing key (W1153). Run once by the owner:
//!
//!   cargo run -p mde-tv --example keygen -- ~/.config/mde-tv/release-signing-key.pkcs8
//!
//! The PRIVATE key is written to the path given (mode 0600, refused if the file exists or the path is inside a git
//! work tree) and is never printed. Only the PUBLIC key is printed, as hex, to be pinned in `selfupdate.rs`.
//! Keep the private key off the box and out of the repo; losing it means releasing a new key with a new build.

use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: keygen <private-key-path>");
        std::process::exit(2);
    };
    let path = std::path::PathBuf::from(path);
    let mut dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| ".".into());
    if dir.as_os_str().is_empty() {
        dir = ".".into();
    }
    let _ = std::fs::create_dir_all(&dir);
    // Refuse to put a private key inside a git work tree: it would be one `git add .` from the internet.
    for d in dir.ancestors() {
        if d.join(".git").exists() {
            eprintln!("refusing: {} is inside a git work tree ({})", path.display(), d.display());
            std::process::exit(3);
        }
    }
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("random");
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("key");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).unwrap_or_else(|e| {
        eprintln!("cannot create {}: {e} (it must not already exist)", path.display());
        std::process::exit(4);
    });
    f.write_all(pkcs8.as_ref()).expect("write");
    let hex: String = kp.public_key().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    println!("{hex}");
    eprintln!("private key written to {} (mode 600). Keep it off the box and out of the repo.", path.display());
}
