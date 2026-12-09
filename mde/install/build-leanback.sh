#!/usr/bin/env bash
# Build every binary the MDE_Leanback profile installs (run as a normal user, not root).
# Needs a Rust toolchain plus the -devel packages in install/BUILD-DEPS.txt on the BUILD machine only.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../crates"
cargo build --release -p mde-comp -p mde-session -p mde-privileged -p mde-mediacache \
  -p mde-leanback-app -p mde-video -p mde-music
echo "Built into $(pwd)/target/release. Install with: sudo ../install.sh --profile=MDE_Leanback"
