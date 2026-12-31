#!/bin/sh
# Download separately so the main distribution does not relicense Tsubasa.
set -eu
case "$(uname -m)" in
  x86_64) arch=amd64; digest=231b2512a50da41e0e3c6f26368c56453a38921fe8f68f9568b92ade9218e4a0 ;;
  aarch64) arch=arm64; digest=5d8a8c819e7cb91ed290dddc67f0c2467b49c99c3f8c47595374fd7d4e92a57d ;;
  *) echo '需要 Linux amd64 或 arm64' >&2; exit 1 ;;
esac
echo 'Tsubasa 314.03 · PolyForm Noncommercial 1.0.0 · 商业用途需要上游另行授权'
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
curl -fsSL --retry 3 "https://github.com/AFK-in-RL/tsubasa/releases/download/v314.03/tsubasa-314.03-linux-$arch.tar.gz" -o package.tgz
echo "$digest  package.tgz" | sha256sum -c -
tar -xzf package.tgz --strip-components=1
name=tsubasa-xboard-linux-$arch.tar.gz
base=https://github.com/winterlzd/V2bX-rust/releases/download/rust-v0.3.0
curl -fsSL --retry 3 "$base/$name.sha256" -o "$name.sha256"
curl -fsSL --retry 3 "$base/$name" -o "$name"
digest=$(awk -v f="$name" '$2==f {print $1}' "$name.sha256")
[ "${#digest}" = 64 ]
echo "$digest  $name" | sha256sum -c -
tar -xzf "$name" tsubasa-xboard
install -d /usr/local/lib/v2bx /usr/local/share/doc/v2bx/tsubasa
install -m 0755 tsubasa-server tsubasa-tun tsubasa-xboard /usr/local/lib/v2bx/
install -m 0644 NOTICE LICENSE THIRD-PARTY-LICENSES.txt /usr/local/share/doc/v2bx/tsubasa/
