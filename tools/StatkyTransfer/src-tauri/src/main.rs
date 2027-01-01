#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_CHUNK: usize = 262_144;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileEntry {
    id: usize,
    name: String,
    size: u64,
    ext: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LogEntry {
    time_ms: u64,
    client: String,
    action: String,
    detail: String,
    status: u16,
    bytes: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSnapshot {
    running: bool,
    folder: String,
    port: u16,
    vm_url: String,
    lan_urls: Vec<String>,
    files: Vec<FileEntry>,
    total_size: u64,
    requests: u64,
    bytes_sent: u64,
    logs: Vec<LogEntry>,
    version: String,
}

#[derive(Clone)]
struct Inner {
    folder: PathBuf,
    port: u16,
}

struct ServerShared {
    folder: PathBuf,
    logs: VecDeque<LogEntry>,
    requests: u64,
    bytes_sent: u64,
}

struct ServerInfo {
    running: bool,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    lan_ips: Vec<String>,
}

struct AppState {
    inner: Mutex<Inner>,
    shared: Arc<Mutex<ServerShared>>,
    server: Mutex<ServerInfo>,
    config_dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Settings {
    folder: String,
    port: u16,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn clean_path(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{}", rest)
    } else if let Some(rest) = text.strip_prefix("\\\\?\\") {
        rest.to_string()
    } else {
        text
    }
}

fn normalize_folder(path: &Path) -> Result<PathBuf, String> {
    let mut p = path.to_path_buf();
    if p.is_file() {
        p = p
            .parent()
            .ok_or_else(|| "无法确定文件所在文件夹".to_string())?
            .to_path_buf();
    }
    if !p.is_dir() {
        return Err(format!("文件夹不存在：{}", path.display()));
    }
    let norm = fs::canonicalize(&p).unwrap_or(p);
    Ok(PathBuf::from(clean_path(&norm)))
}

fn settings_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("StatkyTransfer");
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn load_settings(dir: &Path) -> Option<Settings> {
    let data = fs::read_to_string(dir.join("settings.json")).ok()?;
    serde_json::from_str(&data).ok()
}

fn save_settings(dir: &Path, inner: &Inner) -> Option<()> {
    fs::create_dir_all(dir).ok()?;
    let text = serde_json::to_string_pretty(&Settings {
        folder: clean_path(&inner.folder),
        port: inner.port,
    })
    .ok()?;
    fs::write(dir.join("settings.json"), text).ok()?;
    Some(())
}

fn default_folder() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        for name in ["Downloads", "Desktop"] {
            let candidate = PathBuf::from(&profile).join(name);
            if candidate.is_dir() {
                return candidate;
            }
        }
        return PathBuf::from(profile);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn local_ips() -> Vec<String> {
    let mut ips: Vec<String> = Vec::new();
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.starts_with("127.") && !ips.contains(&ip) {
                    ips.push(ip);
                }
            }
        }
    }
    ips
}

fn list_files(folder: &Path) -> Vec<FileEntry> {
    let mut names: Vec<(String, u64)> = Vec::new();
    let Ok(rd) = fs::read_dir(folder) else {
        return Vec::new();
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        names.push((name, meta.len()));
    }
    names.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    names
        .into_iter()
        .enumerate()
        .map(|(i, (name, size))| {
            let ext = Path::new(&name)
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            FileEntry {
                id: i,
                name,
                size,
                ext,
            }
        })
        .collect()
}

fn safe_wire_name(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\r' | '\n' => ' ',
            '|' => '_',
            _ => c,
        })
        .collect()
}

fn push_log(
    shared: &Arc<Mutex<ServerShared>>,
    client: String,
    action: &str,
    detail: String,
    status: u16,
    bytes: u64,
) {
    if let Ok(mut s) = shared.lock() {
        s.requests += 1;
        if status == 200 {
            s.bytes_sent += bytes;
        }
        s.logs.push_front(LogEntry {
            time_ms: now_ms(),
            client,
            action: action.to_string(),
            detail,
            status,
            bytes,
        });
        s.logs.truncate(120);
    }
}

fn send_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &[u8],
    content_type: &str,
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.0 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        status,
        reason,
        content_type,
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return Some(v);
        }
    }
    None
}

fn handle_client(mut stream: TcpStream, shared: Arc<Mutex<ServerShared>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
    let client = stream
        .peer_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "unknown".to_string());
    let mut buf = [0u8; 8192];
    let n = stream.read(&mut buf).unwrap_or(0);
    if n == 0 {
        return;
    }
    let request = String::from_utf8_lossy(&buf[..n]);
    let first_line = request.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    if method != "GET" {
        let _ = send_response(
            &mut stream,
            405,
            "Method Not Allowed",
            b"method not allowed",
            "text/plain; charset=utf-8",
        );
        push_log(&shared, client, "GET", first_line.to_string(), 405, 0);
        return;
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let folder = shared
        .lock()
        .map(|s| s.folder.clone())
        .unwrap_or_else(|_| PathBuf::from("."));

    match path {
        "/list" => {
            let files = list_files(&folder);
            let mut body = String::new();
            for f in &files {
                body.push_str(&format!(
                    "{}|{}|{}\n",
                    f.id,
                    f.size,
                    safe_wire_name(&f.name)
                ));
            }
            let bytes = body.as_bytes();
            let _ = send_response(
                &mut stream,
                200,
                "OK",
                bytes,
                "text/plain; charset=utf-8",
            );
            push_log(
                &shared,
                client,
                "列表",
                format!("{} 个文件", files.len()),
                200,
                bytes.len() as u64,
            );
        }
        "/get" => {
            let idx_raw = query_value(query, "id").unwrap_or("-1");
            let off_raw = query_value(query, "off").unwrap_or("0");
            let len_raw = query_value(query, "len").unwrap_or("65536");
            let parsed = (|| -> Result<(i64, i64, i64), ()> {
                Ok((
                    idx_raw.parse::<i64>().map_err(|_| ())?,
                    off_raw.parse::<i64>().map_err(|_| ())?,
                    len_raw.parse::<i64>().map_err(|_| ())?,
                ))
            })();
            let Ok((idx, off, mut length)) = parsed else {
                let _ = send_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    b"bad request",
                    "application/octet-stream",
                );
                push_log(&shared, client, "下载", "参数错误".to_string(), 400, 0);
                return;
            };
            if length < 0 {
                length = 0;
            }
            if length as usize > MAX_CHUNK {
                length = MAX_CHUNK as i64;
            }
            let off = off.max(0) as u64;
            let files = list_files(&folder);
            if idx < 0 || idx as usize >= files.len() {
                let _ = send_response(
                    &mut stream,
                    404,
                    "Not Found",
                    b"no such file",
                    "application/octet-stream",
                );
                push_log(
                    &shared,
                    client,
                    "下载",
                    format!("文件不存在 (id={})", idx),
                    404,
                    0,
                );
                return;
            }
            let file = &files[idx as usize];
            let path_on_disk = folder.join(&file.name);
            let result: std::io::Result<Vec<u8>> = (|| {
                let mut f = File::open(&path_on_disk)?;
                f.seek(SeekFrom::Start(off))?;
                let mut data = Vec::new();
                f.take(length as u64).read_to_end(&mut data)?;
                Ok(data)
            })();
            match result {
                Ok(data) => {
                    let _ = send_response(
                        &mut stream,
                        200,
                        "OK",
                        &data,
                        "application/octet-stream",
                    );
                    push_log(
                        &shared,
                        client,
                        "下载",
                        format!("{} @ {}", file.name, off),
                        200,
                        data.len() as u64,
                    );
                }
                Err(_) => {
                    let _ = send_response(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        b"read error",
                        "application/octet-stream",
                    );
                    push_log(
                        &shared,
                        client,
                        "下载",
                        format!("读取失败：{}", file.name),
                        500,
                        0,
                    );
                }
            }
        }
        "/" => {
            let files = list_files(&folder);
            let body = format!(
                "StatkyOS transfer server\nFolder: {}\nFiles: {}\n",
                clean_path(&folder),
                files.len()
            );
            let bytes = body.as_bytes();
            let _ = send_response(
                &mut stream,
                200,
                "OK",
                bytes,
                "text/plain; charset=utf-8",
            );
            push_log(
                &shared,
                client,
                "首页",
                "transfer server".to_string(),
                200,
                bytes.len() as u64,
            );
        }
        _ => {
            let _ = send_response(
                &mut stream,
                404,
                "Not Found",
                b"not found",
                "application/octet-stream",
            );
            push_log(
                &shared,
                client,
                "请求",
                format!("未知路径 {}", path),
                404,
                0,
            );
        }
    }
}

impl AppState {
    fn new() -> Self {
        let config_dir = settings_dir();
        let saved = load_settings(&config_dir);
        let mut port = saved
            .as_ref()
            .map(|s| s.port)
            .filter(|p| *p > 0)
            .unwrap_or(8765);

        let mut arg_folder: Option<PathBuf> = None;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            if arg == "--port" || arg == "-p" {
                if let Some(value) = args.next() {
                    if let Ok(p) = value.parse::<u16>() {
                        if p > 0 {
                            port = p;
                        }
                    }
                }
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
            if arg_folder.is_none() {
                let p = PathBuf::from(&arg);
                if p.exists() {
                    if let Ok(folder) = normalize_folder(&p) {
                        arg_folder = Some(folder);
                    }
                }
            }
        }

        let mut folder = arg_folder.unwrap_or_else(|| {
            saved
                .as_ref()
                .map(|s| PathBuf::from(&s.folder))
                .filter(|p| p.is_dir())
                .unwrap_or_else(default_folder)
        });
        if let Ok(norm) = normalize_folder(&folder) {
            folder = norm;
        }
        if port == 0 {
            port = 8765;
        }

        let shared = Arc::new(Mutex::new(ServerShared {
            folder: folder.clone(),
            logs: VecDeque::new(),
            requests: 0,
            bytes_sent: 0,
        }));

        Self {
            inner: Mutex::new(Inner { folder, port }),
            shared,
            server: Mutex::new(ServerInfo {
                running: false,
                stop: Arc::new(AtomicBool::new(false)),
                handle: None,
                lan_ips: Vec::new(),
            }),
            config_dir,
        }
    }

    fn stop_running(&self) {
        let (flag, handle, was) = {
            let mut info = match self.server.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let was = info.running;
            info.running = false;
            let flag = info.stop.clone();
            let handle = info.handle.take();
            (flag, handle, was)
        };
        if was || handle.is_some() {
            flag.store(true, Ordering::SeqCst);
            if let Some(h) = handle {
                let _ = h.join();
            }
        }
    }

    fn start_current(&self, port: u16) -> Result<(), String> {
        if port == 0 {
            return Err("端口号无效".to_string());
        }
        let folder = match self.inner.lock() {
            Ok(mut inner) => {
                inner.port = port;
                inner.folder.clone()
            }
            Err(_) => return Err("状态不可用".to_string()),
        };
        if !folder.is_dir() {
            return Err("共享文件夹不存在，请重新选择".to_string());
        }
        self.stop_running();

        let listener = TcpListener::bind(("0.0.0.0", port))
            .map_err(|e| format!("无法监听端口 {}：{}", port, e))?;
        let _ = listener.set_nonblocking(true);

        {
            if let Ok(mut shared) = self.shared.lock() {
                shared.folder = folder.clone();
                shared.logs.clear();
                shared.requests = 0;
                shared.bytes_sent = 0;
            }
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let shared = self.shared.clone();
        let handle = thread::spawn(move || loop {
            if stop_thread.load(Ordering::SeqCst) {
                break;
            }
            match listener.accept() {
                Ok((stream, _)) => {
                    let shared = shared.clone();
                    thread::spawn(move || handle_client(stream, shared));
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(35));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(80));
                }
            }
        });

        let lan_ips = local_ips();
        if let Ok(mut info) = self.server.lock() {
            info.running = true;
            info.stop = stop;
            info.handle = Some(handle);
            info.lan_ips = lan_ips;
        }
        if let Ok(inner) = self.inner.lock() {
            let _ = save_settings(&self.config_dir, &inner);
        }
        Ok(())
    }

    fn set_folder_internal(&self, path: &Path) -> Result<(), String> {
        let folder = normalize_folder(path)?;
        if let Ok(mut inner) = self.inner.lock() {
            inner.folder = folder.clone();
            let _ = save_settings(&self.config_dir, &inner);
        }
        if let Ok(mut shared) = self.shared.lock() {
            shared.folder = folder;
        }
        Ok(())
    }

    fn select_dropped_path(&self, path: &Path) {
        if self.set_folder_internal(path).is_ok() {
            let running = self
                .server
                .lock()
                .map(|s| s.running)
                .unwrap_or(false);
            if !running {
                let port = self.inner.lock().map(|i| i.port).unwrap_or(8765);
                let _ = self.start_current(port);
            }
        }
    }

    fn snapshot(&self) -> AppSnapshot {
        let (folder, port) = match self.inner.lock() {
            Ok(i) => (i.folder.clone(), i.port),
            Err(_) => (PathBuf::new(), 8765),
        };
        let (running, lan_ips) = match self.server.lock() {
            Ok(s) => (
                s.running,
                if s.running {
                    s.lan_ips.clone()
                } else {
                    Vec::new()
                },
            ),
            Err(_) => (false, Vec::new()),
        };
        let (logs, requests, bytes_sent) = match self.shared.lock() {
            Ok(s) => (
                s.logs.iter().cloned().collect::<Vec<_>>(),
                s.requests,
                s.bytes_sent,
            ),
            Err(_) => (Vec::new(), 0, 0),
        };
        let files = list_files(&folder);
        let total_size = files.iter().map(|f| f.size).sum();
        let vm_url = format!("http://10.0.2.2:{}", port);
        let lan_urls = lan_ips
            .into_iter()
            .map(|ip| format!("http://{}:{}", ip, port))
            .collect();
        AppSnapshot {
            running,
            folder: clean_path(&folder),
            port,
            vm_url,
            lan_urls,
            files,
            total_size,
            requests,
            bytes_sent,
            logs,
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}

#[tauri::command]
fn get_state(state: tauri::State<AppState>) -> AppSnapshot {
    state.snapshot()
}

#[tauri::command]
fn choose_folder(state: tauri::State<AppState>) -> Result<AppSnapshot, String> {
    let current = state
        .inner
        .lock()
        .map(|i| i.folder.clone())
        .unwrap_or_default();
    let mut dialog = rfd::FileDialog::new().set_title("选择要共享给 StatkyOS 的文件夹");
    if current.is_dir() {
        dialog = dialog.set_directory(&current);
    }
    if let Some(path) = dialog.pick_folder() {
        state.set_folder_internal(&path)?;
    }
    Ok(state.snapshot())
}

#[tauri::command]
fn set_folder(path: String, state: tauri::State<AppState>) -> Result<AppSnapshot, String> {
    state.set_folder_internal(Path::new(&path))?;
    Ok(state.snapshot())
}

#[tauri::command]
fn start_server(port: u16, state: tauri::State<AppState>) -> Result<AppSnapshot, String> {
    state.start_current(port)?;
    Ok(state.snapshot())
}

#[tauri::command]
fn stop_server(state: tauri::State<AppState>) -> Result<AppSnapshot, String> {
    state.stop_running();
    Ok(state.snapshot())
}

#[tauri::command]
fn open_folder(state: tauri::State<AppState>) -> Result<(), String> {
    let folder = state
        .inner
        .lock()
        .map(|i| i.folder.clone())
        .unwrap_or_default();
    if !folder.is_dir() {
        return Err("共享文件夹不存在".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&folder)
            .spawn()
            .map_err(|e| format!("无法打开资源管理器：{}", e))?;
    }
    Ok(())
}

fn main() {
    let app_state = AppState::new();
    tauri::Builder::default()
        .manage(app_state)
        .setup(|app| {
            use tauri::Manager;
            let state = app.state::<AppState>();
            let (folder_ok, port) = match state.inner.lock() {
                Ok(i) => (i.folder.is_dir(), i.port),
                Err(_) => (false, 8765),
            };
            if folder_ok {
                let _ = state.start_current(port);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                if let Some(path) = paths.first() {
                    use tauri::Manager;
                    let state = window.state::<AppState>();
                    state.select_dropped_path(path);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            choose_folder,
            set_folder,
            start_server,
            stop_server,
            open_folder
        ])
        .run(tauri::generate_context!())
        .expect("failed to run StatkyTransfer");
}
