use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
};

pub const PROTOCOLS: &[&str] = &[
    "vless",
    "vmess",
    "shadowsocks",
    "trojan",
    "hysteria2",
    "hysteria",
    "tuic",
    "anytls",
    "tsubasa",
];

pub fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| text(v).parse().ok())
}

pub fn port(v: &Value) -> Result<u16> {
    number(v)
        .and_then(|n| u16::try_from(n).ok())
        .filter(|&n| n != 0)
        .context("端口必须在 1–65535 之间")
}

pub fn validate(n: &Value) -> Result<()> {
    ensure!(n.get("Include").is_none(), "请先将 Include 展开为节点配置");
    ensure!(
        n["NodeID"]
            .as_u64()
            .is_some_and(|id| (1..=i32::MAX as u64).contains(&id)),
        "节点 ID 必须为正整数"
    );
    ensure!(
        PROTOCOLS.contains(&text(&n["NodeType"])),
        "不支持的节点协议"
    );
    let url = reqwest::Url::parse(text(&n["ApiHost"])).context("面板地址需要包含 https://")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "面板地址无效"
    );
    ensure!(!text(&n["ApiKey"]).trim().is_empty(), "请填写通信密钥");
    if let Some(ip) = n.get("ListenIP") {
        text(ip).parse::<IpAddr>().context("监听地址无效")?;
    }
    if let Some(p) = n.get("ListenPort") {
        port(p)?;
    }
    if let Some(v) = n.get("Enabled") {
        ensure!(v.is_boolean(), "Enabled 必须为布尔值");
    }
    if n["NodeType"] != "tsubasa" {
        ensure!(
            matches!(text(&n["Core"]), "sing" | "xray" | "hysteria2"),
            "请选择协议核心"
        );
    }
    ensure!(
        n["CertConfig"].is_null() || n["CertConfig"].is_object(),
        "CertConfig 必须为对象"
    );
    Ok(())
}

pub fn paths(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        if e.path().extension().is_some_and(|x| x == "json") && e.file_type()?.is_file() {
            out.push(e.path());
        }
    }
    out.sort();
    Ok(out)
}

pub fn read(path: &Path) -> Result<Value> {
    let v: Value = serde_json::from_slice(&fs::read(path)?)?;
    validate(&v)?;
    Ok(v)
}

pub fn atomic(path: &Path, bytes: &[u8], new: bool) -> Result<()> {
    let dir = path.parent().context("缺少配置目录")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if new {
        tmp.persist_noclobber(path)?;
    } else {
        tmp.persist(path)?;
    }
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

pub fn save(dir: &Path, current: Option<&Path>, n: &Value) -> Result<PathBuf> {
    validate(n)?;
    let stem = format!("{}-{}", text(&n["NodeType"]), n["NodeID"]);
    let mut file = current
        .map(Path::to_owned)
        .unwrap_or_else(|| dir.join(format!("{stem}.json")));
    for p in paths(dir)? {
        if current != Some(p.as_path())
            && let Ok(other) = read(&p)
        {
            ensure!(
                text(&n["ApiHost"]).trim_end_matches('/')
                    != text(&other["ApiHost"]).trim_end_matches('/')
                    || n["NodeType"] != other["NodeType"]
                    || n["NodeID"] != other["NodeID"],
                "该面板节点已存在"
            );
        }
    }
    if current.is_none() && file.exists() {
        let mut suffix = 2;
        while file.exists() {
            file = dir.join(format!("{stem}-{suffix}.json"));
            suffix += 1;
        }
    }
    atomic(&file, &serde_json::to_vec_pretty(n)?, current.is_none())
        .context("保存失败，请检查权限或文件名冲突")?;
    Ok(file)
}

pub fn import(dir: &Path, file: &Path) -> Result<()> {
    let raw = fs::read_to_string(file)?;
    let config: Value = json5::from_str(&raw).map_err(|_| anyhow::anyhow!("无法解析旧配置"))?;
    let cores = config["Cores"].as_array().context("缺少 Cores")?;
    for node in config["Nodes"].as_array().context("缺少 Nodes")? {
        let mut n = node.clone();
        for k in ["ApiConfig", "Options"] {
            if let Some(Value::Object(fields)) =
                n.as_object_mut().context("节点格式错误")?.remove(k)
            {
                n.as_object_mut().unwrap().extend(fields);
            }
        }
        n["NodeType"] = json!(text(&n["NodeType"]).to_ascii_lowercase());
        if n["NodeType"] == "v2ray" {
            n["NodeType"] = json!("vmess");
        }
        if n["Core"].is_null() && cores.len() == 1 {
            n["Core"] = cores[0]["Type"].clone();
        }
        if let Some(c) = cores.iter().find(|c| {
            c["Type"] == n["Core"]
                && (text(&n["CoreName"]).is_empty() || c["Name"] == n["CoreName"])
        }) {
            n["CoreConfig"] = c.clone();
        }
        let path = save(dir, None, &n)?;
        println!("已导入 {}", path.display());
    }
    Ok(())
}
