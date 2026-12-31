use crate::{
    config::{self, PROTOCOLS, text},
    runtime,
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{self, Event, KeyCode as K, KeyEventKind, KeyModifiers};
use ratatui::{
    prelude::*,
    widgets::{Block, List, ListItem, ListState, Paragraph, Wrap},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const FIELDS: &[(&str, &str, &[&str])] = &[
    ("名称", "Name", &[]),
    ("协议", "NodeType", PROTOCOLS),
    ("面板 ID", "NodeID", &[]),
    ("面板地址", "ApiHost", &[]),
    ("通信密钥", "ApiKey", &[]),
    ("监听 IP", "ListenIP", &[]),
    ("本地端口", "ListenPort", &[]),
    ("核心", "Core", &["sing", "xray", "hysteria2"]),
    (
        "证书来源",
        "CertMode",
        &["panel", "file", "self", "http", "dns"],
    ),
    ("证书域名", "CertDomain", &[]),
    ("证书文件", "CertFile", &[]),
    ("私钥文件", "KeyFile", &[]),
    ("TUN 网关 CIDR", "TunAddress", &[]),
];

struct Form {
    original: Value,
    file: Option<PathBuf>,
    values: Vec<String>,
    index: usize,
    cursor: usize,
}

impl Form {
    fn new(file: Option<PathBuf>, n: Value) -> Self {
        let values = FIELDS
            .iter()
            .enumerate()
            .map(|(i, (_, key, _))| {
                let v = if (8..=11).contains(&i) {
                    &n["CertConfig"][key]
                } else {
                    &n[key]
                };
                if i == 8 && matches!(text(v), "none" | "") {
                    "panel".into()
                } else if v.is_number() {
                    v.to_string()
                } else {
                    text(v).to_owned()
                }
            })
            .collect();
        let mut f = Self {
            original: n,
            file,
            values,
            index: 0,
            cursor: 0,
        };
        f.end();
        f
    }
    fn visible(&self, i: usize) -> bool {
        match i {
            7..=11 if self.values[1] == "tsubasa" => false,
            9 => matches!(self.values[8].as_str(), "self" | "http" | "dns"),
            10 | 11 => self.values[8] == "file",
            12 => self.values[1] == "tsubasa",
            _ => true,
        }
    }
    fn end(&mut self) {
        self.cursor = self.values[self.index].len();
    }
    fn step(&mut self, delta: isize) {
        loop {
            self.index = (self.index as isize + delta).rem_euclid(FIELDS.len() as isize) as usize;
            if self.visible(self.index) {
                break;
            }
        }
        self.end();
    }
    fn edit(&mut self, k: K, ctrl: bool) {
        let choices = FIELDS[self.index].2;
        let v = &mut self.values[self.index];
        match k {
            K::Up | K::BackTab => self.step(-1),
            K::Down | K::Tab | K::Enter => self.step(1),
            K::Left | K::Right if !choices.is_empty() => {
                let i = choices.iter().position(|s| s == v).unwrap_or(0);
                *v = choices
                    [(i + if k == K::Left { choices.len() - 1 } else { 1 }) % choices.len()]
                .to_owned();
                self.end();
            }
            _ if !choices.is_empty() => {}
            K::Char('u') if ctrl => {
                v.clear();
                self.cursor = 0;
            }
            K::Char(c) if !ctrl && !c.is_control() => {
                v.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
            K::Left | K::Backspace if self.cursor > 0 => {
                self.cursor = v[..self.cursor].char_indices().next_back().unwrap().0;
                if k == K::Backspace {
                    v.remove(self.cursor);
                }
            }
            K::Right if self.cursor < v.len() => {
                self.cursor += v[self.cursor..].chars().next().unwrap().len_utf8()
            }
            K::Delete if self.cursor < v.len() => {
                v.remove(self.cursor);
            }
            K::Home => self.cursor = 0,
            K::End => self.end(),
            _ => {}
        }
    }
    fn commit(&self, dir: &Path) -> Result<PathBuf> {
        if let Some(path) = &self.file {
            ensure!(
                config::read(path)? == self.original,
                "文件已被修改，请退出编辑后重试"
            );
        }
        let mut n = self.original.clone();
        for (i, (_, key, _)) in FIELDS.iter().enumerate() {
            if !self.visible(i) {
                continue;
            }
            let v = self.values[i].trim();
            let obj = if (8..=11).contains(&i) {
                &mut n["CertConfig"]
            } else {
                &mut n
            };
            if v.is_empty() && i != 2 {
                if let Some(m) = obj.as_object_mut() {
                    m.remove(*key);
                }
            } else if i == 2 || i == 6 {
                obj[key] = json!(v.parse::<u32>().context("ID 和端口必须是整数")?);
            } else {
                obj[key] = json!(v);
            }
        }
        if n["Core"] != self.original["Core"] {
            n.as_object_mut().unwrap().remove("CoreConfig");
        }
        config::save(dir, self.file.as_deref(), &n)
    }
    fn draw(&self, frame: &mut Frame, area: Rect) {
        let mut selected = 0;
        let items = FIELDS
            .iter()
            .enumerate()
            .filter(|(i, _)| self.visible(*i))
            .enumerate()
            .map(|(row, (i, (name, _, choices)))| {
                let v = &self.values[i];
                let mut value = if i == 4 {
                    "•".repeat(v.chars().count())
                } else {
                    v.clone()
                };
                if i == self.index {
                    selected = row;
                    if choices.is_empty() {
                        value.insert(
                            if i == 4 {
                                v[..self.cursor].chars().count() * '•'.len_utf8()
                            } else {
                                self.cursor
                            },
                            '│',
                        );
                    }
                }
                if !choices.is_empty() {
                    value = format!("‹ {value} ›");
                }
                if v.is_empty() && (i == 5 || i == 6) {
                    value.push_str("跟随面板");
                }
                ListItem::new(Line::from(vec![format!("{name}  ").cyan(), value.into()]))
            })
            .collect::<Vec<_>>();
        let list = List::new(items)
            .block(Block::bordered().title(if self.file.is_some() {
                " 编辑单个节点 "
            } else {
                " 新建节点 "
            }))
            .highlight_style(Style::new().bg(Color::DarkGray).bold())
            .highlight_symbol(" › ");
        frame.render_stateful_widget(
            list,
            area,
            &mut ListState::default().with_selected(Some(selected)),
        );
    }
}

pub fn run(dir: &Path) -> Result<()> {
    let mut terminal = ratatui::init();
    let result = ui(&mut terminal, dir);
    ratatui::restore();
    result
}

fn ui(terminal: &mut ratatui::DefaultTerminal, dir: &Path) -> Result<()> {
    let mut index = 0usize;
    let mut form: Option<Form> = None;
    let mut message = String::new();
    let mut delete: Option<PathBuf> = None;
    loop {
        let paths = config::paths(dir)?;
        index = index.min(paths.len().saturating_sub(1));
        let selected = paths.get(index);
        let mut rows = Vec::new();
        let mut detail = String::new();
        for (i, path) in paths.iter().enumerate() {
            let status = runtime::status(path);
            let (name, protocol, id, tag) = match config::read(path) {
                Ok(v) => {
                    let label = if v["Enabled"] == false || status == "已停用" {
                        "停用".gray()
                    } else if status.contains('·') {
                        "异常".red()
                    } else if status.starts_with("运行") {
                        "在线".green()
                    } else {
                        "等待".yellow()
                    };
                    (
                        text(&v["Name"]).to_owned(),
                        text(&v["NodeType"]).to_owned(),
                        v["NodeID"].to_string(),
                        label,
                    )
                }
                Err(_) => ("配置无效".into(), "?".into(), "?".into(), "错误".red()),
            };
            if i == index {
                detail = format!(
                    "{}  ·  {status}",
                    path.file_name().unwrap().to_string_lossy()
                );
            }
            rows.push(ListItem::new(Line::from(vec![
                tag,
                format!("   #{id:<5} {protocol:<13} ").cyan(),
                name.into(),
            ])));
        }
        if rows.is_empty() {
            rows.push(ListItem::new(
                "  还没有节点。按 A 新建，或使用 v2bx import 导入旧配置。",
            ));
        }
        terminal.draw(|frame| {
            let [title, body, status, help] = Layout::vertical([
                Constraint::Length(2),
                Constraint::Min(3),
                Constraint::Length(3),
                Constraint::Length(2),
            ])
            .areas(frame.area());
            frame.render_widget(
                Paragraph::new(format!(" V2bX   /   节点管理     {} 个节点", paths.len()))
                    .bold()
                    .cyan(),
                title,
            );
            let hint = if let Some(f) = &form {
                f.draw(frame, body);
                " ↑↓ 切换字段   ←→ 选择或移光标   Ctrl+U 清空   Ctrl+S 保存   Esc 取消"
            } else {
                let list = List::new(rows)
                    .block(Block::bordered().title(" 状态   节点 ID   协议          名称 "))
                    .highlight_style(Style::new().bg(Color::DarkGray).bold())
                    .highlight_symbol(" › ");
                frame.render_stateful_widget(
                    list,
                    body,
                    &mut ListState::default().with_selected(Some(index)),
                );
                " ↑↓ 选择   Enter 编辑   A 新建   C 复制   空格 启停   D 删除   Q 退出"
            };
            let line = if let Some(p) = &delete {
                format!(
                    "确认删除 {}？按 Y 确认，其他键取消",
                    p.file_name().unwrap().to_string_lossy()
                )
            } else if !message.is_empty() {
                message.clone()
            } else if form.is_some() {
                "端口留空跟随面板。Tsubasa 填写与面板相同的私网网关，如 10.90.0.1/24。".into()
            } else {
                detail
            };
            frame.render_widget(
                Paragraph::new(line).wrap(Wrap { trim: true }).yellow(),
                status,
            );
            frame.render_widget(Paragraph::new(hint).wrap(Wrap { trim: true }).cyan(), help);
        })?;
        if !event::poll(Duration::from_secs(1))? {
            if form.is_none() {
                message.clear();
            }
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == K::Char('c') {
            break;
        }
        message.clear();
        let action: Result<()> = (|| {
            if let Some(p) = delete.take() {
                if matches!(key.code, K::Char('y' | 'Y')) {
                    fs::remove_file(p)?;
                    message = "节点已删除".into();
                }
            } else if let Some(f) = &mut form {
                match key.code {
                    K::Esc => form = None,
                    K::Char('s') if ctrl => {
                        let file = f.commit(dir)?;
                        index = config::paths(dir)?
                            .iter()
                            .position(|p| p == &file)
                            .unwrap_or(0);
                        form = None;
                        message = "已保存，仅应用此节点".into();
                    }
                    k => f.edit(k, ctrl),
                }
            } else {
                match key.code {
                    K::Up | K::Char('k') => index = index.saturating_sub(1),
                    K::Down | K::Char('j') => index += 1,
                    K::Char('a' | 'A') => {
                        form = Some(Form::new(
                            None,
                            json!({"Core":"sing","NodeType":"vless","ApiHost":"https://"}),
                        ))
                    }
                    k if selected.is_some() => {
                        let p = selected.unwrap();
                        match k {
                            K::Enter | K::Char('e' | 'E') => {
                                form = Some(Form::new(Some(p.clone()), config::read(p)?))
                            }
                            K::Char('c' | 'C') => {
                                let mut n = config::read(p)?;
                                n["NodeID"] = Value::Null;
                                n["Name"] = Value::Null;
                                n["ListenPort"] = Value::Null;
                                form = Some(Form::new(None, n));
                            }
                            K::Char(' ') => {
                                let mut n = config::read(p)?;
                                n["Enabled"] = json!(n["Enabled"] == false);
                                config::save(dir, Some(p), &n)?;
                            }
                            K::Char('d' | 'D') => delete = Some(p.clone()),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            Ok(())
        })();
        if let Err(e) = action {
            message = format!("{e:#}");
        } else if form.is_none() && !ctrl && matches!(key.code, K::Char('q' | 'Q')) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    #[test]
    fn editing_preserves_unknown_fields_and_masks_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let n = json!({"ApiHost":"https://panel.example","ApiKey":"never-display","NodeID":9,"Core":"sing","NodeType":"vless","Extra":{"flag":true}});
        let mut f = Form::new(None, n);
        f.edit(K::Char('杭'), false);
        f.edit(K::Char('州'), false);
        f.edit(K::Left, false);
        f.edit(K::Backspace, false);
        let path = f.commit(dir.path()).unwrap();
        let saved = config::read(&path).unwrap();
        assert_eq!(saved["Name"], "州");
        assert_eq!(saved["Extra"]["flag"], true);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| f.draw(frame, frame.area())).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains('•') && !screen.contains("never-display"));
    }
}
