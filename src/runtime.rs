use crate::{
    config::{self, number},
    panel::{self, Engine, Plan, Snapshot},
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use socket2::{Domain, Socket, Type};
use std::{
    collections::{HashMap, HashSet},
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::watch,
    time::{sleep, timeout},
};

pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .build()?)
}

pub fn probe(addr: SocketAddr, tcp: bool, udp: bool) -> Result<()> {
    for (needed, ty, name) in [(tcp, Type::STREAM, "TCP"), (udp, Type::DGRAM, "UDP")] {
        if !needed {
            continue;
        }
        let socket = Socket::new(Domain::for_address(addr), ty, None)?;
        if name == "TCP" {
            socket.set_reuse_address(true)?;
        }
        let result = socket.bind(&addr.into()).and_then(|_| {
            if name == "TCP" {
                socket.listen(1)
            } else {
                Ok(())
            }
        });
        if let Err(e) = result {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                bail!("{name} {addr} 已占用，释放后将自动重试");
            }
            bail!("{name} {addr} 无法监听，{e}");
        }
    }
    Ok(())
}

pub fn state(path: &Path) -> Result<PathBuf> {
    let dir = path
        .parent()
        .unwrap()
        .join(".state")
        .join(path.file_name().unwrap());
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn status(path: &Path) -> String {
    let file = path
        .parent()
        .unwrap()
        .join(".state")
        .join(path.file_name().unwrap())
        .join("status");
    let content = fs::read_to_string(file).unwrap_or_default();
    if let Some((pid, msg)) = content.split_once('\n')
        && let Ok(id) = pid.parse::<i32>()
        && id > 0
        && unsafe { libc::kill(id, 0) } == 0
    {
        return msg.into();
    }
    "未运行".to_owned()
}

async fn stop(mut child: Child) {
    if let Some(pid) = child.id() {
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
        if timeout(Duration::from_secs(8), child.wait()).await.is_err() {
            let _ = child.kill().await;
        }
    }
}

#[cfg(target_os = "linux")]
fn bound_udp(pid: u32, port: u16) -> bool {
    let sockets: HashSet<_> = fs::read_dir(format!("/proc/{pid}/fd"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| fs::read_link(e.path()).ok())
        .collect();
    ["udp", "udp6"].iter().any(|name| {
        fs::read_to_string(format!("/proc/{pid}/net/{name}"))
            .unwrap_or_default()
            .lines()
            .skip(1)
            .any(|line| {
                let mut fields = line.split_whitespace();
                fields
                    .nth(1)
                    .is_some_and(|s| s.ends_with(&format!(":{port:04X}")))
                    && fields.nth(7).is_some_and(|ino| {
                        sockets.contains(&PathBuf::from(format!("socket:[{ino}]")))
                    })
            })
    })
}

async fn start(bin: &Path, plan: &Plan) -> Result<Child> {
    probe(plan.addr, plan.tcp, plan.udp)?;
    let mut command = match &plan.engine {
        Engine::Core(..) => {
            let mut cmd = Command::new(bin.join("v2bx-core"));
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
            cmd
        }
        Engine::Tsubasa {
            password,
            fec,
            upstream,
            tun,
        } => {
            let mut cmd = Command::new(bin.join(if upstream.is_some() {
                "tsubasa-server"
            } else {
                "tsubasa-tun"
            }));
            cmd.env("TSUBASA_PASSWORD", password)
                .arg("-firewall=false")
                .arg("-listen")
                .arg(plan.addr.to_string())
                .arg(format!("-fec={fec}"));
            if let Some(dest) = upstream {
                cmd.arg("-upstream").arg(dest.to_string());
            } else {
                cmd.args([
                    "-mode",
                    "server",
                    "-tun-addr",
                    tun,
                    "-gateway",
                    "-streams",
                    "-multi",
                ]);
            }
            cmd.stdin(Stdio::null()).stdout(Stdio::null());
            cmd
        }
    };
    // Never relay arbitrary core error bodies, URLs or credentials to the TUI.
    command.stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(target_os = "linux")]
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().with_context(|| {
        format!(
            "无法执行 {}",
            command.as_std().get_program().to_string_lossy()
        )
    })?;
    if let Engine::Core(input, _) = &plan.engine {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(input)?)
            .await?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        timeout(Duration::from_secs(150), async {
            while let Some(line) = lines.next_line().await? {
                if line == "V2BX_READY" {
                    return Ok(());
                }
            }
            bail!("核心启动失败，请检查用户、传输参数、证书及端口")
        })
        .await
        .context("核心启动超时")??;
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    } else {
        for _ in 0..100 {
            sleep(Duration::from_millis(50)).await;
            ensure!(
                child.try_wait()?.is_none(),
                "Tsubasa 启动失败，请检查上游、权限和监听端口"
            );
            #[cfg(target_os = "linux")]
            if bound_udp(child.id().unwrap(), plan.addr.port()) {
                return Ok(child);
            }
            #[cfg(not(target_os = "linux"))]
            if probe(plan.addr, false, true).is_err() {
                return Ok(child);
            }
        }
        stop(child).await;
        bail!("Tsubasa 未绑定指定 UDP 端口");
    }
    Ok(child)
}

#[derive(Default)]
struct Node {
    active: Option<(Plan, Child)>,
    cached: Option<Snapshot>,
}

impl Node {
    async fn close(&mut self) {
        if let Some((_, child)) = self.active.take() {
            stop(child).await;
        }
    }

    async fn apply(&mut self, bin: &Path, next: Plan) -> Result<()> {
        if let Some((old, _)) = &self.active
            && *old == next
        {
            return Ok(());
        }
        let overlap = self.active.as_ref().is_some_and(|(old, _)| {
            (old.addr.port() == next.addr.port()
                && ((old.tcp && next.tcp) || (old.udp && next.udp)))
                || matches!(old.engine, Engine::Tsubasa { upstream: None, .. })
        });
        if !overlap {
            // Keep serving the old port until the replacement actually listens.
            let new = start(bin, &next).await?;
            self.close().await;
            self.active = Some((next, new));
        } else {
            if self.active.as_ref().unwrap().0.addr.port() != next.addr.port() {
                probe(next.addr, next.tcp, next.udp)?;
            }
            let (old, child) = self.active.take().unwrap();
            stop(child).await;
            match start(bin, &next).await {
                Ok(child) => self.active = Some((next, child)),
                Err(e) => {
                    let restored = start(bin, &old).await.context("新配置和旧配置均启动失败")?;
                    self.active = Some((old, restored));
                    return Err(e.context("已回滚"));
                }
            }
        }
        Ok(())
    }

    async fn sync(&mut self, client: &Client, bin: &Path, path: &Path, dir: &Path) -> Result<u64> {
        let local = config::read(path)?;
        if local["Enabled"] == false {
            self.close().await;
            return Ok(60);
        }
        let fresh = panel::fetch(client, &local, self.cached.as_ref()).await?;
        let data = &fresh
            .as_ref()
            .or(self.cached.as_ref())
            .context("缺少面板快照")?
            .data;
        let interval = number(&data["base_config"]["pull_interval"])
            .unwrap_or(60)
            .clamp(10, 86400);
        // A local edit clears cached before sync. Only file-backed certificates
        // can change without a new local file or panel snapshot.
        if fresh.is_none()
            && let Some((running, _)) = &self.active
        {
            let recheck_cert = match &running.engine {
                Engine::Core(input, _) => input["Node"]["CertConfig"]["CertFile"].is_string(),
                Engine::Tsubasa { .. } => false,
            };
            if !recheck_cert {
                return Ok(interval);
            }
        }
        if local["NodeType"] == "tsubasa" && data["enabled"] == false {
            self.close().await;
        } else {
            self.apply(bin, panel::plan(&local, data, dir)?).await?;
        }
        // Failed plans must be fetched again even on servers that return 304.
        if fresh.is_some() {
            self.cached = fresh;
        }
        Ok(interval)
    }
}

async fn run_node(path: PathBuf, bin: PathBuf, client: Client, mut reload: watch::Receiver<()>) {
    let mut node = Node::default();
    let Ok(dir) = state(&path) else {
        eprintln!("无法创建状态目录 {}", path.display());
        return;
    };
    let mut previous = String::new();
    loop {
        let result = node.sync(&client, &bin, &path, &dir).await;
        let mut msg = match &node.active {
            Some((p, c)) => format!("运行中 {} PID {}", p.addr, c.id().unwrap_or_default()),
            None if result.is_ok() => "已停用".into(),
            None => "未启动".into(),
        };
        if let Err(err) = &result {
            msg.push_str(&format!(" · {err:#}"));
        }
        if previous != msg {
            eprintln!("{}  {}", path.display(), msg);
            let _ = config::atomic(
                &dir.join("status"),
                format!("{}\n{msg}", std::process::id()).as_bytes(),
                false,
            );
            previous = msg;
        }
        tokio::select! {
            _=sleep(Duration::from_secs(result.unwrap_or(10)))=>{},
            signal=reload.changed()=>{
                if signal.is_err(){break;}
                node.cached=None;
            },
            _=async { if let Some((_,child))=&mut node.active {let _=child.wait().await;} else {std::future::pending::<()>().await;} }=>{
                node.active=None;
                let _=fs::remove_file(dir.join("status"));
                previous.clear();
                sleep(Duration::from_secs(2)).await;
            }
        }
    }
    node.close().await;
    let _ = fs::remove_file(dir.join("status"));
}

pub async fn serve(dir: &Path, bin: &Path) -> Result<()> {
    let lock = fs::File::create(dir.join(".server.lock"))?;
    lock.try_lock().context("此目录已有服务运行")?;
    let client = client()?;
    let mut jobs = HashMap::new();
    let mut handles = tokio::task::JoinSet::new();
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut scan = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _=term.recv()=>break,
            _=tokio::signal::ctrl_c()=>break,
            _=scan.tick()=>{},
            Some(job)=handles.join_next()=>{if let Err(e)=job {eprintln!("节点任务异常 {e}");} continue;}
        }
        let paths = match config::paths(dir) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("配置目录不可读 {e}");
                continue;
            }
        };
        let seen: HashSet<_> = paths.iter().cloned().collect();
        jobs.retain(|path, _| seen.contains(path));
        for path in paths {
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            use std::os::unix::fs::MetadataExt;
            let stamp = (meta.ino(), meta.len(), meta.modified().ok());
            let (current, tx) = jobs.entry(path.clone()).or_insert_with(|| {
                let (tx, rx) = watch::channel(());
                handles.spawn(run_node(path, bin.to_owned(), client.clone(), rx));
                (stamp, tx)
            });
            if *current != stamp {
                *current = stamp;
                let _ = tx.send(());
            }
        }
        jobs.retain(|_, (_, tx)| !tx.is_closed());
    }
    drop(jobs);
    while handles.join_next().await.is_some() {}
    Ok(())
}
