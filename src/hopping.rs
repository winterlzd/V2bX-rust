use crate::config::text;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{net::SocketAddr, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

#[derive(Clone, Debug, PartialEq)]
pub struct Forward {
    node: u32,
    device: String,
    first: u16,
    last: u16,
    target: SocketAddr,
}

fn range(value: &str) -> Result<(u16, u16)> {
    let (first, last) = value.split_once('-').context("跳跃端口格式应为起始-结束")?;
    let first = first.parse::<u16>()?;
    let last = last.parse::<u16>()?;
    ensure!(first >= 1024 && first < last, "跳跃端口范围无效");
    Ok((first, last))
}

pub fn plan(local: &Value, panel: &Value, target: SocketAddr) -> Result<Option<Forward>> {
    if panel["ports"].is_null() || panel["ports"] == "" {
        return Ok(None);
    }
    let (first, last) = range(text(&panel["ports"]))?;
    let (low, high) =
        range(text(&local["AllowedHopPorts"])).context("本机未授权 AllowedHopPorts")?;
    ensure!(first >= low && last <= high, "面板跳跃端口超出本机授权范围");
    let device = text(&local["HopInterface"]);
    ensure!(
        (1..=15).contains(&device.len())
            && device
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c)),
        "请指定有效的公网网卡 HopInterface"
    );
    let node = local["NodeID"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .context("无效的节点 ID")?;
    Ok(Some(Forward {
        node,
        device: device.into(),
        first,
        last,
        target,
    }))
}

fn remove(node: u32) -> String {
    format!("add table inet v2bx_hop_{node}\ndelete table inet v2bx_hop_{node}\n")
}

impl Forward {
    fn rules(&self) -> String {
        let Self {
            node,
            device,
            first,
            last,
            target,
        } = self;
        let port = target.port();
        let ip = target.ip();
        let destination = if ip.is_unspecified() {
            "fib daddr type local".to_owned()
        } else {
            let family = if ip.is_ipv4() { "ip" } else { "ip6" };
            format!("{family} daddr {ip}")
        };
        format!(
            "table inet v2bx_hop_{node} {{\n chain ingress {{\n  type nat hook prerouting priority dstnat; policy accept;\n  iifname \"{device}\" {destination} udp dport {first}-{last} udp dport != {port} counter redirect to :{port}\n }}\n}}\n"
        )
    }
}

fn transaction(previous: Option<&Forward>, next: Option<&Forward>) -> String {
    let mut script = String::new();
    if let Some(old) = previous
        && next.is_none_or(|new| new.node != old.node)
    {
        script.push_str(&remove(old.node));
    }
    if let Some(new) = next {
        script.push_str(&remove(new.node));
        script.push_str(&new.rules());
    }
    script
}

#[derive(Default)]
pub struct Hopping(Option<Forward>);

impl Hopping {
    pub async fn apply(&mut self, next: Option<Forward>) -> Result<()> {
        if self.0 == next {
            return Ok(());
        }
        if let Some(rule) = &next {
            ensure!(
                std::fs::read_to_string("/proc/net/dev")?
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .any(|(name, _)| name.trim() == rule.device),
                "找不到 HopInterface 指定的网卡"
            );
        }
        let script = transaction(self.0.as_ref(), next.as_ref());
        timeout(Duration::from_secs(5), async {
            let mut child = Command::new("/usr/sbin/nft")
                .args(["-f", "-"])
                .stdin(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .context("需要 nftables 才能配置 Tsubasa 端口跳跃")?;
            child
                .stdin
                .take()
                .context("nft stdin")?
                .write_all(script.as_bytes())
                .await?;
            ensure!(
                child.wait().await?.success(),
                "更新 Tsubasa UDP 端口映射失败"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("更新端口映射超时")??;
        self.0 = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn panel_can_only_redirect_a_local_grant_to_the_real_listener() {
        let addr = "0.0.0.0:15300".parse().unwrap();
        let mut node = json!({"NodeID":7,"HopInterface":"eth0","AllowedHopPorts":"16000-16999"});
        assert!(plan(&node, &json!({}), addr).unwrap().is_none());
        for ports in [
            "1-65535",
            "16999-16000",
            "16000-65536",
            "16000-16999;flush",
            "15999-16001",
        ] {
            assert!(plan(&node, &json!({"ports":ports}), addr).is_err());
        }
        let p = json!({"ports":"16000-16005"});
        let rule = plan(&node, &p, addr).unwrap().unwrap();
        let script = transaction(None, Some(&rule));
        assert!(script.contains("iifname \"eth0\" fib daddr type local udp dport 16000-16005"));
        assert!(script.contains("redirect to :15300"));
        assert_eq!(transaction(Some(&rule), None), remove(7));
        node["NodeID"] = json!(9);
        let other = plan(&node, &p, "192.0.2.1:20000".parse().unwrap())
            .unwrap()
            .unwrap();
        let replacement = transaction(Some(&rule), Some(&other));
        assert!(replacement.starts_with(&remove(7)));
        assert!(replacement.contains("ip daddr 192.0.2.1"));
        node["HopInterface"] = json!("eth0\";#");
        assert!(plan(&node, &p, addr).is_err());
        assert!(plan(&json!({"NodeID":7,"HopInterface":"eth0"}), &p, addr).is_err());
    }
}
