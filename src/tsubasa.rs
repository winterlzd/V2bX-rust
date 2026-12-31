use crate::config::{atomic, number, text};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    time::Duration,
};

pub fn request(client: &Client, n: &Value, action: &str) -> RequestBuilder {
    let host = text(&n["ApiHost"]).trim_end_matches('/');
    let url = format!("{host}/api/v1/server/UniProxy/{action}");
    let req = if matches!(action, "push" | "alive") {
        client.post(url)
    } else {
        client.get(url)
    };
    req.query(&[
        ("node_type", "tsubasa"),
        ("node_id", &n["NodeID"].to_string()),
    ])
    .bearer_auth(text(&n["ApiKey"]))
    .header("Accept", "application/json")
    .timeout(Duration::from_secs(10))
}

async fn response(req: RequestBuilder) -> Result<Value> {
    let mut r = req.send().await.map_err(|e| e.without_url())?;
    ensure!(
        r.status().as_u16() == 200,
        "Tsubasa 接口 HTTP {}",
        r.status()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|e| e.without_url())? {
        ensure!(bytes.len() + chunk.len() <= 1024 * 1024, "Tsubasa 响应过大");
        bytes.extend(chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

#[derive(Clone, PartialEq)]
pub struct Managed {
    pub local: Value,
    pub tun: String,
    pub dir: PathBuf,
    pub peers: String,
}

impl Managed {
    pub fn new(n: &Value, p: &Value, dir: &Path) -> Result<Self> {
        let tun = text(&p["tun_address"]);
        let ip = tun
            .strip_suffix("/24")
            .context("面板需要 Tsubasa 私网 /24 网关")?
            .parse::<Ipv4Addr>()?;
        ensure!(
            ip.is_private() && ip.octets()[3] == 1 && n["TunAddress"] == tun,
            "请确认网关并在本机填写与面板一致的 TunAddress（{tun}）"
        );
        ensure!(
            dir.join("ctl").as_os_str().len() <= 103,
            "控制套接字路径过长，请缩短节点文件名"
        );
        Ok(Self {
            local: n.clone(),
            tun: tun.into(),
            dir: dir.into(),
            peers: String::new(),
        })
    }

    pub async fn fetch_users(&mut self, client: &Client) -> Result<()> {
        let users = response(request(client, &self.local, "user")).await?;
        self.peers = self.render(&users)?;
        Ok(())
    }

    fn render(&self, data: &Value) -> Result<String> {
        let users = data["users"].as_array().context("缺少用户列表")?;
        ensure!(
            users.len() <= 64,
            "单个 Tsubasa 实例最多 64 个用户，请拆分权限组"
        );
        let mut peers = BTreeMap::new();
        let mut ips = HashSet::new();
        let mut passwords = HashSet::new();
        for user in users {
            let id = number(&user["id"])
                .filter(|&id| id > 0)
                .context("用户 ID 无效")?;
            let key = text(&user["uuid"]);
            ensure!(
                (32..=64).contains(&key.len())
                    && key.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')
                    && passwords.insert(key),
                "用户凭据无效或重复"
            );
            let ip: Ipv4Addr = text(&user["ip"]).parse()?;
            ensure!(
                self.tun.rsplit_once('.').unwrap().0 == ip.to_string().rsplit_once('.').unwrap().0
                    && (2..=254).contains(&ip.octets()[3])
                    && ips.insert(ip),
                "隧道地址越界或重复"
            );
            let limit = |field: &str| -> Result<u32> {
                let v = &user[field];
                if v.is_null() {
                    return Ok(0);
                }
                number(v)
                    .and_then(|n| n.try_into().ok())
                    .with_context(|| format!("用户 {id} 的 {field} 无效"))
            };
            let speed = limit("speed_limit")?;
            let devices = limit("device_limit")?;
            let mut other = Vec::new();
            if devices > 0 && !user["other_ips"].is_null() {
                for v in user["other_ips"].as_array().context("跨节点设备列表无效")? {
                    other.push(text(v).parse::<IpAddr>()?.to_canonical());
                }
                other.sort_unstable();
                other.dedup();
            }
            let mut entry = format!(
                "[u{id}]\npassword = \"{key}\"\nips = [\"{ip}\"]\nspeed_mbps = {speed}\ndevice_limit = {devices}\n"
            );
            if !other.is_empty() {
                entry.push_str(&format!("other_ips = {}\n", serde_json::to_string(&other)?));
            }
            ensure!(peers.insert(id, entry).is_none(), "用户 ID 重复");
        }
        Ok(peers.into_values().collect())
    }

    pub fn write(&self) -> Result<()> {
        atomic(&self.dir.join("peers.toml"), self.peers.as_bytes(), false)
    }

    pub async fn control(&self, reload: bool) -> Result<Value> {
        let ctl = Client::builder()
            .no_proxy()
            .unix_socket(self.dir.join("ctl"))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()?;
        response(if reload {
            ctl.post("http://localhost/v1/reload").body("")
        } else {
            ctl.get("http://localhost/v1/users")
        })
        .await
        .context("Tsubasa 本地控制接口失败")
    }

    fn spool(&self) -> PathBuf {
        self.dir.join("traffic.json")
    }

    // Only the unsent deltas survive a restart. The new process starts counting at zero.
    fn load(&self) -> Result<Value> {
        let path = self.spool();
        let host = &self.local["ApiHost"];
        let node = &self.local["NodeID"];
        if !path.try_exists()? {
            return Ok(json!({"host":host,"node":node,"next":{}}));
        }
        let v: Value = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            v["host"] == *host && v["node"] == *node && v["next"].is_object(),
            "有其他节点未提交的流量，请先恢复原节点配置"
        );
        Ok(v)
    }

    pub async fn flush(&self, client: &Client) -> Result<()> {
        if !self.spool().try_exists()? {
            return Ok(());
        }
        let mut state = self.load()?;
        loop {
            if state["batch"].is_null() {
                if state["next"].as_object().unwrap().is_empty() {
                    fs::remove_file(self.spool())?;
                    return Ok(());
                }
                let mut bytes = [0; 16];
                fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
                state["batch"] = state["next"].take();
                state["next"] = json!({});
                state["id"] = json!(format!("{:032x}", u128::from_be_bytes(bytes)));
                atomic(&self.spool(), &serde_json::to_vec(&state)?, false)?;
            }
            let reply = response(
                request(client, &self.local, "push")
                    .header("X-Tsubasa-Batch", text(&state["id"]))
                    .header("Content-Type", "application/json")
                    .body(serde_json::to_vec(&state["batch"])?),
            )
            .await?;
            ensure!(reply["data"] == true, "面板未确认流量上报");
            state["batch"] = Value::Null;
        }
    }
}

#[derive(Default)]
pub struct Meter(BTreeMap<String, [u64; 2]>);

#[derive(Default)]
pub struct Devices(HashSet<String>);

impl Devices {
    pub async fn report(&mut self, client: &Client, m: &Managed, rows: &Value) -> Result<()> {
        let mut online = BTreeMap::new();
        for row in rows.as_array().context("设备列表无效")? {
            let id = text(&row["name"])
                .strip_prefix('u')
                .context("未知用户")?
                .parse::<u64>()?
                .to_string();
            let ips = row["devices"]
                .as_array()
                .context("请通过 --tsubasa 更新限速核心")?;
            if !ips.is_empty() {
                let ips = ips
                    .iter()
                    .map(|v| text(v).parse::<IpAddr>())
                    .collect::<Result<Vec<_>, _>>()?;
                online.insert(id, ips);
            }
        }
        let current = online.keys().cloned().collect();
        for id in &self.0 {
            online.entry(id.clone()).or_default();
        }
        if !online.is_empty() {
            let reply = response(
                request(client, &m.local, "alive")
                    .header("Content-Type", "application/json")
                    .body(serde_json::to_vec(&online)?),
            )
            .await?;
            ensure!(reply["data"] == true, "面板未确认设备上报");
        }
        self.0 = current;
        Ok(())
    }
}

impl Meter {
    pub fn collect(&mut self, m: &Managed, rows: &Value, removed: bool) -> Result<()> {
        let mut state = m.load()?;
        let mut totals = self.0.clone();
        let mut changed = false;
        for row in rows.as_array().context("无效的用户计数器")? {
            let id = text(&row["name"])
                .strip_prefix('u')
                .context("未知用户")?
                .parse::<u64>()?
                .to_string();
            let prev = totals.entry(id.clone()).or_default();
            for (i, key) in ["bytes_from_client", "bytes_to_client"].iter().enumerate() {
                let value = number(&row[*key]).context("无效的流量统计")?;
                let delta = value.checked_sub(prev[i]).unwrap_or(value);
                prev[i] = value;
                if delta > 0 {
                    let item = &mut state["next"][&id];
                    if item.is_null() {
                        *item = json!([0, 0]);
                    }
                    item[i] = json!(
                        item[i]
                            .as_u64()
                            .unwrap()
                            .checked_add(delta)
                            .context("流量计数溢出")?
                    );
                    changed = true;
                }
            }
            if removed {
                totals.remove(&id);
            }
        }
        if changed {
            atomic(&m.spool(), &serde_json::to_vec(&state)?, false)?;
        }
        self.0 = totals;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accounts_and_final_deltas() {
        let tmp = tempfile::tempdir().unwrap();
        let m = Managed::new(
            &json!({"TunAddress":"10.90.0.1/24","NodeID":1,"ApiHost":"https://example.org"}),
            &json!({"tun_address":"10.90.0.1/24"}),
            tmp.path(),
        )
        .unwrap();
        let u = json!({"id":5,"uuid":"4a642c76-9cc4-4648-909e-5a96892175ef","ip":"10.90.0.2"});
        assert!(m.render(&json!({"users":[u]})).unwrap().contains("[u5]"));
        let mut limited = u.clone();
        limited["speed_limit"] = json!("10");
        limited["device_limit"] = json!(2);
        limited["other_ips"] = json!(["::ffff:192.0.2.1", "192.0.2.1"]);
        let out = m.render(&json!({"users":[limited]})).unwrap();
        assert!(out.contains("speed_mbps = 10\ndevice_limit = 2\nother_ips = [\"192.0.2.1\"]"));
        limited["device_limit"] = json!(-1);
        assert!(m.render(&json!({"users":[limited]})).is_err());
        assert!(m.render(&json!({"users":[u,u]})).is_err());
        assert!(m.render(&json!({"users":vec![u;65]})).is_err());
        let mut meter = Meter::default();
        for (up, end) in [(4, false), (4, false), (7, true), (2, false)] {
            meter
                .collect(
                    &m,
                    &json!([{"name":"u5","bytes_from_client":up,"bytes_to_client":10}]),
                    end,
                )
                .unwrap();
        }
        assert_eq!(m.load().unwrap()["next"]["5"], json!([9, 20]));
    }
}
