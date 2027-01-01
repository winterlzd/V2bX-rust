use crate::config::{number, port, text};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    Client, StatusCode,
    header::{ETAG, IF_NONE_MATCH},
};
use serde_json::{Value, json};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    net::{IpAddr, SocketAddr},
    path::Path,
    time::Duration,
};

pub struct Snapshot {
    pub data: Value,
    tag: Option<String>,
}

pub async fn fetch(
    client: &Client,
    n: &Value,
    previous: Option<&Snapshot>,
) -> Result<Option<Snapshot>> {
    let host = text(&n["ApiHost"]).trim_end_matches('/');
    let kind = text(&n["NodeType"]);
    let id = n["NodeID"].to_string();
    let key = text(&n["ApiKey"]);
    let mut req = if kind == "tsubasa" && n["TsubasaLegacy"] == true {
        client
            .get(format!("{host}/api/v1/server/tsubasa/{id}/config"))
            .bearer_auth(key)
    } else if kind == "tsubasa" {
        crate::tsubasa::request(client, n, "config")
    } else {
        let path = if n["ApiVersion"] == 2 {
            "/api/v2/server/config"
        } else {
            "/api/v1/server/UniProxy/config"
        };
        client.get(format!("{host}{path}")).query(&[
            ("node_type", kind),
            ("node_id", &id),
            ("token", key),
        ])
    };
    if let Some(tag) = previous.and_then(|s| s.tag.as_ref()) {
        req = req.header(IF_NONE_MATCH, tag);
    }
    let mut res = req
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(
            number(&n["Timeout"]).unwrap_or(30).clamp(2, 120),
        ))
        .send()
        .await
        .map_err(|e| e.without_url())
        .context("面板连接失败")?;
    if res.status() == StatusCode::NOT_MODIFIED && previous.is_some() {
        return Ok(None);
    }
    ensure!(
        res.status() == StatusCode::OK,
        "面板 HTTP {}，请检查节点 ID、协议和密钥",
        res.status()
    );
    let tag = res
        .headers()
        .get(ETAG)
        .and_then(|x| x.to_str().ok())
        .map(str::to_owned);
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.without_url())? {
        ensure!(
            bytes.len() + chunk.len() <= 4 * 1024 * 1024,
            "面板响应超过 4 MiB"
        );
        bytes.extend_from_slice(&chunk);
    }
    let data: Value = serde_json::from_slice(&bytes).context("面板没有返回有效 JSON")?;
    ensure!(data.is_object(), "面板配置格式错误");
    Ok(Some(Snapshot { data, tag }))
}

#[derive(PartialEq, Clone)]
pub enum Engine {
    Core(Value, u64),
    Managed(crate::tsubasa::Managed),
    Tsubasa {
        password: String,
        fec: bool,
        upstream: Option<SocketAddr>,
        tun: String,
    },
}

#[derive(PartialEq, Clone)]
pub struct Plan {
    pub addr: SocketAddr,
    pub tcp: bool,
    pub udp: bool,
    pub engine: Engine,
    pub hopping: Option<crate::hopping::Forward>,
}

fn verify_pair(chain: &[u8], pem: &[u8]) -> Result<u64> {
    let certs = rustls_pemfile::certs(&mut &chain[..]).collect::<std::io::Result<Vec<_>>>()?;
    let key = rustls_pemfile::private_key(&mut &pem[..])?.context("无效的 PEM 私钥")?;
    let key = rustls::crypto::ring::sign::any_supported_type(&key).context("不支持的私钥类型")?;
    rustls::sign::CertifiedKey::new(certs, key)
        .keys_match()
        .context("证书格式错误或与私钥不匹配")?;
    let mut hash = DefaultHasher::new();
    chain.hash(&mut hash);
    pem.hash(&mut hash);
    Ok(hash.finish())
}

fn certificate(n: &mut Value, p: &Value, state: &Path) -> Result<u64> {
    let remote = &p["cert_config"];
    let mut cert = n["CertConfig"].clone();
    if cert.is_null() {
        cert = json!({});
    }
    let use_panel = matches!(text(&cert["CertMode"]), "" | "none" | "panel");
    if use_panel {
        for (dst, aliases) in [
            ("CertMode", &["cert_mode", "mode", "CertMode"][..]),
            ("CertDomain", &["cert_domain", "domain", "CertDomain"]),
            ("CertFile", &["cert_file", "CertFile"]),
            ("KeyFile", &["key_file", "KeyFile"]),
            ("Email", &["email", "Email"]),
            ("Provider", &["provider", "dns_provider", "Provider"]),
            (
                "RejectUnknownSni",
                &["reject_unknown_sni", "RejectUnknownSni"],
            ),
        ] {
            if let Some(v) = aliases
                .iter()
                .find_map(|k| remote.get(k).filter(|v| !v.is_null()))
            {
                cert[dst] = v.clone();
            }
        }
    }
    let mode = text(&cert["CertMode"]).to_lowercase();
    if use_panel
        && (mode == "content"
            || (mode == "self"
                && (!text(&remote["cert_content"]).is_empty()
                    || !text(&remote["key_content"]).is_empty())))
    {
        let chain = text(&remote["cert_content"]).as_bytes();
        let key = text(&remote["key_content"]).as_bytes();
        let hash = verify_pair(chain, key)?;
        for (field, ext, bytes) in [("CertFile", "crt", chain), ("KeyFile", "key", key)] {
            let path = state.join(format!("panel-{hash:016x}.{ext}"));
            if fs::read(&path).ok().as_deref() != Some(bytes) {
                crate::config::atomic(&path, bytes, false)?;
            }
            cert[field] = json!(path);
        }
        cert["CertMode"] = json!("file");
        n["CertConfig"] = cert;
        return Ok(hash);
    }
    ensure!(
        matches!(mode.as_str(), "file" | "self" | "http" | "dns"),
        "TLS 需要证书，请在面板或本节点设置 file / self / http / dns"
    );
    cert["CertMode"] = json!(mode);
    let domain = [
        &cert["CertDomain"],
        &p["tls_settings"]["server_name"],
        &p["server_name"],
        &p["host"],
    ]
    .into_iter()
    .map(text)
    .find(|s| !s.is_empty())
    .unwrap_or_default()
    .to_owned();
    if mode != "file" {
        ensure!(
            !domain.is_empty()
                && domain.len() <= 253
                && domain
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".*-".contains(&b)),
            "缺少有效的证书域名"
        );
        ensure!(
            !text(&cert["Email"]).contains(['/', '\\']),
            "证书邮箱格式错误"
        );
        if mode == "dns" {
            ensure!(cert["DNSEnv"].is_object(), "请在本地配置 DNS 凭据 DNSEnv");
        }
    }
    cert["CertDomain"] = json!(domain);
    let mut fingerprint = 0;
    let mut files = vec![];
    for (key, ext) in [("CertFile", "crt"), ("KeyFile", "key")] {
        let mut path = text(&cert[key])
            .replace("{domain}", &domain)
            .replace("{email}", text(&cert["Email"]));
        if mode != "file" && (use_panel || path.is_empty()) {
            // Remote ACME/self settings must never select arbitrary write paths.
            path = state
                .join(format!("{mode}-{domain}.{ext}"))
                .to_string_lossy()
                .into_owned();
        }
        ensure!(Path::new(&path).is_absolute(), "{key} 需要绝对路径");
        if use_panel && mode == "file" && text(&n["CertConfig"][key]) != path {
            let real = fs::canonicalize(&path).with_context(|| format!("找不到 {key}"))?;
            ensure!(
                ["/etc/V2bX", "/etc/letsencrypt", "/etc/ssl", "/etc/v2bx"]
                    .iter()
                    .any(|d| real.starts_with(d)),
                "面板证书路径超出允许目录，请在本节点指定 file 路径"
            );
        }
        cert[key] = json!(path);
        files.push(path);
    }
    ensure!(files[0] != files[1], "证书和私钥必须使用不同文件");
    if mode == "file" || files.iter().any(|p| Path::new(p).exists()) {
        let chain = fs::read(&files[0]).context("无法读取证书")?;
        let pem = fs::read(&files[1]).context("无法读取私钥")?;
        fingerprint = verify_pair(&chain, &pem)?;
    }
    n["CertConfig"] = cert;
    Ok(fingerprint)
}

pub fn plan(local: &Value, panel: &Value, state: &Path) -> Result<Plan> {
    let mut p = panel.clone();
    let mut n = local.clone();
    let kind = text(&local["NodeType"]);
    let proto = match text(&p["protocol"]) {
        "" => kind,
        "v2ray" => "vmess",
        "hysteria" if p["version"] == 2 => "hysteria2",
        other => other,
    };
    ensure!(kind == proto, "面板协议与本地节点不一致");
    let ip = n["ListenIP"]
        .as_str()
        .or(p["listen_ip"].as_str())
        .unwrap_or("0.0.0.0")
        .parse::<IpAddr>()
        .context("监听地址无效")?;
    let addr = SocketAddr::new(ip, port(n.get("ListenPort").unwrap_or(&p["server_port"]))?);
    let udp_only = matches!(kind, "hysteria" | "hysteria2" | "tuic" | "tsubasa");
    let hopping = if kind == "tsubasa" && local["TsubasaLegacy"] != true {
        crate::hopping::plan(local, &p, addr)?
    } else {
        None
    };
    let engine = if kind == "tsubasa" && local["TsubasaLegacy"] != true {
        Engine::Managed(crate::tsubasa::Managed::new(local, &p, state)?)
    } else if kind == "tsubasa" {
        let password = text(&p["password"]);
        ensure!(
            password.len() >= 16 && !password.contains('\0'),
            "Tsubasa 密码至少 16 字节"
        );
        let tun = text(&local["TunAddress"]).to_owned();
        let upstream = match text(&p["mode"]) {
            "udp" => {
                let server: SocketAddr =
                    text(&p["upstream"]).parse().context("上游必须是 IP:端口")?;
                ensure!(
                    server.port() > 0
                        && (server.ip().is_loopback()
                            || local["AllowedUpstream"] == server.to_string()),
                    "非本机上游需要设置 AllowedUpstream"
                );
                ensure!(
                    server.port() != addr.port()
                        || !(addr.ip().is_unspecified() || addr.ip() == server.ip()),
                    "上游不能指向自身"
                );
                Some(server)
            }
            "tun" => {
                let (ip, mask) = tun
                    .split_once('/')
                    .context("TUN 网关需要在本节点明确设置 TunAddress")?;
                ensure!(
                    ip.parse::<std::net::Ipv4Addr>()?.is_private()
                        && (8..=30).contains(&mask.parse::<u8>()?),
                    "请使用私网 IPv4 CIDR"
                );
                None
            }
            _ => bail!("Tsubasa 模式必须是 udp 或 tun"),
        };
        Engine::Tsubasa {
            password: password.to_string(),
            fec: p["fec"].as_bool().unwrap_or(true),
            upstream,
            tun,
        }
    } else {
        n["ListenIP"] = json!(ip);
        p["server_port"] = json!(addr.port());
        p["protocol"] = json!(kind);
        for (camel, snake) in [
            ("tlsSettings", "tls_settings"),
            ("networkSettings", "network_settings"),
        ] {
            if let Some(v) = p.as_object_mut().unwrap().remove(camel)
                && !v.is_null()
            {
                p[snake] = v;
            }
        }
        if let Some(tls) = p["tls_settings"].as_object_mut() {
            for key in ["server_port", "xver"] {
                if let Some(num) = tls.get(key).and_then(number) {
                    tls.insert(key.into(), json!(num.to_string()));
                }
            }
        }
        let tls = number(&p["tls"]).unwrap_or(0);
        ensure!(
            tls <= 2 && (p["tls"].is_null() || number(&p["tls"]).is_some()),
            "未知 TLS 类型"
        );
        p["tls"] = json!(tls);
        if tls == 2 {
            ensure!(
                kind == "vless" || kind == "vmess",
                "该核心不支持此协议的 Reality"
            );
        }
        let fingerprint = if tls == 1
            || matches!(
                kind,
                "trojan" | "anytls" | "tuic" | "hysteria" | "hysteria2"
            ) {
            certificate(&mut n, &p, state)?
        } else {
            0
        };
        // The worker only needs the resolved paths. Do not retain another
        // copy of inline private keys in its panel payload.
        p.as_object_mut().unwrap().remove("cert_config");
        let mut core = n
            .as_object_mut()
            .unwrap()
            .remove("CoreConfig")
            .unwrap_or(json!({}));
        ensure!(core.is_object(), "CoreConfig 格式错误");
        core["Type"] = n["Core"].clone();
        Engine::Core(json!({"Core":core,"Node":n,"Panel":p}), fingerprint)
    };
    Ok(Plan {
        addr,
        tcp: !udp_only,
        udp: udp_only || kind == "shadowsocks",
        hopping,
        engine,
    })
}
