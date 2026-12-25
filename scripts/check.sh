#!/usr/bin/env bash
# Every check: the bricks stay apart, everything builds without
# warnings, and the tests pass.
set -euo pipefail
cd "$(dirname "$0")/.."
for toml in bricks/*/Cargo.toml; do
  if grep -nE '^(yaad-|gtk|adw|glib)' "$toml"; then
    echo "$toml: a brick depends on another brick or on GTK (docs/bricks.md, rule 1)" >&2
    exit 1
  fi
done
# One way to the web: app/src/web.rs, which asks "Use the Internet" first.
if grep -rnE 'yaad_fetch::fetch\(|yaad_update::newer\(|yaad_streets::piece\(|ureq|TcpStream' app/src app/Cargo.toml | grep -v '^app/src/web.rs:'; then
  echo "This goes around app/src/web.rs" >&2
  exit 1
fi
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --no-default-features -- -D warnings
# ONNX Runtime sends no reports to Microsoft from here.
export ORT_DISABLE_TELEMETRY=1
cargo test --workspace
# The same tests with ONNX Runtime, if scripts/get-onnxruntime.sh was run.
for lib in "$PWD"/target/lib/yaad/libonnxruntime.so.*; do
  if [ -e "$lib" ]; then ORT_DYLIB_PATH=$lib cargo test -p yaad-models; fi
done
