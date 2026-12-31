#!/bin/sh
set -eu
arch=${1:?amd64 or arm64}
rust=${2:?path to v2bx}
core=${3:?path to v2bx-core}
name=v2bx-rust-linux-$arch
mkdir -p dist
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/$name"
cp "$rust" "$tmp/$name/v2bx"
cp "$core" "$tmp/$name/v2bx-core"
cp deploy/install*.sh deploy/v2bx-rust.service LICENSE README.md RUST.md "$tmp/$name/"
cp -R xboard "$tmp/$name/"
chmod 755 "$tmp/$name/"*.sh
COPYFILE_DISABLE=1 tar -czf "dist/$name.tar.gz" -C "$tmp" "$name"
cd dist
shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256"
