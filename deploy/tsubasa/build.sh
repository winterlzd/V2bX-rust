#!/bin/sh
# Keep the modified Tsubasa server and its license in a separate release asset.
set -eu
arch=${1:?amd64 or arm64}
case "$arch" in amd64|arm64) ;; *) exit 1 ;; esac
root=$PWD
mkdir -p dist
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
unset GOFLAGS GOEXPERIMENT
export CGO_ENABLED=0 GOTOOLCHAIN=go1.27.5
cd "$tmp"
curl -fsSL --retry 3 https://codeload.github.com/AFK-in-RL/tsubasa/tar.gz/refs/tags/v314.03 -o src.tgz
echo '4c42bf95b6e55abaf93c331ddd2b39ffbda39be7cf35dcbb605e8cc353f4bf81  src.tgz' | shasum -a 256 -c -
tar -xzf src.tgz --strip-components=1
python3 "$root/deploy/tsubasa/patch.py"
go test ./relay ./cmd/tsubasa-tun -run TestXboard
GOOS=linux GOARCH="$arch" go build -trimpath -ldflags='-s -w' -o tsubasa-xboard ./cmd/tsubasa-tun
name=tsubasa-xboard-linux-$arch.tar.gz
COPYFILE_DISABLE=1 tar -czf "$root/dist/$name" tsubasa-xboard LICENSE NOTICE
cd "$root/dist"
shasum -a 256 "$name" > "$name.sha256"
