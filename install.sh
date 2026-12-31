#!/bin/sh
# V2bX Rust Linux bootstrap. Keep the invocation last so a truncated download fails closed.
set -eu

fail() { echo "$*" >&2; exit 1; }
fetch() {
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 --connect-timeout 15 "$base/$1" -o "$1"
}

main() {
    version=rust-v0.3.1
    base="https://github.com/winterlzd/V2bX-rust/releases/download/$version"
    [ "$(uname -s)" = Linux ] || fail '仅支持 Linux'
    [ "$(id -u)" -eq 0 ] || fail '请以 root 或 sudo sh 运行'
    case $(uname -m) in
        x86_64|amd64) arch=amd64 ;;
        aarch64|arm64) arch=arm64 ;;
        *) fail '需要 AMD64 或 ARM64' ;;
    esac
    mode=${1:-node}
    case $mode in
        node|--tsubasa) test -d /run/systemd/system || fail '节点服务需要 systemd' ;;
        --xboard) [ -n "${2:-}" ] || fail '请提供 Xboard Compose 目录'; panel=$(cd "$2" && pwd) ;;
        *) fail '用法：sh install.sh [--tsubasa | --xboard /root/Xboard [容器名]]' ;;
    esac
    for cmd in curl tar gzip sha256sum install; do command -v "$cmd" >/dev/null || fail "缺少 $cmd"; done
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    cd "$tmp"
    name=v2bx-rust-linux-$arch
    echo "下载 $version · $arch"
    fetch "$name.tar.gz.sha256"
    fetch "$name.tar.gz"
    digest=$(awk -v f="$name.tar.gz" '$2==f {print $1}' "$name.tar.gz.sha256")
    [ "${#digest}" = 64 ] || fail '校验文件格式错误'
    echo "$digest  $name.tar.gz" | sha256sum -c -
    tar -xzf "$name.tar.gz"
    cd "$name"
    if [ "$mode" = --xboard ]; then
        sh xboard/native/install.sh "$panel" "${3:-xboard-xboard-1}"
        return
    fi
    if [ "$mode" = --tsubasa ]; then sh install-tsubasa.sh; fi
    sh install.sh
    systemctl enable v2bx-rust
    systemctl restart v2bx-rust
    systemctl is-active --quiet v2bx-rust || fail '启动失败，请检查 journalctl -u v2bx-rust'
    /usr/local/bin/v2bx-rust --version
    echo '已启动。运行 v2bx-rust 打开中文节点管理界面。'
}

main "$@"
