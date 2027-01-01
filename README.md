# V2bX Rust

用中文终端界面管理 Xboard 节点。每个节点有独立的配置、进程和运行状态。改端口、更新证书或停用一个节点时，其他节点继续运行。

[Linux 下载](https://github.com/winterlzd/V2bX-rust/releases/tag/rust-v0.3.1) · [安装脚本](install.sh) · [迁移与配置](RUST.md) · [构建记录](https://github.com/winterlzd/V2bX-rust/actions/workflows/rust-linux.yml)

## 一键安装

在使用 systemd 的 Linux AMD64 或 ARM64 节点机上，以 root 执行以下命令。

```sh
curl -fsSL https://raw.githubusercontent.com/winterlzd/V2bX-rust/rust-v0.3.1/install.sh | sh
```

脚本从 GitHub Release 下载对应架构的安装包，校验 SHA-256，安装并启动 `v2bx-rust.service`。重复运行会保留节点配置并重启新版服务。原有 `V2bX` 服务、`v2bx` 命令和 `/etc/V2bX/` 配置均保留。非 root 用户可把管道末尾的 `sh` 改为 `sudo sh`。

安装后运行 `v2bx-rust`。按 **A** 新建节点，填写协议、面板地址、节点 ID 和通信密钥。端口留空即可跟随面板。按 **Ctrl+S** 保存，服务会自动加载。

| 操作 | 按键 |
| --- | --- |
| 选择或编辑 | ↑ ↓、Enter |
| 复制节点 | C |
| 切换字段或选项 | Tab、← → |
| 启用或停用 | 空格 |
| 删除并确认 | D、Y |
| 退出界面，保持服务运行 | Q |

## 在 Xboard 中使用 Tsubasa

端口跳跃需要 0.4.0 或更高版本。下面固定版本的下载命令用于原有单端口服务。使用跳跃功能时，从 Rust Linux 构建下载对应架构的包，按 [端口跳跃说明](RUST.md#udp-端口跳跃) 安装节点并升级面板。

### 1. 面板机

先备份数据库。以下命令适配 Docker Compose 的 Xboard，要求主机有 Python 3、Node.js、Docker Compose 和 `curl`。将 `/root/Xboard` 换成实际 Compose 目录，默认容器为 `xboard-xboard-1`。从 0.2.0 升级时也要执行，才能同步其他节点已占用的设备名额。

```sh
curl -fsSL https://raw.githubusercontent.com/winterlzd/V2bX-rust/rust-v0.3.1/install.sh | sh -s -- --xboard /root/Xboard
```

此适配针对管理端入口 `assets/index-CEIYH7i8.js`。安装器检查源文件，生成带新文件名的前端资源，扩展 Xboard 的协议校验、订阅和 UniProxy，创建地址分配表，再重载 Octane。版本不匹配或已有 Compose 覆盖文件时会停止。升级面板前请阅读[兼容与回退说明](RUST.md#xboard-原生-tsubasa)。

刷新管理后台，新增 **Tsubasa** 节点。填写域名或 IP、连接端口、服务端口、权限组和流量倍率。选择一个未被占用的私网网关，例如 `10.90.0.1/24`。每个同机节点应使用不同的网段和 UDP 端口。打开显示开关并保存，记下节点 ID。

### 2. 节点机

安装或升级原生节点请使用下面的命令。它会额外安装 [Tsubasa 314.03](https://github.com/AFK-in-RL/tsubasa) 和带用户限制的独立服务端 `tsubasa-xboard`。两者适用 **PolyForm Noncommercial 1.0.0**，商业使用需另行获得授权。

```sh
curl -fsSL https://raw.githubusercontent.com/winterlzd/V2bX-rust/rust-v0.3.1/install.sh | sh -s -- --tsubasa
```

在 `v2bx-rust` 中选择 `tsubasa`，填写面板地址、节点 ID、通信密钥和面板中相同的 TUN 网关。确保机器支持 `/dev/net/tun` 和网络管理权限，放行服务端 UDP 端口。启动网关会启用转发和 NAT。跨主机连接面板请使用 HTTPS。

### 3. 用户和计费

- 使用 Xboard 原有用户、权限组和套餐。每个用户单独认证、分配隧道 IP。通用订阅提供 `tsubasa://` 链接，支持在订阅查询参数中指定 `flag=general&types=tsubasa`。使用支持该协议的客户端导入，勿分享订阅链接。
- 服务端按用户采集隧道收发字节，Xboard 按节点倍率入账。封禁、过期、流量用尽或移出权限组后，下次成功同步会撤销访问。没有可用用户时节点等待，不占用端口。
- 在 Xboard 用户或套餐中设置限速和设备数，节点以用户实际下发值为准。`speed_limit` 单位为 Mbps，同一用户在该节点上的所有连接共享上行额度和下行额度，两个方向分别计算。`device_limit` 按来源 IP 去重，共用公网 IP 的设备占一个名额。两项设为 0 或留空表示不限。修改后在下次同步时生效。
- 本机超出名额的新 IP 会被拒绝，连续 60 秒未收到认证数据的 IP 释放名额。跨节点依赖 Xboard 在线记录，存在同步延迟。详情见[设备与带宽](RUST.md#设备与带宽)。
- 上游单实例最多支持 **64 个有效用户**。保存时超限会提示拆分权限组。后续新增用户超过容量时，已有用户优先，超额用户暂时无法获得该节点。
- 旧版独立插件使用共享密码。已有插件节点升级前请在其 JSON 中加上 `"TsubasaLegacy": true`。要使用个人订阅和计费，请在原生节点管理中新建节点。

## 运维

```sh
v2bx-rust list                         # 查看每个节点的状态和 PID
v2bx-rust check                        # 校验面板配置、证书和 Tsubasa 用户
v2bx-rust check --ports                # 启动前检查监听冲突
v2bx-rust import /etc/V2bX/config.json # 拆分旧配置，保留原文件
journalctl -u v2bx-rust -f             # 跟踪服务日志
```

配置目录为 `/etc/v2bx/nodes.d/`。升级或迁移时避免两个服务抢占同一端口。端口冲突时保留原监听并重试，同端口重载失败时尝试回滚。`check --ports` 也会报告本服务正在使用的端口。

Rust 管理面板同步、证书校验、中文 TUI 和进程生命周期。VLESS、VMess、Shadowsocks、Trojan、Hysteria、Hysteria2、TUIC 和 AnyTLS 通过原 Go 核心运行。Tsubasa 使用独立上游程序。项目许可见 [LICENSE](LICENSE)。
