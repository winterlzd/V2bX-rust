#!/bin/sh
set -eu
cd "$(dirname "$0")"
install -d -m 0755 /usr/local/lib/v2bx
install -d -m 0700 /etc/v2bx/nodes.d
install -m 0755 v2bx v2bx-core /usr/local/lib/v2bx/
ln -sfn /usr/local/lib/v2bx/v2bx /usr/local/bin/v2bx
install -m 0644 v2bx-rust.service /etc/systemd/system/
systemctl daemon-reload
echo '使用 v2bx 管理节点。首次启动请执行 systemctl enable --now v2bx-rust'
