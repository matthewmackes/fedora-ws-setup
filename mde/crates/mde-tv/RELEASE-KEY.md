# MDE TV release signing key

Every MDE TV release published to GitHub carries three files: the archive `mde-tv-<version>-<arch>.tar.xz`, its
`.sha256`, and a `.sig`. The box updates itself only when the `.sig` is a valid Ed25519 signature, made with the
key below, over the bytes of the `.sha256` file, **and** the archive hashes to what that file says
(`mde-tv/src/selfupdate.rs`, `verify_download`).

**Public key (pinned in the program):**
`24f6bf98ec1c76a917d2f0c9ce9485271da7b3e85dc06280b7ffc6566db37eaf`

Generated 2026-12-01 with `cargo run -p mde-tv --example keygen`. The **private** key is
`~/.config/mde-tv/release-signing-key.pkcs8` on the owner's machine (mode 600). It is not in this repository, is not
installed on any box, and must never be committed (`*.pkcs8` is git-ignored). Back it up somewhere safe: without it no
further release can be accepted by boxes that carry this public key.

## Publishing a release

```
sha256sum mde-tv-2026.2.0-x86_64.tar.xz > mde-tv-2026.2.0-x86_64.tar.xz.sha256
cargo run -p mde-tv --example sign   -- ~/.config/mde-tv/release-signing-key.pkcs8 \
    mde-tv-2026.2.0-x86_64.tar.xz.sha256 mde-tv-2026.2.0-x86_64.tar.xz.sig
cargo run -p mde-tv --example verify -- mde-tv-2026.2.0-x86_64.tar.xz \
    mde-tv-2026.2.0-x86_64.tar.xz.sha256 mde-tv-2026.2.0-x86_64.tar.xz.sig     # must print OK
```
Upload the three files to the GitHub release. Pre-release tags (`-beta.N`) are offered only to boxes on the Beta channel.

## Replacing the key

If the private key is lost or exposed: generate a new one, change `RELEASE_PUBLIC_KEY_HEX`, ship that as a normal release
signed with the OLD key (so existing boxes accept it), then sign later releases with the new key. If the old key is
already compromised, boxes must be re-flashed, because a thief can sign updates that the box will accept.
