//! What an agent needs to see inside the running app: a readable log, spans that time the work,
//! a watchdog that names what the UI thread is stuck in, and an opt-in local HTTP endpoint.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, LazyLock, Mutex, MutexGuard, OnceLock,
    },
    thread::{JoinHandle, ThreadId},
    time::{Duration, Instant},
};

/// The port `--debug` serves on.
pub const DEFAULT_PORT: u16 = 47821;
/// Spans this long are logged even outside debug mode.
const LOG_SPAN: Duration = Duration::from_millis(100);
/// A UI heartbeat older than this is a stall.
const STALL_MS: u64 = 400;
/// An active span older than this is logged once as slow.
const SLOW: Duration = Duration::from_secs(2);
/// Durations kept per span name for the percentiles.
const RECENT: usize = 256;
/// Stalls kept for /status.
const STALLS: usize = 32;
/// How long a debug route waits for the UI thread.
const UI_WAIT: Duration = Duration::from_secs(2);

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static DEBUG: AtomicBool = AtomicBool::new(false);
/// Uptime in ms of the UI thread's last heartbeat, plus one, so zero means none yet.
static BEAT: AtomicU64 = AtomicU64::new(0);
static UI_THREAD: OnceLock<ThreadId> = OnceLock::new();
static STATE: Mutex<State> = Mutex::new(State {
    next: 0,
    active: BTreeMap::new(),
    stats: BTreeMap::new(),
    stalls: VecDeque::new(),
});

struct State {
    next: u64,
    active: BTreeMap<u64, Active>,
    stats: BTreeMap<&'static str, Stats>,
    stalls: VecDeque<Stall>,
}

struct Active {
    name: &'static str,
    detail: String,
    thread: String,
    tid: ThreadId,
    start: Instant,
    slow_logged: bool,
}

#[derive(Default)]
struct Stats {
    count: u64,
    total: Duration,
    max: Duration,
    last: Duration,
    recent: VecDeque<Duration>,
}

struct Stall {
    at_ms: u64,
    /// None while the stall lasts.
    ms: Option<u64>,
    ui_spans: Vec<String>,
}

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn uptime_ms() -> u64 {
    START.elapsed().as_millis() as u64
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 10_000.0).round() / 10.0
}

fn thread_label(thread: &std::thread::Thread) -> String {
    match thread.name() {
        Some(name) => name.to_owned(),
        None => {
            let id = format!("{:?}", thread.id());
            format!("tid-{}", id.trim_start_matches("ThreadId(").trim_end_matches(')'))
        }
    }
}

/// `%LOCALAPPDATA%\kbach-search\logs`: the log and debug screenshots.
pub fn log_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("kbach-search/logs")
}

/// Appends `<local time> +<uptime>s [<thread>] <message>` to `launcher.log`.
pub fn log(message: &str) {
    let line = format!(
        "{} +{:.3}s [{}] {message}\n",
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z"),
        START.elapsed().as_secs_f64(),
        thread_label(&std::thread::current()),
    );
    let dir = log_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("launcher.log"))
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// `std::thread::spawn` with a name, so logs and spans say which thread.
pub fn spawn<T: Send + 'static>(
    name: &str,
    f: impl FnOnce() -> T + Send + 'static,
) -> JoinHandle<T> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .expect("failed to spawn thread")
}

/// Times a piece of work until dropped: listed as active meanwhile, then counted in the stats.
#[must_use = "a span measures until it is dropped"]
pub struct Span {
    id: u64,
    name: &'static str,
    start: Instant,
}

pub fn span(name: &'static str, detail: impl Into<String>) -> Span {
    let start = Instant::now();
    let thread = std::thread::current();
    let mut s = state();
    s.next += 1;
    let id = s.next;
    s.active.insert(
        id,
        Active {
            name,
            detail: detail.into(),
            thread: thread_label(&thread),
            tid: thread.id(),
            start,
            slow_logged: false,
        },
    );
    Span { id, name, start }
}

impl Drop for Span {
    fn drop(&mut self) {
        let elapsed = self.start.elapsed();
        let detail = {
            let mut s = state();
            s.stats.entry(self.name).or_default().record(elapsed);
            s.active.remove(&self.id).map(|a| a.detail).unwrap_or_default()
        };
        if elapsed >= LOG_SPAN || DEBUG.load(Ordering::Relaxed) {
            log(&format!(
                "span name={} ms={:.1} detail={detail}",
                self.name,
                ms(elapsed)
            ));
        }
    }
}

impl Stats {
    fn record(&mut self, d: Duration) {
        self.count += 1;
        self.total += d;
        self.max = self.max.max(d);
        self.last = d;
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(d);
    }

    /// The nearest-rank `p`th percentile of the recent durations.
    fn percentile(&self, p: usize) -> Duration {
        let mut sorted: Vec<Duration> = self.recent.iter().copied().collect();
        sorted.sort();
        let rank = (p * sorted.len()).div_ceil(100).max(1);
        sorted.get(rank - 1).copied().unwrap_or_default()
    }

    fn json(&self) -> Value {
        json!({
            "count": self.count,
            "total_ms": ms(self.total),
            "max_ms": ms(self.max),
            "last_ms": ms(self.last),
            "p50_ms": ms(self.percentile(50)),
            "p95_ms": ms(self.percentile(95)),
        })
    }
}

/// Called by a repeating UI-thread timer; the watchdog reads its age.
pub fn heartbeat() {
    let _ = UI_THREAD.set(std::thread::current().id());
    BEAT.store(uptime_ms() + 1, Ordering::Relaxed);
}

fn last_beat() -> Option<u64> {
    BEAT.load(Ordering::Relaxed).checked_sub(1)
}

fn heartbeat_age_ms() -> Option<u64> {
    last_beat().map(|beat| uptime_ms().saturating_sub(beat))
}

/// What one watchdog check changes.
#[derive(Debug, PartialEq, Eq)]
enum Watch {
    Calm,
    /// The UI thread's last heartbeat, at `at`, is too old.
    Begin { at: u64 },
    Ongoing,
    End { ms: u64 },
}

/// `open` is the last heartbeat before the stall under way, `beat` the last heartbeat and `now`
/// the uptime, all in ms.
fn watch(open: Option<u64>, beat: Option<u64>, now: u64) -> Watch {
    let Some(beat) = beat else {
        return Watch::Calm;
    };
    let stalled = now.saturating_sub(beat) > STALL_MS;
    match open {
        None if stalled => Watch::Begin { at: beat },
        None => Watch::Calm,
        Some(began) if beat == began => Watch::Ongoing,
        Some(began) => Watch::End {
            ms: beat.saturating_sub(began),
        },
    }
}

/// Starts the thread that logs UI stalls and spans running longer than 2 s.
pub fn start_watchdog() {
    spawn("debug-watchdog", || {
        let mut open = None;
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let now = uptime_ms();
            match watch(open, last_beat(), now) {
                Watch::Begin { at } => {
                    open = Some(at);
                    let ui = UI_THREAD.get().copied();
                    let (ui_spans, all) = {
                        let s = state();
                        let describe = |a: &Active| {
                            format!(
                                "{}({}) {}ms on {}",
                                a.name,
                                a.detail,
                                a.start.elapsed().as_millis(),
                                a.thread
                            )
                        };
                        let ui_spans: Vec<String> = s
                            .active
                            .values()
                            .filter(|a| Some(a.tid) == ui)
                            .map(describe)
                            .collect();
                        (ui_spans, s.active.values().map(describe).collect::<Vec<_>>())
                    };
                    log(&format!(
                        "stall ui begin age_ms={} ui_spans=[{}] active=[{}]",
                        now - at,
                        ui_spans.join(", "),
                        all.join(", ")
                    ));
                    let mut s = state();
                    if s.stalls.len() == STALLS {
                        s.stalls.pop_front();
                    }
                    s.stalls.push_back(Stall {
                        at_ms: at,
                        ms: None,
                        ui_spans,
                    });
                }
                Watch::End { ms } => {
                    open = None;
                    log(&format!("stall ui end ms={ms}"));
                    if let Some(stall) = state().stalls.back_mut() {
                        stall.ms = Some(ms);
                    }
                }
                Watch::Calm | Watch::Ongoing => {}
            }
            let slow: Vec<String> = state()
                .active
                .values_mut()
                .filter(|a| !a.slow_logged && a.start.elapsed() >= SLOW)
                .map(|a| {
                    a.slow_logged = true;
                    format!(
                        "slow name={} thread={} ms={} detail={}",
                        a.name,
                        a.thread,
                        a.start.elapsed().as_millis(),
                        a.detail
                    )
                })
                .collect();
            for line in slow {
                log(&line);
            }
        }
    });
}

/// The generic part of /status, with the app's own fields under `app`.
pub fn status(app: Value) -> Value {
    let s = state();
    let mut status = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "uptime_ms": uptime_ms(),
        "ui_heartbeat_age_ms": heartbeat_age_ms(),
        "active_spans": s.active.values().map(|a| json!({
            "name": a.name,
            "thread": a.thread,
            "age_ms": ms(a.start.elapsed()),
            "detail": a.detail,
        })).collect::<Vec<_>>(),
        "stats": s.stats.iter()
            .map(|(name, stats)| (name.to_string(), stats.json()))
            .collect::<serde_json::Map<_, _>>(),
        "stalls": s.stalls.iter().map(|stall| json!({
            "at_uptime_ms": stall.at_ms,
            "ms": stall.ms,
            "ui_spans": stall.ui_spans,
        })).collect::<Vec<_>>(),
        "app": app,
    });
    drop(s);
    if let (Some(process), Some(object)) = (process(), status.as_object_mut()) {
        object.insert("process".into(), process);
    }
    status
}

#[cfg(windows)]
fn process() -> Option<Value> {
    use windows::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
            Threading::{GetCurrentProcess, GetProcessTimes},
        },
    };
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let (memory_ok, times_ok) = unsafe {
        let process = GetCurrentProcess();
        (
            GetProcessMemoryInfo(
                process,
                (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                memory.cb,
            )
            .is_ok(),
            GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user).is_ok(),
        )
    };
    let to_ms = |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) / 10_000;
    Some(json!({
        "working_set_bytes": memory_ok.then_some(memory.WorkingSetSize),
        "private_bytes": memory_ok.then_some(memory.PrivateUsage),
        "cpu_user_ms": times_ok.then(|| to_ms(user)),
        "cpu_kernel_ms": times_ok.then(|| to_ms(kernel)),
    }))
}

#[cfg(not(windows))]
fn process() -> Option<Value> {
    None
}

/// One parsed HTTP request: the method, the path and the decoded query pairs.
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
}

impl Request {
    pub fn param(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

pub struct Response {
    pub status: u16,
    pub body: Value,
}

impl Response {
    pub fn ok(body: Value) -> Self {
        Self { status: 200, body }
    }

    pub fn error(status: u16, message: &str) -> Self {
        Self {
            status,
            body: json!({ "error": message }),
        }
    }
}

/// An app route: `run` answers `method path`.
pub struct Route {
    pub method: &'static str,
    pub path: &'static str,
    pub run: Box<dyn Fn(&Request) -> Response + Send>,
}

/// Runs `f` on the UI thread and waits up to 2 s for its result. A UI thread that does not get
/// to it in time answers 503 with the heartbeat age, which is itself the diagnosis.
pub fn on_ui<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Response> {
    let (tx, rx) = mpsc::sync_channel(1);
    if slint::invoke_from_event_loop(move || {
        let _ = tx.send(f());
    })
    .is_err()
    {
        return Err(Response::error(503, "event loop stopped"));
    }
    rx.recv_timeout(UI_WAIT).map_err(|_| Response {
        status: 503,
        body: json!({ "error": "ui thread busy", "heartbeat_age_ms": heartbeat_age_ms() }),
    })
}

/// Serves `GET /status` and the app's `routes` on 127.0.0.1:`port`, one request at a time on a
/// `debug-http` thread, and turns on debug mode: every span is logged.
pub fn serve(port: u16, app_status: impl Fn() -> Value + Send + 'static, routes: Vec<Route>) {
    DEBUG.store(true, Ordering::Relaxed);
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(e) => {
            log(&format!("debug server: cannot listen on 127.0.0.1:{port}: {e}"));
            return;
        }
    };
    log(&format!("debug server listening on 127.0.0.1:{port}"));
    spawn("debug-http", move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let response = match read_head(&mut stream).as_deref().and_then(parse_request) {
                None => Response::error(400, "bad request"),
                Some(request) if request.method == "GET" && request.path == "/status" => {
                    Response::ok(status(app_status()))
                }
                Some(request) => match routes
                    .iter()
                    .find(|r| r.method == request.method && r.path == request.path)
                {
                    Some(route) => (route.run)(&request),
                    None => Response {
                        status: 404,
                        body: json!({
                            "error": "no such route",
                            "routes": std::iter::once("GET /status".to_string())
                                .chain(routes.iter().map(|r| format!("{} {}", r.method, r.path)))
                                .collect::<Vec<_>>(),
                        }),
                    },
                },
            };
            write_response(&mut stream, &response);
        }
    });
}

/// Reads up to the blank line that ends the headers. The routes take no body.
fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return None;
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(&chunk[..n]);
    }
    Some(String::from_utf8_lossy(&head).into_owned())
}

fn parse_request(head: &str) -> Option<Request> {
    let mut parts = head.lines().next()?.split_whitespace();
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if !version.starts_with("HTTP/") || parts.next().is_some() {
        return None;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Some(Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (percent_decode(key), percent_decode(value))
            })
            .collect(),
    })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                hex(bytes[i + 1]).zip(hex(bytes[i + 2])).map(|(h, l)| h << 4 | l)
            }
            _ => None,
        };
        match (escaped, bytes[i]) {
            (Some(byte), _) => {
                out.push(byte);
                i += 3;
            }
            (None, b'+') => {
                out.push(b' ');
                i += 1;
            }
            (None, byte) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn write_response(stream: &mut TcpStream, response: &Response) {
    let body = serde_json::to_string_pretty(&response.body).unwrap_or_default() + "\n";
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        response.status,
        body.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_count_max_and_percentiles() {
        let mut stats = Stats::default();
        for ms in (1..=100).rev() {
            stats.record(Duration::from_millis(ms));
        }
        let json = stats.json();
        assert_eq!(json["count"], 100);
        assert_eq!(json["max_ms"], 100.0);
        assert_eq!(json["last_ms"], 1.0);
        assert_eq!(json["p50_ms"], 50.0);
        assert_eq!(json["p95_ms"], 95.0);
        assert_eq!(json["total_ms"], 5050.0);
    }

    #[test]
    fn percentiles_cover_only_recent_durations() {
        let mut stats = Stats::default();
        stats.record(Duration::from_secs(60));
        for _ in 0..RECENT {
            stats.record(Duration::from_millis(10));
        }
        let json = stats.json();
        assert_eq!(json["max_ms"], 60_000.0);
        assert_eq!(json["p95_ms"], 10.0);
    }

    #[test]
    fn a_span_is_active_until_dropped_then_counted() {
        let span = span("test.span", "detail");
        let active = status(Value::Null)["active_spans"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == "test.span" && a["detail"] == "detail");
        assert!(active);
        drop(span);
        let status = status(Value::Null);
        assert!(!status["active_spans"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == "test.span"));
        assert_eq!(status["stats"]["test.span"]["count"], 1);
    }

    #[test]
    fn watch_reports_one_begin_and_one_end_per_stall() {
        assert_eq!(watch(None, None, 5_000), Watch::Calm);
        assert_eq!(watch(None, Some(1_000), 1_300), Watch::Calm);
        assert_eq!(watch(None, Some(1_000), 1_401), Watch::Begin { at: 1_000 });
        assert_eq!(watch(Some(1_000), Some(1_000), 3_000), Watch::Ongoing);
        assert_eq!(watch(Some(1_000), Some(2_900), 3_000), Watch::End { ms: 1_900 });
        // A new stall right after recovery ends the old one first.
        assert_eq!(watch(Some(1_000), Some(2_000), 3_000), Watch::End { ms: 1_000 });
        assert_eq!(watch(None, Some(2_000), 3_000), Watch::Begin { at: 2_000 });
    }

    #[test]
    fn parses_request_line_and_khmer_query() {
        let request = parse_request(
            "POST /query?q=%E1%9E%80%E1%9E%B6%E1%9E%9A+doc&x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/query");
        assert_eq!(request.param("q"), Some("ការ doc"));
        assert_eq!(request.param("x"), Some(""));
        assert_eq!(request.param("missing"), None);
    }

    #[test]
    fn keeps_malformed_escapes_and_rejects_bad_request_lines() {
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
        assert_eq!(percent_decode("a%2Bb"), "a+b");
        assert_eq!(parse_request("GET /status"), None);
        assert_eq!(parse_request("GET /status FTP/1"), None);
        assert_eq!(parse_request(""), None);
    }
}
