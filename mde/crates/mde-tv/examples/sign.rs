//! Sign a release checksum file (W1153), run by the owner when publishing a release:
//!
//!   cargo run -p mde-tv --example sign -- <private-key.pkcs8> <archive.tar.xz.sha256> <archive.tar.xz.sig>
//!
//! The signature covers the `.sha256` file's bytes (the update checks the signature, then the archive against it).

use ring::signature::Ed25519KeyPair;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [key, sha, sig] = a.as_slice() else {
        eprintln!("usage: sign <private-key.pkcs8> <file.sha256> <out.sig>");
        std::process::exit(2);
    };
    let pkcs8 = std::fs::read(key).expect("read the private key");
    let kp = Ed25519KeyPair::from_pkcs8(&pkcs8).expect("a valid Ed25519 PKCS#8 key");
    let msg = std::fs::read(sha).expect("read the checksum file");
    std::fs::write(sig, kp.sign(&msg).as_ref()).expect("write the signature");
    eprintln!("signed {} -> {}", sha, sig);
}
