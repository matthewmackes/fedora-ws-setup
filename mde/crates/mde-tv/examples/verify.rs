//! Check a release the way the box will (W1153): the signature over the `.sha256` file against the pinned public
//! key, then the archive against the checksum.
//!
//!   cargo run -p mde-tv --example verify -- <archive> <archive.sha256> <archive.sig>

use mde_tv::selfupdate::{pinned_public_key, verify_download};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [archive, sha, sig] = a.as_slice() else {
        eprintln!("usage: verify <archive> <file.sha256> <file.sig>");
        std::process::exit(2);
    };
    let read = |p: &String| std::fs::read(p).unwrap_or_else(|e| {
        eprintln!("cannot read {p}: {e}");
        std::process::exit(2)
    });
    match verify_download(&read(archive), &read(sha), &read(sig), &pinned_public_key()) {
        Ok(()) => println!("OK: signature and checksum are valid for the pinned MDE TV release key"),
        Err(e) => {
            println!("REFUSED: {e:?}");
            std::process::exit(1);
        }
    }
}
