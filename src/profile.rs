// FLUX profiling reports, automated analysis and profile-guided optimisation data.
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

// ---------------------------------------------------------------------------
// Small JSON reader/writer (no external dependencies)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            Json::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }
    pub fn as_u64(&self) -> u64 {
        self.as_f64().unwrap_or(0.0).max(0.0).round() as u64
    }
    pub fn as_i64(&self) -> i64 {
        self.as_f64().unwrap_or(0.0).round() as i64
    }
    pub fn as_bool(&self) -> bool {
        match self {
            Json::Bool(b) => *b,
            Json::Num(n) => *n != 0.0,
            _ => false,
        }
    }
    pub fn as_arr(&self) -> &[Json] {
        match self {
            Json::Arr(a) => a,
            _ => &[],
        }
    }
}

struct JsonParser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self { b: text.as_bytes(), i: 0 }
    }
    fn skip_ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn parse(&mut self) -> Result<Json, String> {
        self.skip_ws();
        let v = self.value()?;
        self.skip_ws();
        if self.i != self.b.len() {
            return Err(format!("unexpected trailing data at byte {}", self.i));
        }
        Ok(v)
    }
    fn value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') => {
                self.literal("true")?;
                Ok(Json::Bool(true))
            }
            Some(b'f') => {
                self.literal("false")?;
                Ok(Json::Bool(false))
            }
            Some(b'n') => {
                self.literal("null")?;
                Ok(Json::Null)
            }
            Some(c) if c == b'-' || c.is_ascii_digit() => self.number(),
            Some(c) => Err(format!("unexpected byte '{}' at {}", c as char, self.i)),
            None => Err("unexpected end of JSON".into()),
        }
    }
    fn literal(&mut self, s: &str) -> Result<(), String> {
        if self.b[self.i..].starts_with(s.as_bytes()) {
            self.i += s.len();
            Ok(())
        } else {
            Err(format!("invalid literal at byte {}", self.i))
        }
    }
    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.i += 1;
            } else {
                break;
            }
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() {
                    self.i += 1;
                } else {
                    break;
                }
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.i += 1;
            }
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() {
                    self.i += 1;
                } else {
                    break;
                }
            }
        }
        let text = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| "invalid number".to_string())?;
        text.parse::<f64>().map(Json::Num).map_err(|_| format!("invalid number '{text}'"))
    }
    fn string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected string at byte {}", self.i));
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else { return Err("unterminated string".into()) };
            self.i += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let Some(e) = self.peek() else { return Err("unterminated escape".into()) };
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            if self.i + 4 > self.b.len() {
                                return Err("short unicode escape".into());
                            }
                            let hex = std::str::from_utf8(&self.b[self.i..self.i + 4]).map_err(|_| "bad unicode escape".to_string())?;
                            let cp = u32::from_str_radix(hex, 16).map_err(|_| "bad unicode escape".to_string())?;
                            self.i += 4;
                            let ch = char::from_u32(cp).unwrap_or('\u{FFFD}');
                            out.push(ch);
                        }
                        _ => return Err(format!("invalid escape at byte {}", self.i)),
                    }
                }
                _ => {
                    // Input is valid UTF-8, copy the byte; multi-byte sequences stay intact.
                    out.push(c as char);
                    if c >= 0x80 {
                        // Re-decode the full UTF-8 sequence rather than treating bytes as Latin-1.
                        out.pop();
                        let start = self.i - 1;
                        let len = if c & 0xe0 == 0xc0 { 2 } else if c & 0xf0 == 0xe0 { 3 } else { 4 };
                        if start + len > self.b.len() {
                            return Err("invalid UTF-8 in string".into());
                        }
                        let s = std::str::from_utf8(&self.b[start..start + len]).map_err(|_| "invalid UTF-8 in string".to_string())?;
                        out.push_str(s);
                        self.i = start + len;
                    }
                }
            }
        }
    }
    fn object(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(Json::Obj(items));
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' at byte {}", self.i));
            }
            self.i += 1;
            let val = self.value()?;
            items.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(items));
                }
                _ => return Err(format!("expected ',' or '}}' at byte {}", self.i)),
            }
        }
    }
    fn array(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            let val = self.value()?;
            items.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
            }
        }
    }
}

pub fn parse_json(text: &str) -> Result<Json, String> {
    JsonParser::new(text).parse()
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// Parsed raw profile
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct ProcessStats {
    pub wall_ns: u64,
    pub cpu_user_ns: u64,
    pub cpu_system_ns: u64,
    pub cpu_ns: u64,
    pub cpu_utilization: f64,
    pub peak_rss_bytes: u64,
    pub live_tracked_bytes: u64,
    pub live_tracked_usable_bytes: u64,
    pub thread_count: u64,
}

#[derive(Clone, Debug, Default)]
pub struct HwCounters {
    pub available: bool,
    pub reason: String,
    pub cycles: Option<u64>,
    pub instructions: Option<u64>,
    pub branches: Option<u64>,
    pub branch_misses: Option<u64>,
    pub cache_references: Option<u64>,
    pub cache_misses: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct FuncStat {
    pub name: String,
    pub calls: u64,
    pub self_ns: u64,
    pub total_ns: u64,
    pub max_self_ns: u64,
    pub self_pct: f64,
}

#[derive(Clone, Debug, Default)]
pub struct BranchStat {
    pub function: String,
    pub block: i64,
    pub taken: u64,
    pub not_taken: u64,
}

#[derive(Clone, Debug, Default)]
pub struct SizeBucket {
    pub bucket: String,
    pub upper_bytes: u64,
    pub count: u64,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryProfile {
    pub alloc_calls: u64,
    pub alloc_bytes: u64,
    pub realloc_calls: u64,
    pub realloc_moved: u64,
    pub free_calls: u64,
    pub untracked_frees: u64,
    pub live_bytes: u64,
    pub peak_live_bytes: u64,
    pub live_blocks: u64,
    pub alloc_rate_per_sec: f64,
    pub histogram: Vec<SizeBucket>,
    pub frag_measurable: bool,
    pub live_usable_bytes: u64,
    pub frag_bytes: u64,
    pub frag_ratio: f64,
    pub lifetime_freed: u64,
    pub lifetime_mean_ns: f64,
    pub lifetime_max_ns: u64,
    pub leak_blocks: u64,
    pub leak_bytes: u64,
    pub leak_samples: Vec<(u64, u64)>,
}

#[derive(Clone, Debug, Default)]
pub struct CopiesProfile {
    pub memcpy_calls: u64,
    pub memcpy_bytes: u64,
    pub upload_calls: u64,
    pub upload_bytes: u64,
    pub download_calls: u64,
    pub download_bytes: u64,
    pub total_calls: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ThreadStat {
    pub name: String,
    pub role: String,
    pub index: i64,
    pub function_ns: u64,
    pub top_calls: u64,
    pub utilization: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ThreadsProfile {
    pub worker_threads: u64,
    pub count: u64,
    pub list: Vec<ThreadStat>,
}

#[derive(Clone, Debug, Default)]
pub struct TasksProfile {
    pub spawned: u64,
    pub executed: u64,
    pub exec_ns: u64,
    pub join_calls: u64,
    pub join_wall_ns: u64,
    pub join_wait_ns: u64,
    pub join_sleeps: u64,
    pub idle_ns: u64,
    pub steals: u64,
}

#[derive(Clone, Debug, Default)]
pub struct GpuProfile {
    pub backend: String,
    pub available: bool,
    pub device: String,
    pub used: bool,
    pub kernel_launches: u64,
    pub kernel_events: u64,
    pub kernel_gpu_ns: u64,
    pub encode_ns: u64,
    pub buffer_working_set_bytes: u64,
    pub submit_calls: u64,
    pub submit_ns: u64,
    pub sync_calls: u64,
    pub sync_wall_ns: u64,
    pub sync_gpu_ns: u64,
    pub sync_delay_ns: u64,
    pub future_waits: u64,
    pub future_wait_wall_ns: u64,
    pub future_wait_gpu_ns: u64,
    pub dependency_waits: u64,
    pub dependency_wait_ns: u64,
    pub upload_calls: u64,
    pub upload_bytes: u64,
    pub upload_ns: u64,
    pub download_calls: u64,
    pub download_bytes: u64,
    pub download_ns: u64,
    pub alloc_calls: u64,
    pub alloc_bytes: u64,
    pub free_calls: u64,
    pub live_bytes: u64,
    pub peak_live_bytes: u64,
    pub kernel_utilization: Option<f64>,
    pub hw_util_available: bool,
    pub hw_util_reason: String,
    pub bandwidth_available: bool,
    pub bandwidth_reason: String,
    pub working_set_rate: Option<f64>,
    pub sched_cpu_jobs: u64,
    pub sched_gpu_jobs: u64,
    pub sched_hybrid_jobs: u64,
    pub sched_skipped_gpu: u64,
    pub sched_cpu_ns: u64,
    pub sched_gpu_ns: u64,
}

#[derive(Clone, Debug, Default)]
pub struct RawProfile {
    pub process: ProcessStats,
    pub hardware: HwCounters,
    pub functions: Vec<FuncStat>,
    pub branches: Vec<BranchStat>,
    pub memory: MemoryProfile,
    pub copies: CopiesProfile,
    pub threads: ThreadsProfile,
    pub tasks: TasksProfile,
    pub gpu: GpuProfile,
}

fn opt_u64(v: Option<&Json>) -> Option<u64> {
    match v {
        Some(Json::Num(_)) => Some(v.unwrap().as_u64()),
        _ => None,
    }
}

fn obj_u64(obj: Option<&Json>, key: &str) -> u64 {
    obj.and_then(|o| o.get(key)).map(|v| v.as_u64()).unwrap_or(0)
}

fn obj_f64(obj: Option<&Json>, key: &str) -> f64 {
    obj.and_then(|o| o.get(key)).and_then(|v| v.as_f64()).unwrap_or(0.0)
}

fn obj_bool(obj: Option<&Json>, key: &str) -> bool {
    obj.and_then(|o| o.get(key)).map(|v| v.as_bool()).unwrap_or(false)
}

fn obj_str(obj: Option<&Json>, key: &str) -> String {
    obj.and_then(|o| o.get(key)).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

pub fn parse_profile(text: &str) -> Result<RawProfile, String> {
    let root = parse_json(text)?;
    let schema = root.get("schema").and_then(|v| v.as_str()).unwrap_or("");
    if schema != "flux-profile-v1" {
        return Err(format!("unsupported profile schema '{}' (expected flux-profile-v1)", if schema.is_empty() { "<missing>" } else { schema }));
    }
    let funcs_json = root.get("functions").ok_or_else(|| "profile is missing the functions array".to_string())?;
    if !matches!(funcs_json, Json::Arr(_)) {
        return Err("profile functions field is not an array".into());
    }
    let mut p = RawProfile::default();
    let procj = root.get("process");
    p.process = ProcessStats {
        wall_ns: obj_u64(procj, "wall_ns"),
        cpu_user_ns: obj_u64(procj, "cpu_user_ns"),
        cpu_system_ns: obj_u64(procj, "cpu_system_ns"),
        cpu_ns: obj_u64(procj, "cpu_ns"),
        cpu_utilization: obj_f64(procj, "cpu_utilization"),
        peak_rss_bytes: obj_u64(procj, "peak_rss_bytes"),
        live_tracked_bytes: obj_u64(procj, "live_tracked_bytes"),
        live_tracked_usable_bytes: obj_u64(procj, "live_tracked_usable_bytes"),
        thread_count: obj_u64(procj, "thread_count"),
    };
    let hw = root.get("hardware_counters");
    p.hardware = HwCounters {
        available: obj_bool(hw, "available"),
        reason: obj_str(hw, "reason"),
        cycles: opt_u64(hw.and_then(|h| h.get("cycles"))),
        instructions: opt_u64(hw.and_then(|h| h.get("instructions"))),
        branches: opt_u64(hw.and_then(|h| h.get("branches"))),
        branch_misses: opt_u64(hw.and_then(|h| h.get("branch_misses"))),
        cache_references: opt_u64(hw.and_then(|h| h.get("cache_references"))),
        cache_misses: opt_u64(hw.and_then(|h| h.get("cache_misses"))),
    };
    for f in funcs_json.as_arr() {
        p.functions.push(FuncStat {
            name: obj_str(Some(f), "name"),
            calls: obj_u64(Some(f), "calls"),
            self_ns: obj_u64(Some(f), "self_ns"),
            total_ns: obj_u64(Some(f), "total_ns"),
            max_self_ns: obj_u64(Some(f), "max_self_ns"),
            self_pct: obj_f64(Some(f), "self_pct"),
        });
    }
    if let Some(brs) = root.get("branches") {
        for b in brs.as_arr() {
            p.branches.push(BranchStat {
                function: obj_str(Some(b), "function"),
                block: obj_i64_helper(Some(b), "block"),
                taken: obj_u64(Some(b), "taken"),
                not_taken: obj_u64(Some(b), "not_taken"),
            });
        }
    }
    let mem = root.get("memory");
    let mut mp = MemoryProfile {
        alloc_calls: obj_u64(mem, "alloc_calls"),
        alloc_bytes: obj_u64(mem, "alloc_bytes"),
        realloc_calls: obj_u64(mem, "realloc_calls"),
        realloc_moved: obj_u64(mem, "realloc_moved"),
        free_calls: obj_u64(mem, "free_calls"),
        untracked_frees: obj_u64(mem, "untracked_frees"),
        live_bytes: obj_u64(mem, "live_bytes"),
        peak_live_bytes: obj_u64(mem, "peak_live_bytes"),
        live_blocks: obj_u64(mem, "live_blocks"),
        alloc_rate_per_sec: obj_f64(mem, "alloc_rate_per_sec"),
        ..Default::default()
    };
    if let Some(h) = mem.and_then(|m| m.get("size_histogram")) {
        for b in h.as_arr() {
            mp.histogram.push(SizeBucket {
                bucket: obj_str(Some(b), "bucket"),
                upper_bytes: obj_u64(Some(b), "upper_bytes"),
                count: obj_u64(Some(b), "count"),
            });
        }
    }
    let frag = mem.and_then(|m| m.get("fragmentation"));
    mp.frag_measurable = obj_bool(frag, "measurable");
    mp.live_usable_bytes = obj_u64(frag, "live_usable_bytes");
    mp.frag_bytes = obj_u64(frag, "internal_fragmentation_bytes");
    mp.frag_ratio = obj_f64(frag, "internal_fragmentation_ratio");
    let life = mem.and_then(|m| m.get("lifetime"));
    mp.lifetime_freed = obj_u64(life, "freed_blocks");
    mp.lifetime_mean_ns = obj_f64(life, "mean_ns");
    mp.lifetime_max_ns = obj_u64(life, "max_ns");
    let leaks = mem.and_then(|m| m.get("leaks"));
    mp.leak_blocks = obj_u64(leaks, "blocks");
    mp.leak_bytes = obj_u64(leaks, "bytes");
    if let Some(arr) = leaks.and_then(|l| l.get("samples")) {
        for s in arr.as_arr() {
            mp.leak_samples.push((obj_u64(Some(s), "size_bytes"), obj_u64(Some(s), "age_ns")));
        }
    }
    p.memory = mp;
    let cp = root.get("copies");
    p.copies = CopiesProfile {
        memcpy_calls: obj_u64(cp, "memcpy_calls"),
        memcpy_bytes: obj_u64(cp, "memcpy_bytes"),
        upload_calls: obj_u64(cp, "upload_calls"),
        upload_bytes: obj_u64(cp, "upload_bytes"),
        download_calls: obj_u64(cp, "download_calls"),
        download_bytes: obj_u64(cp, "download_bytes"),
        total_calls: obj_u64(cp, "total_calls"),
        total_bytes: obj_u64(cp, "total_bytes"),
    };
    let th = root.get("threads");
    p.threads.worker_threads = obj_u64(th, "worker_threads");
    p.threads.count = obj_u64(th, "count");
    if let Some(list) = th.and_then(|t| t.get("list")) {
        for t in list.as_arr() {
            p.threads.list.push(ThreadStat {
                name: obj_str(Some(t), "name"),
                role: obj_str(Some(t), "role"),
                index: obj_i64_helper(Some(t), "index"),
                function_ns: obj_u64(Some(t), "function_ns"),
                top_calls: obj_u64(Some(t), "top_calls"),
                utilization: obj_f64(Some(t), "utilization"),
            });
        }
    }
    let tk = root.get("tasks");
    p.tasks = TasksProfile {
        spawned: obj_u64(tk, "spawned"),
        executed: obj_u64(tk, "executed"),
        exec_ns: obj_u64(tk, "exec_ns"),
        join_calls: obj_u64(tk, "join_calls"),
        join_wall_ns: obj_u64(tk, "join_wall_ns"),
        join_wait_ns: obj_u64(tk, "join_wait_ns"),
        join_sleeps: obj_u64(tk, "join_sleeps"),
        idle_ns: obj_u64(tk, "idle_ns"),
        steals: obj_u64(tk, "steals"),
    };
    let g = root.get("gpu");
    let hw_util = g.and_then(|g| g.get("hardware_utilization"));
    let bw = g.and_then(|g| g.get("memory_bandwidth"));
    let sched = g.and_then(|g| g.get("scheduler"));
    p.gpu = GpuProfile {
        backend: obj_str(g, "backend"),
        available: obj_bool(g, "available"),
        device: obj_str(g, "device"),
        used: obj_bool(g, "used"),
        kernel_launches: obj_u64(g, "kernel_launches"),
        kernel_events: obj_u64(g, "kernel_events"),
        kernel_gpu_ns: obj_u64(g, "kernel_gpu_ns"),
        encode_ns: obj_u64(g, "encode_ns"),
        buffer_working_set_bytes: obj_u64(g, "buffer_working_set_bytes"),
        submit_calls: obj_u64(g, "submit_calls"),
        submit_ns: obj_u64(g, "submit_ns"),
        sync_calls: obj_u64(g, "sync_calls"),
        sync_wall_ns: obj_u64(g, "sync_wall_ns"),
        sync_gpu_ns: obj_u64(g, "sync_gpu_ns"),
        sync_delay_ns: obj_u64(g, "sync_delay_ns"),
        future_waits: obj_u64(g, "future_waits"),
        future_wait_wall_ns: obj_u64(g, "future_wait_wall_ns"),
        future_wait_gpu_ns: obj_u64(g, "future_wait_gpu_ns"),
        dependency_waits: obj_u64(g, "dependency_waits"),
        dependency_wait_ns: obj_u64(g, "dependency_wait_ns"),
        upload_calls: obj_u64(g, "upload_calls"),
        upload_bytes: obj_u64(g, "upload_bytes"),
        upload_ns: obj_u64(g, "upload_ns"),
        download_calls: obj_u64(g, "download_calls"),
        download_bytes: obj_u64(g, "download_bytes"),
        download_ns: obj_u64(g, "download_ns"),
        alloc_calls: obj_u64(g, "alloc_calls"),
        alloc_bytes: obj_u64(g, "alloc_bytes"),
        free_calls: obj_u64(g, "free_calls"),
        live_bytes: obj_u64(g, "live_bytes"),
        peak_live_bytes: obj_u64(g, "peak_live_bytes"),
        kernel_utilization: g.and_then(|g| g.get("kernel_utilization")).and_then(|v| v.as_f64()),
        hw_util_available: obj_bool(hw_util, "available"),
        hw_util_reason: obj_str(hw_util, "reason"),
        bandwidth_available: obj_bool(bw, "available"),
        bandwidth_reason: obj_str(bw, "reason"),
        working_set_rate: bw.and_then(|b| b.get("working_set_bytes_per_sec")).and_then(|v| v.as_f64()),
        sched_cpu_jobs: obj_u64(sched, "cpu_jobs"),
        sched_gpu_jobs: obj_u64(sched, "gpu_jobs"),
        sched_hybrid_jobs: obj_u64(sched, "hybrid_jobs"),
        sched_skipped_gpu: obj_u64(sched, "skipped_gpu"),
        sched_cpu_ns: obj_u64(sched, "cpu_ns"),
        sched_gpu_ns: obj_u64(sched, "gpu_ns"),
    };
    Ok(p)
}

fn obj_i64_helper(obj: Option<&Json>, key: &str) -> i64 {
    obj.and_then(|o| o.get(key)).map(|v| v.as_i64()).unwrap_or(0)
}

pub fn load_profile(path: &Path) -> Result<RawProfile, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read profile {}: {e}", path.display()))?;
    parse_profile(&text).map_err(|e| format!("invalid profile {}: {e}", path.display()))
}

// ---------------------------------------------------------------------------
// Profile-guided optimisation data
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct PgoFunc {
    pub calls: u64,
    pub self_ns: u64,
    pub total_ns: u64,
}

#[derive(Clone, Debug, Default)]
pub struct PgoData {
    pub total_self_ns: u64,
    pub funcs: HashMap<String, PgoFunc>,
    pub branches: HashMap<(String, i64), (u64, u64)>,
    pub hot_functions: HashSet<String>,
    pub hot_base_functions: HashSet<String>,
    pub cold_functions: HashSet<String>,
    pub prefer_cpu_sched: bool,
    pub gpu_evidence: String,
}

fn canonical_fn_name(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("__flux_spec_")?;
    let pos = rest.find('_')?;
    let (digits, tail) = rest.split_at(pos);
    if !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && tail.len() > 1
    {
        Some(&tail[1..])
    } else {
        None
    }
}

impl PgoData {
    pub fn from_profile(p: &RawProfile) -> Self {
        let mut d = PgoData::default();
        let mut total = 0u64;
        for f in &p.functions {
            total = total.saturating_add(f.self_ns);
            d.funcs.insert(
                f.name.clone(),
                PgoFunc { calls: f.calls, self_ns: f.self_ns, total_ns: f.total_ns },
            );
        }
        d.total_self_ns = total;
        for b in &p.branches {
            let e = d.branches.entry((b.function.clone(), b.block)).or_insert((0, 0));
            e.0 = e.0.saturating_add(b.taken);
            e.1 = e.1.saturating_add(b.not_taken);
        }
        // A function is hot when it accounts for at least 5% of measured self
        // time, or is the single hottest function with real samples.
        let mut ranked: Vec<(&String, &PgoFunc)> = d.funcs.iter().collect();
        ranked.sort_by(|a, b| b.1.self_ns.cmp(&a.1.self_ns).then(a.0.cmp(b.0)));
        for (i, (name, f)) in ranked.iter().enumerate() {
            if f.self_ns == 0 || total == 0 {
                continue;
            }
            if f.self_ns.saturating_mul(20) >= total || (i == 0 && f.self_ns.saturating_mul(10) >= total) {
                if *name != "main" || f.self_ns.saturating_mul(4) >= total {
                    d.hot_functions.insert((*name).clone());
                    if let Some(base) = canonical_fn_name(name) {
                        d.hot_base_functions.insert(base.to_string());
                    }
                }
            }
        }
        if d.hot_functions.is_empty() {
            if let Some((name, _)) = ranked.first() {
                if *name != "main" {
                    d.hot_functions.insert((*name).clone());
                    if let Some(base) = canonical_fn_name(name) {
                        d.hot_base_functions.insert(base.to_string());
                    }
                }
            }
        }
        // Workload-aware CPU/GPU decision: GPU scheduling is unattractive when
        // real GPU timestamp work is smaller than submission/sync overhead.
        let overhead = p
            .gpu
            .encode_ns
            .saturating_add(p.gpu.submit_ns)
            .saturating_add(p.gpu.sync_delay_ns)
            .saturating_add(p.gpu.upload_ns)
            .saturating_add(p.gpu.download_ns);
        let sched_used = p.gpu.sched_cpu_jobs + p.gpu.sched_gpu_jobs + p.gpu.sched_hybrid_jobs > 0;
        if sched_used
            && p.gpu.used
            && p.gpu.kernel_gpu_ns > 0
            && overhead > p.gpu.kernel_gpu_ns
            && (p.gpu.sched_gpu_jobs + p.gpu.sched_hybrid_jobs > 0)
        {
            d.prefer_cpu_sched = true;
            d.gpu_evidence = format!(
                "kernel_gpu_ns={} overhead_ns={} gpu_jobs={} hybrid_jobs={}",
                p.gpu.kernel_gpu_ns,
                overhead,
                p.gpu.sched_gpu_jobs,
                p.gpu.sched_hybrid_jobs
            );
        }
        d
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let p = load_profile(path)?;
        if p.functions.is_empty() {
            return Err(format!("profile {} has no function records; re-run with --profile", path.display()));
        }
        Ok(Self::from_profile(&p))
    }

    /// LLVM branch_weights for a true/false conditional branch, clamped so the
    /// optimizer gets a meaningful ratio without overflowing i32 metadata.
    pub fn branch_weights(&self, func: &str, block: u32) -> Option<(u32, u32)> {
        let (taken, not_taken) = *self.branches.get(&(func.to_string(), block as i64))?;
        if taken == 0 && not_taken == 0 {
            return None;
        }
        let total = (taken + not_taken) as f64;
        let hi = 1_000_000.0f64;
        let t = ((taken as f64 / total) * hi).round().max(1.0) as u32;
        let f = (((not_taken as f64 / total) * hi).round().max(1.0)) as u32;
        Some((t, f))
    }

    pub fn is_hot(&self, name: &str) -> bool {
        self.hot_functions.contains(name) || self.hot_base_functions.contains(name)
    }

    pub fn is_cold(&self, name: &str) -> bool {
        if name == "main" {
            return false;
        }
        if self.cold_functions.contains(name) {
            return true;
        }
        // A function absent from the profile was never called in the training
        // workload; treat it as cold for code layout/inlining priority.
        self.funcs.len() > 0 && !self.funcs.contains_key(name) && !self.is_hot(name)
    }

    pub fn branch_hint_count(&self) -> u64 {
        self.branches.len() as u64
    }
}

// ---------------------------------------------------------------------------
// Automated analysis and evidence-backed recommendations
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Recommendation {
    pub id: String,
    pub category: String,
    pub severity: String,
    pub title: String,
    pub suggestion: String,
    pub evidence: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub recommendations: Vec<Recommendation>,
    pub branch_totals: Vec<(String, u64, u64)>,
    pub hot_loop_candidates: Vec<String>,
    pub prefer_cpu_sched: bool,
}

fn sanitize_id(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

fn fmt_bytes(n: u64) -> String {
    if n >= 1024 * 1024 * 1024 {
        format!("{:.2} GiB", n as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if n >= 1024 * 1024 {
        format!("{:.2} MiB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}

fn fmt_ns(ns: u64) -> String {
    if ns >= 1_000_000_000 {
        format!("{:.3} s", ns as f64 / 1e9)
    } else if ns >= 1_000_000 {
        format!("{:.2} ms", ns as f64 / 1e6)
    } else if ns >= 1000 {
        format!("{:.1} us", ns as f64 / 1e3)
    } else {
        format!("{ns} ns")
    }
}

pub fn analyze(p: &RawProfile) -> Analysis {
    let mut a = Analysis::default();
    let total_self: u64 = p.functions.iter().map(|f| f.self_ns).sum();
    let wall = p.process.wall_ns.max(1);

    // Slow functions: report the hottest measured self-time contributors.
    let mut funcs: Vec<&FuncStat> = p.functions.iter().collect();
    funcs.sort_by(|x, y| y.self_ns.cmp(&x.self_ns).then(x.name.cmp(&y.name)));
    let mut emitted_hot = 0usize;
    for f in &funcs {
        if f.self_ns == 0 || f.name.is_empty() {
            continue;
        }
        let pct = if total_self > 0 { 100.0 * f.self_ns as f64 / total_self as f64 } else { 0.0 };
        let top = emitted_hot == 0 || pct >= 20.0;
        if top && emitted_hot < 3 {
            emitted_hot += 1;
            a.recommendations.push(Recommendation {
                id: format!("slow-function-{}", sanitize_id(&f.name)),
                category: "cpu".into(),
                severity: if pct >= 40.0 { "high".into() } else { "medium".into() },
                title: format!("Hot function '{}' dominates CPU self time", f.name),
                suggestion: "Capture a profile with --profile-use and rebuild so the PGO pipeline hot-inlines, hoists hot-loop work and lays out this function first. Inspect its loop bounds, bounds checks and allocation sites.".into(),
                evidence: vec![
                    ("function".into(), f.name.clone()),
                    ("self_ns".into(), f.self_ns.to_string()),
                    ("self_pct".into(), format!("{pct:.1}")),
                    ("calls".into(), f.calls.to_string()),
                    ("max_self_ns".into(), f.max_self_ns.to_string()),
                ],
            });
        }
    }

    // Branch behaviour and hot-loop candidates from compiler branch probes.
    let mut bmap: HashMap<String, (u64, u64)> = HashMap::new();
    for b in &p.branches {
        let e = bmap.entry(b.function.clone()).or_insert((0, 0));
        e.0 += b.taken;
        e.1 += b.not_taken;
    }
    let mut branch_totals: Vec<(String, u64, u64)> = bmap.into_iter().map(|(k, (t, n))| (k, t, n)).collect();
    branch_totals.sort_by(|x, y| (y.1 + y.2).cmp(&(x.1 + x.2)).then(x.0.cmp(&y.0)));
    for (fn_name, taken, not_taken) in &branch_totals {
        let events = taken.saturating_add(*not_taken);
        if events < 100 {
            continue;
        }
        let Some(f) = p.functions.iter().find(|f| &f.name == fn_name) else { continue };
        let pct = if total_self > 0 { 100.0 * f.self_ns as f64 / total_self as f64 } else { 0.0 };
        if pct >= 10.0 || (events >= 10_000 && f.self_ns > 0) {
            a.hot_loop_candidates.push(fn_name.clone());
            let ratio = *taken as f64 / events as f64;
            a.recommendations.push(Recommendation {
                id: format!("hot-loop-{}", sanitize_id(fn_name)),
                category: "loops".into(),
                severity: "medium".into(),
                title: format!("Loop-heavy function '{}' is a hot-loop candidate", fn_name),
                suggestion: "The branch profile shows high control-flow activity in a hot function. Use PGO with --profile-use to attach branch weights, run LICM/bounds-check elimination on hot loops, and check for repeated work inside loop bodies.".into(),
                evidence: vec![
                    ("function".into(), fn_name.clone()),
                    ("branch_events".into(), events.to_string()),
                    ("taken_ratio".into(), format!("{ratio:.3}")),
                    ("self_ns".into(), f.self_ns.to_string()),
                    ("self_pct".into(), format!("{pct:.1}")),
                ],
            });
            if a.hot_loop_candidates.len() >= 2 {
                break;
            }
        }
    }

    // Allocation frequency, growth and size distribution.
    let m = &p.memory;
    let small_allocs: u64 = m.histogram.iter().filter(|b| b.upper_bytes > 0 && b.upper_bytes <= 256).map(|b| b.count).sum();
    if m.realloc_calls > 0 && (m.realloc_moved > 0 || m.realloc_calls * 4 >= m.alloc_calls.max(1)) {
        a.recommendations.push(Recommendation {
            id: "allocation-reallocation".into(),
            category: "allocation".into(),
            severity: if m.realloc_moved > 16 { "high".into() } else { "medium".into() },
            title: "Repeated buffer growth causes reallocations and copies".into(),
            suggestion: "Reserve the expected capacity before push loops (Vec::with_capacity / String reserve) or pre-size collections to eliminate growth reallocations.".into(),
            evidence: vec![
                ("alloc_calls".into(), m.alloc_calls.to_string()),
                ("realloc_calls".into(), m.realloc_calls.to_string()),
                ("realloc_moved".into(), m.realloc_moved.to_string()),
                ("alloc_bytes".into(), m.alloc_bytes.to_string()),
            ],
        });
    }
    if m.alloc_calls >= 256 && small_allocs * 2 >= m.alloc_calls {
        a.recommendations.push(Recommendation {
            id: "allocation-small-churn".into(),
            category: "allocation".into(),
            severity: "medium".into(),
            title: "High frequency of small allocations".into(),
            suggestion: "Group small objects into contiguous collections, reuse buffers across iterations, or reserve capacity up front. Small allocation churn also increases allocator metadata and fragmentation.".into(),
            evidence: vec![
                ("alloc_calls".into(), m.alloc_calls.to_string()),
                ("small_allocations_le_256b".into(), small_allocs.to_string()),
                ("alloc_bytes".into(), m.alloc_bytes.to_string()),
                ("peak_live_bytes".into(), m.peak_live_bytes.to_string()),
                ("alloc_rate_per_sec".into(), format!("{:.1}", m.alloc_rate_per_sec)),
            ],
        });
    }
    if m.leak_blocks > 0 {
        a.recommendations.push(Recommendation {
            id: "memory-leak".into(),
            category: "memory".into(),
            severity: "high".into(),
            title: "Memory leak detected at process exit".into(),
            suggestion: "Track the allocations listed in the leak samples and make sure every owned Vec/String/collection is released or moved out before scope exit.".into(),
            evidence: vec![
                ("leak_blocks".into(), m.leak_blocks.to_string()),
                ("leak_bytes".into(), m.leak_bytes.to_string()),
                ("sample_sizes".into(), m.leak_samples.iter().map(|(s, _)| s.to_string()).collect::<Vec<_>>().join(",")),
            ],
        });
    }
    if m.frag_measurable && m.frag_ratio >= 0.20 && m.frag_bytes >= 4096 {
        a.recommendations.push(Recommendation {
            id: "memory-fragmentation".into(),
            category: "memory".into(),
            severity: "low".into(),
            title: "Allocator usable size exceeds requested live bytes".into(),
            suggestion: "Reduce mixed-size allocation churn or batch similarly sized objects; the measured gap between requested and usable live bytes indicates internal fragmentation.".into(),
            evidence: vec![
                ("live_bytes".into(), m.live_bytes.to_string()),
                ("live_usable_bytes".into(), m.live_usable_bytes.to_string()),
                ("fragmentation_bytes".into(), m.frag_bytes.to_string()),
                ("fragmentation_ratio".into(), format!("{:.3}", m.frag_ratio)),
            ],
        });
    }

    // Unnecessary memory copies.
    let cp = &p.copies;
    if cp.memcpy_bytes >= 65536 && (cp.memcpy_calls >= 8 || cp.memcpy_bytes >= 1_048_576) {
        a.recommendations.push(Recommendation {
            id: "copy-volume".into(),
            category: "copies".into(),
            severity: if cp.memcpy_bytes >= 16 * 1024 * 1024 { "high".into() } else { "medium".into() },
            title: "Large volume of memory copies in hot compiler-generated paths".into(),
            suggestion: "Move or borrow large values instead of copying them, avoid cloning collections in loops, and check whether a memcpy is copying an aggregate that could stay in place.".into(),
            evidence: vec![
                ("memcpy_calls".into(), cp.memcpy_calls.to_string()),
                ("memcpy_bytes".into(), cp.memcpy_bytes.to_string()),
                ("simulated_copy_rate".into(), format!("{:.1} MiB/s", cp.memcpy_bytes as f64 / (wall as f64 / 1e9) / (1024.0 * 1024.0))),
            ],
        });
    }
    if cp.upload_bytes > 0 && cp.download_bytes > 0 && p.gpu.kernel_launches > 0 && cp.total_bytes > p.gpu.buffer_working_set_bytes {
        a.recommendations.push(Recommendation {
            id: "copy-gpu-roundtrip".into(),
            category: "gpu".into(),
            severity: "medium".into(),
            title: "CPU/GPU transfers exceed the GPU working set".into(),
            suggestion: "Keep buffers resident on the GPU across kernel launches and avoid downloading intermediate arrays for host-side work. Reuse uploads when inputs do not change.".into(),
            evidence: vec![
                ("upload_bytes".into(), cp.upload_bytes.to_string()),
                ("download_bytes".into(), cp.download_bytes.to_string()),
                ("upload_calls".into(), cp.upload_calls.to_string()),
                ("download_calls".into(), cp.download_calls.to_string()),
                ("buffer_working_set_bytes".into(), p.gpu.buffer_working_set_bytes.to_string()),
            ],
        });
    }

    // Threads, contention and parallel scaling.
    let th = &p.threads;
    let tk = &p.tasks;
    if th.worker_threads >= 2 && tk.spawned >= 8 {
        let busy_worker_ns: u64 = th.list.iter().filter(|t| t.role == "worker").map(|t| t.function_ns).sum();
        let avg_util = if !th.list.is_empty() {
            th.list.iter().filter(|t| t.role == "worker").map(|t| t.utilization).sum::<f64>() / th.worker_threads as f64
        } else {
            0.0
        };
        let poor = (tk.join_wait_ns > 0 && tk.join_wait_ns * 2 > tk.exec_ns.max(1))
            || (tk.join_calls >= 8 && tk.join_wait_ns * 4 > wall)
            || (busy_worker_ns > 0 && busy_worker_ns * 4 < wall * (th.worker_threads as u64 / 2).max(1));
        if poor || (tk.join_calls >= 32 && tk.spawned > tk.join_calls / 2) {
            a.recommendations.push(Recommendation {
                id: "parallel-scaling".into(),
                category: "threads".into(),
                severity: "medium".into(),
                title: "Parallel work shows scheduling or scaling overhead".into(),
                suggestion: "Spawn fewer, larger tasks (coarser chunks), reuse parallel loops instead of per-element task spawn/join, and avoid joining immediately after every spawn so workers can help execute queued work.".into(),
                evidence: vec![
                    ("worker_threads".into(), th.worker_threads.to_string()),
                    ("tasks_spawned".into(), tk.spawned.to_string()),
                    ("tasks_executed".into(), tk.executed.to_string()),
                    ("task_exec_ns".into(), tk.exec_ns.to_string()),
                    ("join_calls".into(), tk.join_calls.to_string()),
                    ("join_wait_ns".into(), tk.join_wait_ns.to_string()),
                    ("join_sleeps".into(), tk.join_sleeps.to_string()),
                    ("worker_idle_ns_sum_hint".into(), tk.idle_ns.to_string()),
                    ("avg_worker_function_utilization".into(), format!("{avg_util:.3}")),
                    ("steals".into(), tk.steals.to_string()),
                ],
            });
        }
    }

    // GPU scheduling, sync and submission overhead.
    let g = &p.gpu;
    if g.used {
        let gpu_overhead = g.encode_ns.saturating_add(g.submit_ns).saturating_add(g.sync_delay_ns);
        let sched_used = g.sched_cpu_jobs + g.sched_gpu_jobs + g.sched_hybrid_jobs > 0;
        if g.sync_calls > 0 && g.kernel_gpu_ns > 0 && g.sync_delay_ns * 2 > g.kernel_gpu_ns {
            a.recommendations.push(Recommendation {
                id: "gpu-sync-overhead".into(),
                category: "gpu".into(),
                severity: if g.sync_delay_ns > g.kernel_gpu_ns { "high".into() } else { "medium".into() },
                title: "GPU synchronization delay is significant relative to kernel time".into(),
                suggestion: "Batch independent kernels before syncing, use asynchronous submit/futures and wait only on the buffers that need host access. Avoid calling gpu.sync inside loops.".into(),
                evidence: vec![
                    ("sync_calls".into(), g.sync_calls.to_string()),
                    ("sync_wall_ns".into(), g.sync_wall_ns.to_string()),
                    ("sync_delay_ns".into(), g.sync_delay_ns.to_string()),
                    ("kernel_gpu_ns".into(), g.kernel_gpu_ns.to_string()),
                    ("dependency_waits".into(), g.dependency_waits.to_string()),
                    ("dependency_wait_ns".into(), g.dependency_wait_ns.to_string()),
                ],
            });
        }
        if g.kernel_launches >= 4 && g.encode_ns > g.kernel_gpu_ns / 2 && g.kernel_gpu_ns > 0 {
            a.recommendations.push(Recommendation {
                id: "gpu-submission-overhead".into(),
                category: "gpu".into(),
                severity: "medium".into(),
                title: "Kernel submission overhead is large for the number of launches".into(),
                suggestion: "Fuse adjacent kernels that consume the same buffers and batch launches into one command submission; many small launches spend more host time encoding than the GPU spends computing.".into(),
                evidence: vec![
                    ("kernel_launches".into(), g.kernel_launches.to_string()),
                    ("encode_ns".into(), g.encode_ns.to_string()),
                    ("submit_calls".into(), g.submit_calls.to_string()),
                    ("submit_ns".into(), g.submit_ns.to_string()),
                    ("kernel_gpu_ns".into(), g.kernel_gpu_ns.to_string()),
                ],
            });
        }
        if g.upload_ns + g.download_ns > 0 && (g.upload_bytes + g.download_bytes) >= 4096 {
            let transfer_ns = g.upload_ns + g.download_ns;
            if g.kernel_gpu_ns == 0 || transfer_ns * 2 > g.kernel_gpu_ns {
                a.recommendations.push(Recommendation {
                    id: "gpu-transfer-overhead".into(),
                    category: "gpu".into(),
                    severity: "medium".into(),
                    title: "CPU/GPU transfer time is a major part of GPU work".into(),
                    suggestion: "Reuse GPU buffers, keep data resident between kernels, and batch larger transfers rather than uploading/downloading slices per iteration.".into(),
                    evidence: vec![
                        ("upload_calls".into(), g.upload_calls.to_string()),
                        ("upload_bytes".into(), g.upload_bytes.to_string()),
                        ("upload_ns".into(), g.upload_ns.to_string()),
                        ("download_calls".into(), g.download_calls.to_string()),
                        ("download_bytes".into(), g.download_bytes.to_string()),
                        ("download_ns".into(), g.download_ns.to_string()),
                        ("kernel_gpu_ns".into(), g.kernel_gpu_ns.to_string()),
                    ],
                });
            }
        }
        if sched_used {
            // Evidence of CPU/GPU placement mistakes in scheduler-driven work.
            let gpu_jobs = g.sched_gpu_jobs + g.sched_hybrid_jobs;
            if gpu_jobs > 0 && g.kernel_gpu_ns > 0 && gpu_overhead > g.kernel_gpu_ns {
                a.prefer_cpu_sched = true;
                a.recommendations.push(Recommendation {
                    id: "scheduler-cpu-preference".into(),
                    category: "scheduler".into(),
                    severity: "medium".into(),
                    title: "GPU scheduling overhead exceeds measured GPU kernel time".into(),
                    suggestion: "Keep small scheduler workloads on CPU or increase workload size before GPU offload. Rebuilding with --profile-use records a CPU-preferred scheduler hint for auto mode.".into(),
                    evidence: vec![
                        ("sched_cpu_jobs".into(), g.sched_cpu_jobs.to_string()),
                        ("sched_gpu_jobs".into(), g.sched_gpu_jobs.to_string()),
                        ("sched_hybrid_jobs".into(), g.sched_hybrid_jobs.to_string()),
                        ("sched_skipped_gpu".into(), g.sched_skipped_gpu.to_string()),
                        ("sched_cpu_ns".into(), g.sched_cpu_ns.to_string()),
                        ("sched_gpu_ns".into(), g.sched_gpu_ns.to_string()),
                        ("gpu_overhead_ns".into(), gpu_overhead.to_string()),
                        ("kernel_gpu_ns".into(), g.kernel_gpu_ns.to_string()),
                    ],
                });
            } else if g.sched_cpu_jobs > 0 && g.sched_gpu_jobs == 0 && g.available && g.sched_skipped_gpu == 0 && g.device.len() > 0 {
                // Only flag this when CPU time is substantial; small helpers
                // are correctly kept on CPU by the scheduler's cost model.
                if g.sched_cpu_ns > wall / 2 {
                    a.recommendations.push(Recommendation {
                        id: "scheduler-gpu-underuse".into(),
                        category: "scheduler".into(),
                        severity: "low".into(),
                        title: "Scheduler work ran on CPU although a GPU is available".into(),
                        suggestion: "Check the autotuned scheduler mode and buffer reuse; for large data-parallel jobs measure explicit GPU or hybrid mode before choosing CPU-only.".into(),
                        evidence: vec![
                            ("sched_cpu_jobs".into(), g.sched_cpu_jobs.to_string()),
                            ("sched_gpu_jobs".into(), g.sched_gpu_jobs.to_string()),
                            ("sched_cpu_ns".into(), g.sched_cpu_ns.to_string()),
                            ("device".into(), g.device.clone()),
                        ],
                    });
                }
            }
        }
        if g.dependency_waits > 0 && g.dependency_wait_ns * 4 > wall {
            a.recommendations.push(Recommendation {
                id: "gpu-dependency-waits".into(),
                category: "gpu".into(),
                severity: "low".into(),
                title: "Host operations wait on dependent GPU buffer work".into(),
                suggestion: "Reorder operations so host reads/writes target buffers not used by in-flight kernels, or double-buffer and submit futures explicitly.".into(),
                evidence: vec![
                    ("dependency_waits".into(), g.dependency_waits.to_string()),
                    ("dependency_wait_ns".into(), g.dependency_wait_ns.to_string()),
                    ("future_waits".into(), g.future_waits.to_string()),
                    ("future_wait_wall_ns".into(), g.future_wait_wall_ns.to_string()),
                ],
            });
        }
    }

    // Hardware counters are used only when the OS actually provided them.
    if p.hardware.available {
        if let (Some(misses), Some(refs)) = (p.hardware.cache_misses, p.hardware.cache_references) {
            if refs > 0 && misses as f64 / refs as f64 >= 0.20 && misses >= 1000 {
                a.recommendations.push(Recommendation {
                    id: "cache-miss-rate".into(),
                    category: "cpu".into(),
                    severity: "medium".into(),
                    title: "High hardware cache miss rate".into(),
                    suggestion: "Improve spatial locality: use contiguous arrays, tile loops, and avoid pointer-heavy linked structures in hot paths.".into(),
                    evidence: vec![
                        ("cache_references".into(), refs.to_string()),
                        ("cache_misses".into(), misses.to_string()),
                        ("miss_ratio".into(), format!("{:.3}", misses as f64 / refs as f64)),
                    ],
                });
            }
        }
        if let (Some(misses), Some(branches)) = (p.hardware.branch_misses, p.hardware.branches) {
            if branches > 0 && misses as f64 / branches as f64 >= 0.10 && misses >= 1000 {
                a.recommendations.push(Recommendation {
                    id: "branch-miss-rate".into(),
                    category: "cpu".into(),
                    severity: "medium".into(),
                    title: "High hardware branch misprediction rate".into(),
                    suggestion: "Use PGO branch weights (--profile-use), sort data before branchy loops, or replace unpredictable branches with predicated/branchless arithmetic.".into(),
                    evidence: vec![
                        ("branches".into(), branches.to_string()),
                        ("branch_misses".into(), misses.to_string()),
                        ("mispredict_ratio".into(), format!("{:.3}", misses as f64 / branches as f64)),
                    ],
                });
            }
        }
    }
    a
}

// ---------------------------------------------------------------------------
// Before / after comparison
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct MetricDelta {
    pub name: String,
    pub before: u64,
    pub after: u64,
    pub delta: i64,
    pub delta_pct: Option<f64>,
    pub lower_is_better: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub metrics: Vec<MetricDelta>,
    pub before_wall_ns: u64,
    pub after_wall_ns: u64,
}

fn metric(name: &str, before: u64, after: u64, lower_is_better: bool) -> MetricDelta {
    let delta = after as i128 - before as i128;
    MetricDelta {
        name: name.into(),
        before,
        after,
        delta: delta.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
        delta_pct: if before > 0 { Some(100.0 * (after as f64 - before as f64) / before as f64) } else { None },
        lower_is_better,
    }
}

pub fn compare_profiles(before: &RawProfile, after: &RawProfile) -> Comparison {
    let mut c = Comparison {
        before_wall_ns: before.process.wall_ns,
        after_wall_ns: after.process.wall_ns,
        metrics: Vec::new(),
    };
    c.metrics.push(metric("wall_ns", before.process.wall_ns, after.process.wall_ns, true));
    c.metrics.push(metric("cpu_ns", before.process.cpu_ns, after.process.cpu_ns, true));
    c.metrics.push(metric("peak_rss_bytes", before.process.peak_rss_bytes, after.process.peak_rss_bytes, true));
    c.metrics.push(metric("alloc_calls", before.memory.alloc_calls, after.memory.alloc_calls, true));
    c.metrics.push(metric("alloc_bytes", before.memory.alloc_bytes, after.memory.alloc_bytes, true));
    c.metrics.push(metric("peak_live_bytes", before.memory.peak_live_bytes, after.memory.peak_live_bytes, true));
    c.metrics.push(metric("copy_bytes", before.copies.total_bytes, after.copies.total_bytes, true));
    c.metrics.push(metric("task_join_wait_ns", before.tasks.join_wait_ns, after.tasks.join_wait_ns, true));
    c.metrics.push(metric("gpu_kernel_gpu_ns", before.gpu.kernel_gpu_ns, after.gpu.kernel_gpu_ns, false));
    c
}

// ---------------------------------------------------------------------------
// Text and JSON reports
// ---------------------------------------------------------------------------

fn push_rec_text(out: &mut String, r: &Recommendation) {
    let _ = writeln!(out, "  [{}] {} ({})", r.severity, r.title, r.category);
    let ev = r.evidence.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
    let _ = writeln!(out, "    evidence: {ev}");
    let _ = writeln!(out, "    recommendation: {}", r.suggestion);
}

pub fn format_text_report(p: &RawProfile, a: &Analysis, cmp: Option<&Comparison>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "FLUX performance report (flux-profile-v1)");
    let _ = writeln!(
        out,
        "Process: wall {} | CPU {} ({:.2}x utilization) | peak RSS {} | threads {}",
        fmt_ns(p.process.wall_ns),
        fmt_ns(p.process.cpu_ns),
        p.process.cpu_utilization,
        fmt_bytes(p.process.peak_rss_bytes),
        p.process.thread_count
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "CPU function report (top self time):");
    let _ = writeln!(out, "  {:>6} {:>10} {:>10} {:>10} {:>10}  name", "self%", "self", "total", "calls", "max_self");
    for f in p.functions.iter().take(12) {
        let _ = writeln!(
            out,
            "  {:>6.1} {:>10} {:>10} {:>10} {:>10}  {}",
            f.self_pct,
            fmt_ns(f.self_ns),
            fmt_ns(f.total_ns),
            f.calls,
            fmt_ns(f.max_self_ns),
            f.name
        );
    }
    if p.functions.is_empty() {
        let _ = writeln!(out, "  (no instrumented functions executed)");
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "Branch behaviour (compiler probes):");
    if a.branch_totals.is_empty() {
        let _ = writeln!(out, "  (no conditional branches recorded)");
    } else {
        for (name, taken, not_taken) in a.branch_totals.iter().take(6) {
            let total = taken + not_taken;
            let _ = writeln!(
                out,
                "  {}: {} evaluations, true {:.1}%, false {:.1}%",
                name,
                total,
                100.0 * *taken as f64 / total.max(1) as f64,
                100.0 * *not_taken as f64 / total.max(1) as f64
            );
        }
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "Hardware counters (cache/branch/cycles):");
    if p.hardware.available {
        let _ = writeln!(
            out,
            "  available: cycles={:?} instructions={:?} branches={:?} branch_misses={:?} cache_refs={:?} cache_misses={:?}",
            p.hardware.cycles,
            p.hardware.instructions,
            p.hardware.branches,
            p.hardware.branch_misses,
            p.hardware.cache_references,
            p.hardware.cache_misses
        );
    } else {
        let _ = writeln!(out, "  unavailable: {}", p.hardware.reason);
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "Threads and scheduling:");
    let _ = writeln!(
        out,
        "  threads {} (workers {}), tasks spawned {}, executed {}, exec {}, join calls {}, join wait {}, join sleeps {}, idle {}, steals {}",
        p.threads.count,
        p.threads.worker_threads,
        p.tasks.spawned,
        p.tasks.executed,
        fmt_ns(p.tasks.exec_ns),
        p.tasks.join_calls,
        fmt_ns(p.tasks.join_wait_ns),
        p.tasks.join_sleeps,
        fmt_ns(p.tasks.idle_ns),
        p.tasks.steals
    );
    for t in &p.threads.list {
        let _ = writeln!(
            out,
            "  {} [{}]: function {}, top calls {}, utilization {:.2}",
            t.name, t.role, fmt_ns(t.function_ns), t.top_calls, t.utilization
        );
    }
    let _ = writeln!(out);
    let m = &p.memory;
    let _ = writeln!(out, "Memory and allocation report:");
    let _ = writeln!(
        out,
        "  allocations {} ({}), reallocs {} (moved {}), frees {}, live {} / {} blocks, peak live {}, peak RSS {}",
        m.alloc_calls,
        fmt_bytes(m.alloc_bytes),
        m.realloc_calls,
        m.realloc_moved,
        m.free_calls,
        fmt_bytes(m.live_bytes),
        m.live_blocks,
        fmt_bytes(m.peak_live_bytes),
        fmt_bytes(p.process.peak_rss_bytes)
    );
    let _ = writeln!(
        out,
        "  allocation frequency {:.1}/s, lifetime mean {}, max {}, leaks {} blocks / {}",
        m.alloc_rate_per_sec,
        fmt_ns(m.lifetime_mean_ns as u64),
        fmt_ns(m.lifetime_max_ns),
        m.leak_blocks,
        fmt_bytes(m.leak_bytes)
    );
    let hist = m
        .histogram
        .iter()
        .filter(|b| b.count > 0)
        .map(|b| format!("{}={}", b.bucket, b.count))
        .collect::<Vec<_>>()
        .join(", ");
    if !hist.is_empty() {
        let _ = writeln!(out, "  size distribution: {hist}");
    }
    if m.frag_measurable {
        let _ = writeln!(
            out,
            "  allocator fragmentation: usable-live {} / requested-live {} (ratio {:.3})",
            fmt_bytes(m.live_usable_bytes),
            fmt_bytes(m.live_bytes),
            m.frag_ratio
        );
    } else {
        let _ = writeln!(out, "  allocator fragmentation: not measurable on this platform");
    }
    let cp = &p.copies;
    let _ = writeln!(
        out,
        "  copies: memcpy {} calls / {}, upload {} / {}, download {} / {}, total {} / {}",
        cp.memcpy_calls,
        fmt_bytes(cp.memcpy_bytes),
        cp.upload_calls,
        fmt_bytes(cp.upload_bytes),
        cp.download_calls,
        fmt_bytes(cp.download_bytes),
        cp.total_calls,
        fmt_bytes(cp.total_bytes)
    );
    let _ = writeln!(out);
    let g = &p.gpu;
    let _ = writeln!(out, "GPU profiling report:");
    if !g.used {
        let _ = writeln!(
            out,
            "  no GPU work profiled (backend {}, available {}); GPU hardware metrics are not reported",
            if g.backend.is_empty() { "none" } else { &g.backend },
            g.available
        );
    } else {
        let _ = writeln!(
            out,
            "  backend {} | available {} | device {}",
            g.backend,
            g.available,
            if g.device.is_empty() { "unknown" } else { &g.device }
        );
        let _ = writeln!(
            out,
            "  kernels {} (events {}), kernel GPU time {} ({}), encode {}, submit {} calls / {}",
            g.kernel_launches,
            g.kernel_events,
            fmt_ns(g.kernel_gpu_ns),
            g.kernel_utilization.map(|u| format!("{:.1}% of wall", u * 100.0)).unwrap_or_else(|| "utilization unavailable".into()),
            fmt_ns(g.encode_ns),
            g.submit_calls,
            fmt_ns(g.submit_ns)
        );
        let _ = writeln!(
            out,
            "  sync {} calls, wall {}, delay {}, dependencies {} waits / {}",
            g.sync_calls,
            fmt_ns(g.sync_wall_ns),
            fmt_ns(g.sync_delay_ns),
            g.dependency_waits,
            fmt_ns(g.dependency_wait_ns)
        );
        let _ = writeln!(
            out,
            "  transfers: upload {} calls / {} / {}, download {} calls / {} / {}",
            g.upload_calls,
            fmt_bytes(g.upload_bytes),
            fmt_ns(g.upload_ns),
            g.download_calls,
            fmt_bytes(g.download_bytes),
            fmt_ns(g.download_ns)
        );
        let _ = writeln!(
            out,
            "  GPU memory: allocs {} ({}), frees {}, live {}, peak {}",
            g.alloc_calls,
            fmt_bytes(g.alloc_bytes),
            g.free_calls,
            fmt_bytes(g.live_bytes),
            fmt_bytes(g.peak_live_bytes)
        );
        let _ = writeln!(
            out,
            "  scheduler jobs: cpu {}, gpu {}, hybrid {}, skipped_gpu {}; cpu time {}, gpu time {}",
            g.sched_cpu_jobs,
            g.sched_gpu_jobs,
            g.sched_hybrid_jobs,
            g.sched_skipped_gpu,
            fmt_ns(g.sched_cpu_ns),
            fmt_ns(g.sched_gpu_ns)
        );
        let _ = writeln!(
            out,
            "  hardware GPU utilization: {}",
            if g.hw_util_available { "available" } else { &g.hw_util_reason }
        );
        let _ = writeln!(
            out,
            "  GPU memory bandwidth: {}",
            if g.bandwidth_available {
                "available".to_string()
            } else {
                format!(
                    "{} (buffer working-set rate: {})",
                    g.bandwidth_reason,
                    g.working_set_rate.map(|r| format!("{:.1} MiB/s", r / (1024.0 * 1024.0))).unwrap_or_else(|| "n/a".into())
                )
            }
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "Optimization recommendations ({}):", a.recommendations.len());
    if a.recommendations.is_empty() {
        let _ = writeln!(out, "  none: no measurement crossed an analysis threshold");
    } else {
        for r in &a.recommendations {
            push_rec_text(&mut out, r);
        }
    }
    if let Some(c) = cmp {
        let _ = writeln!(out);
        let _ = writeln!(out, "Before/after comparison:");
        for d in &c.metrics {
            let pct = d.delta_pct.map(|v| format!(" ({:+.1}%)", v)).unwrap_or_default();
            let _ = writeln!(out, "  {:<20} {} -> {}{}", d.name, d.before, d.after, pct);
        }
    }
    out
}

pub fn analysis_json(p: &RawProfile, a: &Analysis, cmp: Option<&Comparison>) -> String {
    let mut s = String::new();
    s.push_str("{\n");
    s.push_str("  \"schema\": \"flux-analysis-v1\",\n");
    let _ = writeln!(s, "  \"summary\": {{\"wall_ns\": {}, \"cpu_ns\": {}, \"cpu_utilization\": {:.6}, \"peak_rss_bytes\": {}, \"threads\": {}, \"functions\": {}, \"alloc_calls\": {}, \"alloc_bytes\": {}, \"alloc_peak_live_bytes\": {}, \"leak_blocks\": {}, \"copy_bytes\": {}, \"gpu_used\": {}, \"gpu_backend\": {}, \"gpu_kernel_gpu_ns\": {}, \"gpu_kernel_utilization\": {}, \"hardware_counters_available\": {}}},",
        p.process.wall_ns,
        p.process.cpu_ns,
        p.process.cpu_utilization,
        p.process.peak_rss_bytes,
        p.threads.count,
        p.functions.len(),
        p.memory.alloc_calls,
        p.memory.alloc_bytes,
        p.memory.peak_live_bytes,
        p.memory.leak_blocks,
        p.copies.total_bytes,
        p.gpu.used,
        json_escape(&p.gpu.backend),
        p.gpu.kernel_gpu_ns,
        p.gpu.kernel_utilization.map(|v| format!("{:.6}", v)).unwrap_or_else(|| "null".into()),
        p.hardware.available
    );
    s.push_str("  \"functions\": [");
    for (i, f) in p.functions.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(s, "{{\"name\": {}, \"calls\": {}, \"self_ns\": {}, \"total_ns\": {}, \"self_pct\": {:.3}}}", json_escape(&f.name), f.calls, f.self_ns, f.total_ns, f.self_pct);
    }
    s.push_str("],\n");
    s.push_str("  \"recommendations\": [\n");
    for (i, r) in a.recommendations.iter().enumerate() {
        let ev: Vec<String> = r.evidence.iter().map(|(k, v)| format!("{}: {}", json_escape(k), json_escape(v))).collect();
        let _ = writeln!(s, "    {{\"id\": {}, \"category\": {}, \"severity\": {}, \"title\": {}, \"suggestion\": {}, \"evidence\": {{{}}}}}{}",
            json_escape(&r.id), json_escape(&r.category), json_escape(&r.severity), json_escape(&r.title), json_escape(&r.suggestion), ev.join(", "), if i + 1 < a.recommendations.len() { "," } else { "" });
    }
    s.push_str("  ]");
    if let Some(c) = cmp {
        s.push_str(",\n  \"comparison\": {\"metrics\": [");
        for (i, d) in c.metrics.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            let _ = write!(s, "{{\"name\": {}, \"before\": {}, \"after\": {}, \"delta\": {}, \"delta_pct\": {}, \"lower_is_better\": {}}}",
                json_escape(&d.name), d.before, d.after, d.delta, d.delta_pct.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "null".into()), d.lower_is_better);
        }
        s.push_str("]}");
    }
    s.push_str("\n}\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_minimal_profile_and_analyzes() {
        let text = r#"{"schema":"flux-profile-v1","process":{"wall_ns":1000000,"cpu_ns":1500000,"peak_rss_bytes":2048,"thread_count":2},"hardware_counters":{"available":false,"reason":"no pmc"},"functions":[{"name":"main","calls":1,"self_ns":900000,"total_ns":1000000,"self_pct":90.0}],"branches":[],"memory":{"alloc_calls":10,"alloc_bytes":1280,"peak_live_bytes":640,"live_bytes":0,"leaks":{"blocks":0}},"copies":{"total_bytes":0},"threads":{"worker_threads":0,"list":[]},"tasks":{},"gpu":{"backend":"none","used":false}}"#;
        let p = parse_profile(text).expect("profile parses");
        assert_eq!(p.functions.len(), 1);
        assert_eq!(p.process.wall_ns, 1_000_000);
        let a = analyze(&p);
        assert!(!a.recommendations.is_empty());
        assert!(a.recommendations[0].evidence.iter().any(|(k, _)| k == "self_ns"));
        let d = PgoData::from_profile(&p);
        assert!(d.hot_functions.is_empty() || d.hot_functions.contains("main"));
    }

    #[test]
    fn json_string_roundtrip() {
        let j = parse_json("{\"a\":\"x\\n\\\"y\\\"\",\"b\":[1,2,3],\"c\":null}").expect("json");
        assert_eq!(j.get("a").and_then(|v| v.as_str()), Some("x\n\"y\""));
        assert_eq!(j.get("b").map(|v| v.as_arr().len()), Some(3));
        assert_eq!(j.get("c"), Some(&Json::Null));
    }
}
