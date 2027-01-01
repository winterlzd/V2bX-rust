mod config;
mod hopping;
mod panel;
mod runtime;
#[cfg(test)]
mod tests;
mod tsubasa;
mod tui;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};

#[derive(Parser)]
#[command(version, about = "V2bX · 独立节点管理")]
struct Args {
    #[arg(short, long, global = true, default_value = "/etc/v2bx/nodes.d")]
    dir: PathBuf,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// 打开交互式管理器
    Tui,
    /// 监控目录和面板，按节点应用变化
    Server {
        #[arg(long)]
        bin_dir: Option<PathBuf>,
    },
    /// 拆分旧版 config.json，保留源文件
    Import { file: PathBuf },
    /// 显示节点及运行状态
    List,
    /// 拉取并校验面板配置，可选检查空闲端口
    Check {
        #[arg(long)]
        ports: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&args.dir)?;
    let dir = args.dir.canonicalize()?;
    match args.action.unwrap_or(Action::Tui) {
        Action::Tui => tui::run(&dir),
        Action::Import { file } => config::import(&dir, &file),
        Action::Server { bin_dir } => {
            let exe = std::env::current_exe()?;
            runtime::serve(&dir, bin_dir.as_deref().unwrap_or(exe.parent().unwrap())).await
        }
        Action::List => {
            for path in config::paths(&dir)? {
                println!("{}  {}", path.display(), runtime::status(&path));
            }
            Ok(())
        }
        Action::Check { ports } => {
            let client = runtime::client()?;
            let mut failed = 0;
            for path in config::paths(&dir)? {
                let result: Result<_> = async {
                    let n = config::read(&path)?;
                    if n["Enabled"] == false {
                        return Ok("已停用".to_owned());
                    }
                    let snapshot = panel::fetch(&client, &n, None).await?.context("空响应")?;
                    if n["NodeType"] == "tsubasa" && snapshot.data["enabled"] == false {
                        return Ok("面板已停用".to_owned());
                    }
                    let mut p = panel::plan(&n, &snapshot.data, &runtime::state(&path)?)?;
                    if let panel::Engine::Managed(m) = &mut p.engine {
                        m.fetch_users(&client).await?;
                        if m.peers.is_empty() {
                            return Ok("没有可用用户，暂不监听".into());
                        }
                    }
                    if ports {
                        runtime::probe(p.addr, p.tcp, p.udp)?;
                    }
                    Ok(format!(
                        "OK {} {}",
                        p.addr,
                        match (p.tcp, p.udp) {
                            (true, true) => "TCP+UDP",
                            (true, _) => "TCP",
                            _ => "UDP",
                        }
                    ))
                }
                .await;
                match result {
                    Ok(info) => println!("{}  {info}", path.display()),
                    Err(e) => {
                        eprintln!("{}  {e:#}", path.display());
                        failed += 1;
                    }
                }
            }
            if failed > 0 {
                bail!("{failed} 个节点未通过");
            }
            Ok(())
        }
    }
}
