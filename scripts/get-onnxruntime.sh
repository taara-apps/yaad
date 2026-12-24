#!/usr/bin/env bash
# Fetch ONNX Runtime, which runs the .onnx models people add. Yaad looks for it
# in lib/yaad, next to the folder that the program is in.
#
#     scripts/get-onnxruntime.sh             # for cargo run
#     scripts/get-onnxruntime.sh FOLDER      # for a package: …/usr/lib/yaad
set -euo pipefail
version=1.32.0
case "$(uname -m)" in
  x86_64) arch=x64 sum=bb169b7e374731730d2ae406fb39de7be4b315f413a9132efe896261c31bb503 ;;
  aarch64) arch=aarch64 sum=81a46251dd90da4122f4b9ceb4433f836fbc79ee1eddffca7c09033af81a1939 ;;
  *) echo "There is no ONNX Runtime for $(uname -m). Yaad works without it, but models are slower." >&2; exit 1 ;;
esac
to=${1:-$(dirname "$0")/../target/lib/yaad}
name=onnxruntime-linux-$arch-$version
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
curl -fL --retry 3 -o "$work/it.tgz" "https://github.com/microsoft/onnxruntime/releases/download/v$version/$name.tgz"
echo "$sum  $work/it.tgz" | sha256sum --check --quiet
tar -xzf "$work/it.tgz" -C "$work" --no-same-owner
install -Dm755 "$work/$name/lib/libonnxruntime.so.$version" "$to/libonnxruntime.so.$version"
install -m644 "$work/$name/LICENSE" "$to/LICENSE-onnxruntime.txt"
install -m644 "$work/$name/ThirdPartyNotices.txt" "$to/ThirdPartyNotices-onnxruntime.txt"
echo "ONNX Runtime $version is in $to"
