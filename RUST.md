# V2bX Rust 版

`v2bx` 提供中文终端界面和 Tokio 节点服务。每个节点保存为 `/etc/v2bx/nodes.d/` 下的一个 JSON 文件。修改文件后服务在约一秒内发现变化，只重新同步对应节点。原有 `/etc/V2bX/config.json` 和 `V2bX` 服务保持独立。

## Linux 安装

从 GitHub Actions 的 **Rust Linux** 下载 `v2bx-rust-linux-amd64` 或 `v2bx-rust-linux-arm64`，先解开 Actions 的 ZIP。下面以 amd64 为例。

```sh
sha256sum -c v2bx-rust-linux-amd64.tar.gz.sha256
tar xzf v2bx-rust-linux-amd64.tar.gz
cd v2bx-rust-linux-amd64
sudo sh install.sh
sudo v2bx-rust
```

安装后的命令为 `v2bx-rust`。若系统已有 `v2bx`，安装器会保留原命令。已有 V2bX 配置可用 `sudo v2bx-rust import /etc/V2bX/config.json` 导入一次。导入保留节点高级选项及对应的 `CoreConfig`，不会覆盖已有节点。先把 `Include` 展开为实际节点。各核心引用的地理数据、路由文件及 `OriginalPath` 仍需在原路径可读。新安装从 TUI 创建节点即可。

```sh
sudo v2bx-rust check
sudo v2bx-rust check --ports
sudo systemctl enable --now v2bx-rust
sudo v2bx-rust list
sudo journalctl -u v2bx-rust -f
```

`check` 只拉取配置和检查证书，内联 PEM 会保存到节点私有目录。`--ports` 额外尝试实际绑定，适合启动前使用，正在运行的本服务也会占用端口。若迁移时旧服务仍在监听，请先规划切换时间，或在新节点设置独立测试地址及端口。安装脚本不会停止旧服务。更新二进制后需 `sudo systemctl restart v2bx-rust`。

## 操作与配置

| 位置 | 按键 | 操作 |
|---|---|---|
| 列表 | ↑ ↓、Enter | 选择、编辑一个节点 |
| 列表 | A、C | 新建、复制已有参数并清空 ID 和端口 |
| 列表 | 空格、D 后按 Y | 启停、确认删除选中节点 |
| 编辑 | Tab、↑ ↓、← → | 切换字段、切换选项或移动光标 |
| 编辑 | Ctrl+U、Ctrl+S、Esc | 清空当前字段、保存、取消 |
| 列表 | Q | 退出界面，后台继续运行 |

所有命令支持 `-d 目录`。自定义目录首次创建时权限为 `0700`，TUI 通过同目录临时文件原子替换，配置和私钥文件权限为 `0600`。请保护备份与 `.state` 目录，删除配置不会清除已生成的证书。单个节点示例如下。

```json
{
  "Name": "东京 01",
  "ApiHost": "https://panel.example.org",
  "ApiKey": "填写面板节点通信密钥",
  "NodeType": "vless",
  "NodeID": 7,
  "Core": "sing",
  "CertConfig": {"CertMode": "panel"}
}
```

- 省略 `ListenIP`、`ListenPort` 时使用面板的 `listen_ip`、`server_port`，地址缺省为 `0.0.0.0`。本地覆盖仅影响实际监听。若使用端口映射，客户端仍连接面板公布的端口。
- 端口按 TCP、UDP 分别检查。新端口就绪后才关闭旧监听。占用或面板异常时保留旧服务，10 秒后重试。相同端口的配置变动需短暂重启该节点，启动失败尝试恢复先前快照。单机无法让两个同地址、同传输协议的服务独占同一端口。
- `panel`、旧配置的 `none` 或未指定证书来源时读取 `cert_config`。`content` 和包含 PEM 的 `self` 会先检查 `cert_content` 与 `key_content` 是否配对。面板 `file` 默认限于 `/etc/V2bX`、`/etc/v2bx`、`/etc/letsencrypt` 和 `/etc/ssl`。明确设置本地 `file`、`self`、`http`、`dns` 优先。`file` 需绝对路径 `CertFile`、`KeyFile`。ACME 选项使用 `CertDomain`、`Email`，DNS 还需要 `Provider` 和本地 `DNSEnv`。TLS 缺证书时拒绝降级。Reality 单独读取 `tls_settings`，无需 TLS 文件。配对检查不验证公信链或有效期。
- `vless`、`vmess`、`shadowsocks`、`trojan`、`hysteria`、`hysteria2`、`tuic`、`anytls` 根据原有核心能力选择 `sing`、`xray` 或 `hysteria2`。Rust 负责面板快照、条件请求、端口和进程生命周期。每个传统节点由一个 `v2bx-core` Go 进程处理转发、用户同步、限速、ACME 和上报。独立进程增加常驻开销，换取节点故障隔离。共享的自定义入站、缓存数据库和可写文件需要按节点拆分。

## Xboard 原生 Tsubasa

### UDP 端口跳跃

从 Rust Linux 构建下载并解压 0.4.0 包。在已部署原生 Tsubasa 的节点运行包内的 `sudo sh install.sh` 并重启 `v2bx-rust`。在面板主机运行包内的 `sudo sh xboard/native/install.sh <面板目录>`。升级程序核对已知覆盖文件的摘要，为要替换的文件生成备份，在容器中检查 PHP 后重新加载 Octane。已有的标准 zdClash ClashMeta 适配会一并升级，定制版本需手动合并 `ports` 和 `hop-interval`。

0.4 起，Linux 原生 Tsubasa 支持面板下发单段跳跃范围。先安装 nftables，在节点 JSON 设置 `"AllowedHopPorts":"16000-16999"` 和 `"HopInterface":"eth0"`（按公网入站网卡修改），确认这段 UDP 没有被其他服务、端口映射或节点使用，并在上游防火墙放行。再在面板将连接端口改成 `16000-16999`，服务端口仍为 `15300`，配置跳跃间隔（5–86400 秒，默认 30）。UniProxy 的 `ports` 与分享链接的 `ports` 相同，`hop_interval` 在分享链接对应 `hop-interval`。不支持跳跃的客户端可继续使用服务端口。

进程在每个节点的 `inet v2bx_hop_<id>` 表中仅重定向入站本机 UDP，不接管其他防火墙规则。修改范围不重启隧道。恢复固定端口时，先在面板填写单个端口并等节点同步，再移除本机授权。升级现有面板时请备份 .v2bx-native 和 Compose 覆盖文件，更新原生适配后验证订阅，再开启跳跃。

使用 [README 的一键命令](README.md#一键安装) 或解压后在面板主机执行 `sh xboard/native/install.sh /root/Xboard xboard-xboard-1`。需要与当前适配版本一致的管理前端和 PHP 文件。安装器在 Compose 目录下保存 `.v2bx-native/original/` 和 `.v2bx-native/overlay/`，生成 `compose.override.yaml`。当前容器直接更新并重载，后续默认 `docker compose up` 会挂载适配文件。显式指定 `-f` 时须同时指定两个 Compose 文件。适配文件包含本机版本的 PHP 代码，升级镜像前应先停用 Tsubasa 节点、备份数据库和覆盖目录、移走此覆盖文件并重新适配新版本。回退到未修改的镜像时可移走覆盖文件后在维护窗口重建容器，保留 `v2bx_tsubasa_peers` 地址表。回退前先从面板移除原生 Tsubasa 节点或还原匹配的数据库备份。

```json
{
  "Name": "Tsubasa 01",
  "NodeType": "tsubasa",
  "NodeID": 7,
  "ApiHost": "https://panel.example.org",
  "ApiKey": "填写面板节点通信密钥",
  "TunAddress": "10.90.0.1/24"
}
```

面板和本地都要明确填写相同的私网 `/24` 网关，最后一段为 `1`。每个节点使用自己的 TUN 设备和 Unix 控制套接字。后端通过 UniProxy `config`、`user`、`push` 拉取配置和用户、提交计量增量。密钥通过 Bearer 请求头发送，请确保反代保留 `Authorization`。状态目录中的 `peers.toml` 含用户凭据，请限制访问。用户列表变化触发热重载，未变化的用户保持会话。计量包括隧道协议开销。失败批次保存在节点状态目录 `traffic.json`，面板缓存批次号 7 天，缓存丢失或长时间中断后重试存在重复入账风险。进程异常退出可能丢失最后一次采样之后的流量。面板无法连接时保留最后生效的用户列表，紧急停用可在本地操作。

### 设备与带宽

原生节点需要 `--tsubasa` 安装的 `tsubasa-xboard`。构建脚本 `sh deploy/tsubasa/build.sh amd64`（或 `arm64`）下载并校验 314.03 源码，在临时目录应用 [限速修改](deploy/tsubasa/patch.py)，单独打包。Required Notice: Copyright 2026 AFK-in-RL (https://github.com/AFK-in-RL)。适用 [PolyForm Noncommercial 1.0.0](https://polyformproject.org/licenses/noncommercial/1.0.0/)。

每个用户在每个节点独立限速。收发各有一个令牌桶，按隧道数据报字节计量，允许短时突发，超额数据报会被丢弃。协议、纠错和重传开销会使实际可用带宽低于套餐上限。调整限速和设备数会热更新，降低设备数时优先保留最近活跃的 IP。

Rust 通过 `alive` 上报活跃来源 IP，最后一个 IP 离开后发送空列表。0.3.0 面板在 `user` 响应中为受限用户返回其他节点 300 秒内上报的 IP，跨节点同 IP 只占一个名额。节点通常每 10–60 秒同步一次。同时在多台节点登录可能短时超限，节点异常离线时旧记录可能保留 300 秒。此机制无法区分同一公网 IP 后的物理设备。0.2.0 面板只支持本节点限制，重新执行 `--xboard` 可更新未定制的 0.2.0 覆盖文件，原服务文件保存在 `.v2bx-native/TsubasaService-0.2.0.php`。

同一订阅的多台设备使用同一个隧道地址。0.3.1 起服务端按用户记录最近 2048 个 IPv4 TCP、UDP 和 ICMP 回显流的来源会话。两台设备同时使用完全相同的源端口访问同一目标端口时，回包可能交给最后发送的设备。需要完全隔离时请使用不同账号。

## 旧版共享密码插件

以下说明只适用于显式配置 `"TsubasaLegacy": true` 的旧节点。新节点默认使用原生 UniProxy。

适用于带 `App\Services\Plugin\PluginManager`、Sanctum 管理员认证的 Xboard。插件单独建表 `v2bx_tsubasa_nodes`，不改面板内置协议表、订阅生成器或打包后的前端。部署前备份数据库。复制 `xboard/Tsubasa` 到面板的持久化 `plugins/Tsubasa`，在插件管理中安装并启用 `tsubasa`。使用 Octane 时在面板应用目录执行 `php artisan octane:reload`。

1. 在面板管理后台登录，同一域名打开 `/api/v1/tsubasa/console`。控制台沿用后台的 `XBOARD_ACCESS_TOKEN` 会话。新增节点，设置监听端口、模式、FEC 和至少 16 位随机隧道密码。密码使用 Laravel `Crypt` 加密存放，编辑时留空保留。列表显示最近拉取时间，实际监听结果看后端 TUI。
2. 在节点机器上执行 `sudo sh install-tsubasa.sh`。它从 [上游](https://github.com/AFK-in-RL/tsubasa) 单独下载 314.03，校验 SHA-256 并安装服务端及许可文件。上游采用 **PolyForm Noncommercial 1.0.0**，商业用途需要作者单独授权。
3. 在 TUI 中选择 `tsubasa`，填写插件页 ID、面板地址和 Xboard 节点通信密钥。后端通过 `GET /api/v1/server/tsubasa/{id}/config` 和 Bearer 认证拉取，默认间隔 15 秒。跨主机务必使用 HTTPS。停用或删除后，下次成功拉取会停止该监听。
4. UDP 模式将 `tsubasa-server` 的流量送往指定上游，如 `127.0.0.1:51820`。非回环上游还需在本地节点 JSON 中设置完全一致的 `AllowedUpstream`。客户端用 `tsubasa-client`，配置相同隧道密码和 FEC。TUN 模式需显式填写 `TunAddress`，如 `10.9.0.1/24`，使用 `tsubasa-tun -mode server -gateway -streams -multi`，需要 Linux TUN、网络管理权限和不冲突的私网。网关会改变主机转发与 NAT。自行放行所选 UDP 端口。

旧插件使用节点共享隧道密码，不支持按用户计费或订阅分发。卸载时先停用后端节点，再禁用插件。别在节点运行时直接删除插件，否则面板不可达时后端会保留上次有效配置。

## 构建与测试

在 Linux 使用 Rust stable、Go 1.26.4、OpenSSL 和 Python 3。`.github/workflows/rust-linux.yml` 对两个架构分别执行格式、Clippy、单元测试和真实 VLESS 回环测试，生成 tar.gz 及校验文件。可通过 `workflow_dispatch` 手动触发。原来的 Go 工作流仍独立保留。

```sh
cargo test --locked
cargo build --release --locked
export CGO_ENABLED=0 GOEXPERIMENT=jsonv2
export GOFLAGS=-tags=http2legacy,sing,xray,hysteria2,with_quic,with_grpc,with_utls,with_wireguard,with_acme,with_gvisor
go test -short ./...
go build -trimpath -ldflags='-s -w' -o target/release/v2bx-core ./worker
python3 tests/linux_smoke.py target/release
```
