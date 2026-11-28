use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::bytes::{ByteFormat, Fuji};
use crate::session::{RunResult, TraceLine};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub app: String,
    pub build: String,
    pub bundle: String,
    pub device: String,
    pub system: String,
    pub low_power: bool,
    pub thermal: String,
    pub path: String,
    pub platform: String,
}

impl DeviceInfo {
    pub fn current(platform: impl Into<String>, path: impl Into<String>) -> Self {
        let host = fs::read_to_string("/etc/hostname")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| std::env::consts::ARCH.to_string());
        Self {
            app: env!("CARGO_PKG_VERSION").to_string(),
            build: "v2".into(),
            bundle: "md.thomas.fujibridge".into(),
            device: host,
            system: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            low_power: false,
            thermal: "nominal".into(),
            path: path.into(),
            platform: platform.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpStat {
    pub op: String,
    pub count: usize,
    pub total_ms: f64,
    pub avg_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileStat {
    pub name: String,
    pub bytes: usize,
    pub state: String,
    pub total_ms: f64,
    pub transfer_ms: f64,
    pub overhead_ms: f64,
    pub mb_per_second: f64,
    pub chunks: usize,
    pub first_byte_avg_ms: f64,
    pub stalls: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchStat {
    pub window: String,
    pub ok: bool,
    pub bytes: usize,
    pub ms: f64,
    pub mbps: f64,
    pub first_byte_p50_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransferStat {
    pub windows: usize,
    pub bytes: usize,
    pub wire_mbps: f64,
    pub effective_mbps: f64,
    pub window_mbps_p10: f64,
    pub window_mbps_p50: f64,
    pub window_mbps_p90: f64,
    pub first_byte_p50_ms: f64,
    pub first_byte_p95_ms: f64,
    pub first_byte_max_ms: f64,
    pub gap_p50_ms: f64,
    pub gap_p95_ms: f64,
    pub gap_max_ms: f64,
    pub receives_per_window: f64,
    pub reconnects: usize,
    pub reconnect_ms: f64,
    pub failed_windows: usize,
    pub resent_bytes: usize,
    pub resumed_bytes: usize,
    pub timeline: Vec<f64>,
    pub bench: Vec<BenchStat>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: String,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub stamp: String,
    pub started: DateTime<Utc>,
    pub mode: String,
    pub host: String,
    pub environment: DeviceInfo,
    pub result: RunResult,
    pub duration_ms: f64,
    pub copied_bytes: usize,
    pub average_mbps: f64,
    pub phases: Vec<OpStat>,
    pub slowest: Vec<TraceLine>,
    pub files: Vec<FileStat>,
    pub transfer: Option<TransferStat>,
    pub findings: Vec<Finding>,
    pub lines: Vec<TraceLine>,
}

/// Thread-safe live recorder writing `<stamp>.jsonl` line-by-line so even a crash leaves the trace.
pub struct SessionLog {
    pub stamp: String,
    pub started: DateTime<Utc>,
    pub jsonl_path: Option<PathBuf>,
    pub origin: Instant,
    inner: Mutex<SessionLogInner>,
}

struct SessionLogInner {
    file: Option<File>,
    lines: Vec<TraceLine>,
    extra_seq: usize,
}

impl SessionLog {
    pub fn new(dir: Option<&Path>, label: &str) -> Self {
        let started = Utc::now();
        let stamp = format!("{}-{label}", started.format("%Y%m%d-%H%M%S"));
        let (jsonl_path, file) = if let Some(d) = dir {
            let _ = fs::create_dir_all(d);
            let p = d.join(format!("{stamp}.jsonl"));
            let f = OpenOptions::new().create(true).append(true).open(&p).ok();
            (Some(p), f)
        } else {
            (None, None)
        };
        Self {
            stamp,
            started,
            jsonl_path,
            origin: Instant::now(),
            inner: Mutex::new(SessionLogInner {
                file,
                lines: Vec::new(),
                extra_seq: 1_000_000,
            }),
        }
    }

    pub fn append(&self, line: TraceLine) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(f) = inner.file.as_mut()
            && let Ok(json) = serde_json::to_string(&line)
        {
            let _ = writeln!(f, "{json}");
        }
        inner.lines.push(line);
    }

    pub fn event(&self, title: &str, detail: &str, op: &str, level: &str) {
        let id = {
            let mut inner = self.inner.lock().unwrap();
            inner.extra_seq += 1;
            inner.extra_seq
        };
        let ms = self.origin.elapsed().as_secs_f64() * 1000.0;
        self.append(TraceLine {
            id,
            ms,
            dir: "APP".into(),
            title: title.into(),
            detail: detail.into(),
            hex: String::new(),
            level: level.into(),
            op: op.into(),
            took: None,
            bytes: 0,
            file: String::new(),
            first_byte: None,
            gap: None,
            receives: None,
        });
    }

    pub fn lines(&self) -> Vec<TraceLine> {
        self.inner.lock().unwrap().lines.clone()
    }

    pub fn close(&self) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(mut f) = inner.file.take() {
            let _ = f.flush();
        }
    }
}

pub struct Diagnostics;

impl Diagnostics {
    pub fn build(
        log: &SessionLog,
        mode: &str,
        host: &str,
        environment: DeviceInfo,
        result: RunResult,
    ) -> Report {
        let mut lines = log.lines();
        lines.sort_by(|a, b| a.ms.total_cmp(&b.ms));
        let duration_ms = lines.last().map(|l| l.ms).unwrap_or(0.0);

        let timed: Vec<&TraceLine> = lines
            .iter()
            .filter(|l| l.took.is_some() && l.dir != "OUT")
            .collect();
        let mut grouped: BTreeMap<&str, Vec<&TraceLine>> = BTreeMap::new();
        for line in &timed {
            if !line.op.is_empty() {
                grouped.entry(line.op.as_str()).or_default().push(line);
            }
        }

        let order = [
            "connect",
            "init",
            "settle",
            "open",
            "ok-wait",
            "ok-wait-total",
            "setup",
            "setup-total",
            "prep",
            "info",
            "partial",
            "save",
            "file",
            "reconnect",
            "reconnect-total",
            "done",
        ];
        let mut ops: Vec<&str> = order.to_vec();
        for k in grouped.keys() {
            if !ops.contains(k) {
                ops.push(*k);
            }
        }

        let mut phases = Vec::new();
        for op in ops {
            let Some(group) = grouped.get(op) else {
                continue;
            };
            if group.is_empty() {
                continue;
            }
            let mut vals: Vec<f64> = group.iter().filter_map(|l| l.took).collect();
            vals.sort_by(f64::total_cmp);
            let total: f64 = vals.iter().sum();
            let bytes: usize = group.iter().map(|l| l.bytes).sum();
            phases.push(OpStat {
                op: op.to_string(),
                count: vals.len(),
                total_ms: total,
                avg_ms: total / vals.len() as f64,
                p50_ms: percentile(&vals, 0.5),
                p95_ms: percentile(&vals, 0.95),
                max_ms: *vals.last().unwrap_or(&0.0),
                bytes,
            });
        }

        let mut exchanges: Vec<TraceLine> = timed
            .iter()
            .filter(|l| {
                !matches!(l.op.as_str(), "file" | "done" | "settle")
                    && !l.op.ends_with("-total")
            })
            .map(|l| (*l).clone())
            .collect();
        exchanges.sort_by(|a, b| b.took.unwrap_or(0.0).total_cmp(&a.took.unwrap_or(0.0)));
        exchanges.truncate(12);

        let mut files = Vec::new();
        for file in &result.files {
            let mine: Vec<&TraceLine> = lines.iter().filter(|l| l.file == file.name).collect();
            let partials: Vec<&TraceLine> = mine
                .iter()
                .copied()
                .filter(|l| l.op == "partial" && l.dir == "IN" && l.took.is_some())
                .collect();
            let transfer_ms: f64 = partials.iter().filter_map(|l| l.took).sum();
            let total_ms = mine
                .iter()
                .find(|l| l.op == "file" && l.took.is_some())
                .and_then(|l| l.took)
                .unwrap_or(0.0);
            let first_bytes: Vec<f64> = partials.iter().filter_map(|l| l.first_byte).collect();
            let stalls = mine.iter().filter(|l| l.title == "TCP stall").count();
            let partial_bytes: usize = partials.iter().map(|l| l.bytes).sum();
            files.push(FileStat {
                name: file.name.clone(),
                bytes: file.got,
                state: file.state.clone(),
                total_ms,
                transfer_ms,
                overhead_ms: (total_ms - transfer_ms).max(0.0),
                mb_per_second: if transfer_ms > 0.0 {
                    partial_bytes as f64 / 1_048_576.0 / (transfer_ms / 1000.0)
                } else {
                    0.0
                },
                chunks: partials.len(),
                first_byte_avg_ms: if first_bytes.is_empty() {
                    0.0
                } else {
                    first_bytes.iter().sum::<f64>() / first_bytes.len() as f64
                },
                stalls,
            });
        }

        let copied: Vec<&TraceLine> = lines
            .iter()
            .filter(|l| l.op == "partial" && l.dir != "OUT" && l.took.is_some())
            .collect();
        let copied_bytes: usize = copied.iter().map(|l| l.bytes).sum();
        let copied_ms: f64 = copied.iter().filter_map(|l| l.took).sum();
        let average_mbps = if copied_ms > 0.0 {
            copied_bytes as f64 / 1_048_576.0 / (copied_ms / 1000.0)
        } else {
            0.0
        };

        let transfer = Self::transfer_stat(&lines);
        let mut findings =
            Self::findings(&lines, &phases, &files, &result, duration_ms, average_mbps);
        findings.extend(Self::transfer_findings(transfer.as_ref()));

        Report {
            stamp: log.stamp.clone(),
            started: log.started,
            mode: mode.into(),
            host: host.into(),
            environment,
            result,
            duration_ms,
            copied_bytes,
            average_mbps,
            phases,
            slowest: exchanges,
            files,
            transfer,
            findings,
            lines,
        }
    }

    pub fn transfer_stat(lines: &[TraceLine]) -> Option<TransferStat> {
        let windows: Vec<&TraceLine> = lines
            .iter()
            .filter(|l| {
                matches!(l.op.as_str(), "partial" | "bench")
                    && l.dir == "IN"
                    && l.took.is_some()
                    && l.bytes > 0
            })
            .collect();
        let failed_windows = lines
            .iter()
            .filter(|l| matches!(l.op.as_str(), "partial" | "bench") && l.dir == "ERR")
            .count();
        let benches: Vec<&TraceLine> = lines
            .iter()
            .filter(|l| l.op == "bench-total" && l.took.is_some())
            .collect();
        if windows.is_empty() && failed_windows == 0 && benches.is_empty() {
            return None;
        }
        let bytes: usize = windows.iter().map(|l| l.bytes).sum();
        let inside: f64 = windows.iter().filter_map(|l| l.took).sum();
        let min_start = windows
            .iter()
            .map(|l| l.ms - l.took.unwrap_or(0.0))
            .reduce(f64::min);
        let max_end = windows.iter().map(|l| l.ms).reduce(f64::max).unwrap_or(0.0);
        let span = max_end - min_start.unwrap_or(0.0);

        let mut rates: Vec<f64> = windows
            .iter()
            .filter_map(|l| {
                let took = l.took?;
                if took > 0.0 {
                    Some(l.bytes as f64 / 1_048_576.0 / (took / 1000.0))
                } else {
                    None
                }
            })
            .collect();
        rates.sort_by(f64::total_cmp);

        let mut firsts: Vec<f64> = windows.iter().filter_map(|l| l.first_byte).collect();
        firsts.sort_by(f64::total_cmp);

        let mut gaps: Vec<f64> = windows.iter().filter_map(|l| l.gap).collect();
        gaps.sort_by(f64::total_cmp);

        let receives: Vec<usize> = windows.iter().filter_map(|l| l.receives).collect();

        let mut timeline = Vec::new();
        if let Some(origin) = min_start {
            let slice = 5000.0;
            let count = ((span.max(0.0) / slice) as usize) + 1;
            let mut buckets = vec![0usize; count];
            for l in &windows {
                let idx = (((l.ms - origin).max(0.0) / slice) as usize).min(count - 1);
                buckets[idx] += l.bytes;
            }
            timeline = buckets
                .into_iter()
                .map(|b| b as f64 / 1_048_576.0 / (slice / 1000.0))
                .collect();
        }

        let bench = benches
            .iter()
            .map(|total| {
                let name = total.title.replace("Window ", "");
                let mut mine: Vec<f64> = windows
                    .iter()
                    .filter(|l| l.op == "bench" && l.title == format!("Partial {name} windows"))
                    .filter_map(|l| l.first_byte)
                    .collect();
                mine.sort_by(f64::total_cmp);
                let ms = total.took.unwrap_or(0.0);
                BenchStat {
                    window: name,
                    ok: total.level != "fail",
                    bytes: total.bytes,
                    ms,
                    mbps: if ms > 0.0 {
                        total.bytes as f64 / 1_048_576.0 / (ms / 1000.0)
                    } else {
                        0.0
                    },
                    first_byte_p50_ms: percentile(&mine, 0.5),
                }
            })
            .collect();

        Some(TransferStat {
            windows: windows.len(),
            bytes,
            wire_mbps: if inside > 0.0 {
                bytes as f64 / 1_048_576.0 / (inside / 1000.0)
            } else {
                0.0
            },
            effective_mbps: if span > 0.0 {
                bytes as f64 / 1_048_576.0 / (span / 1000.0)
            } else {
                0.0
            },
            window_mbps_p10: percentile(&rates, 0.1),
            window_mbps_p50: percentile(&rates, 0.5),
            window_mbps_p90: percentile(&rates, 0.9),
            first_byte_p50_ms: percentile(&firsts, 0.5),
            first_byte_p95_ms: percentile(&firsts, 0.95),
            first_byte_max_ms: *firsts.last().unwrap_or(&0.0),
            gap_p50_ms: percentile(&gaps, 0.5),
            gap_p95_ms: percentile(&gaps, 0.95),
            gap_max_ms: *gaps.last().unwrap_or(&0.0),
            receives_per_window: if receives.is_empty() {
                0.0
            } else {
                receives.iter().sum::<usize>() as f64 / receives.len() as f64
            },
            reconnects: lines.iter().filter(|l| l.title == "TCP stall").count(),
            reconnect_ms: lines
                .iter()
                .filter(|l| l.op == "reconnect-total")
                .filter_map(|l| l.took)
                .sum(),
            failed_windows,
            resent_bytes: lines
                .iter()
                .filter(|l| l.op == "realign")
                .map(|l| l.bytes)
                .sum(),
            resumed_bytes: lines
                .iter()
                .filter(|l| l.op == "resume" && l.title.starts_with("Resuming"))
                .map(|l| l.bytes)
                .sum(),
            timeline,
            bench,
        })
    }

    pub fn transfer_findings(t: Option<&TransferStat>) -> Vec<Finding> {
        let Some(t) = t else { return Vec::new() };
        if t.windows == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        if t.gap_p95_ms > 500.0 {
            out.push(Finding {
                severity: "warn".into(),
                title: "The radio drops out mid-window".into(),
                detail: format!(
                    "1 window in 20 went quiet for {} or more after its first byte (worst {}). That is Wi-Fi, not the camera.",
                    Self::ms(t.gap_p95_ms),
                    Self::ms(t.gap_max_ms)
                ),
            });
        }
        if t.wire_mbps > 0.0 && t.effective_mbps < t.wire_mbps * 0.6 {
            let pct = (1.0 - t.effective_mbps / t.wire_mbps) * 100.0;
            out.push(Finding {
                severity: "warn".into(),
                title: format!("{pct:.0}% of the time is between windows"),
                detail: format!(
                    "Windows move {:.2} MB/s, the run as a whole {:.2} MB/s. Reconnects took {}.",
                    t.wire_mbps,
                    t.effective_mbps,
                    Self::ms(t.reconnect_ms)
                ),
            });
        }
        if let Some(best) = t
            .bench
            .iter()
            .filter(|b| b.ok)
            .max_by(|a, b| a.mbps.total_cmp(&b.mbps))
        {
            let summary = t
                .bench
                .iter()
                .map(|b| {
                    if b.ok {
                        format!("{} {:.2} MB/s", b.window, b.mbps)
                    } else {
                        format!("{} failed", b.window)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            out.push(Finding {
                severity: "info".into(),
                title: format!("Speed test: {} windows were fastest", best.window),
                detail: summary,
            });
        }
        out
    }

    pub fn findings(
        lines: &[TraceLine],
        phases: &[OpStat],
        files: &[FileStat],
        result: &RunResult,
        _duration: f64,
        average: f64,
    ) -> Vec<Finding> {
        let mut out = Vec::new();
        let phase = |op: &str| phases.iter().find(|p| p.op == op);

        if !result.ok {
            out.push(Finding {
                severity: "error".into(),
                title: format!("Run stopped: {}", result.reason),
                detail: result.summary.clone(),
            });
        }
        for line in lines.iter().filter(|l| l.title == "Timeout") {
            out.push(Finding {
                severity: "error".into(),
                title: format!("Socket timeout at {}", Self::ms(line.ms)),
                detail: line.detail.clone(),
            });
        }
        let stalls = lines.iter().filter(|l| l.title == "TCP stall").count();
        if stalls > 0 {
            let reconnect = phase("reconnect-total").map(|p| p.total_ms).unwrap_or(0.0);
            let lost: f64 = lines
                .iter()
                .filter(|l| l.op == "partial" && l.level == "fail")
                .filter_map(|l| l.took)
                .sum();
            out.push(Finding {
                severity: "warn".into(),
                title: format!(
                    "{stalls} stall{} and reconnect{}",
                    if stalls == 1 { "" } else { "s" },
                    if stalls == 1 { "" } else { "s" }
                ),
                detail: format!(
                    "{} lost inside failed reads, then {} to reconnect.",
                    Self::ms(lost),
                    Self::ms(reconnect)
                ),
            });
        }
        let init_fails = lines.iter().filter(|l| l.title == "Init Fail").count();
        if init_fails > 0 {
            out.push(Finding {
                severity: "info".into(),
                title: format!("Init Fail {init_fails}×"),
                detail: "The body rejected the first init. Fuji Bridge retried.".into(),
            });
        }
        if let Some(partial) = phase("partial")
            && average > 0.0
            && average < 1.0
        {
            out.push(Finding {
                severity: "warn".into(),
                title: format!("Slow transfer {average:.2} MB/s"),
                detail: format!(
                    "Partial reads average {} for up to 1 MB. Check 5 GHz on the camera.",
                    Self::ms(partial.avg_ms)
                ),
            });
        }
        let broken: Vec<&FileStat> = files.iter().filter(|f| f.state == "corrupt").collect();
        if !broken.is_empty() {
            out.push(Finding {
                severity: "error".into(),
                title: format!(
                    "{} incomplete file{} not kept",
                    broken.len(),
                    if broken.len() == 1 { "" } else { "s" }
                ),
                detail: broken
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            });
        }
        out
    }

    pub fn text(report: &Report) -> String {
        let mut out = Vec::new();
        let env = &report.environment;
        out.push(format!("FUJI BRIDGE DIAGNOSTICS {}", report.stamp));
        out.push(String::new());
        out.push(format!("App        {} ({}) {}", env.app, env.build, env.bundle));
        out.push(format!("Platform   {}", env.platform));
        out.push(format!("Device     {}, {}", env.device, env.system));
        out.push(format!("Network    {}", env.path));
        out.push(format!("Mode       {}, body {}:{}", report.mode, report.host, Fuji::PORT));
        out.push(format!("Started    {}", report.started.to_rfc3339()));
        out.push(format!(
            "Result     {} {}: {}",
            if report.result.ok { "OK" } else { "FAILED" },
            report.result.reason,
            report.result.summary
        ));
        out.push(format!("Duration   {}", Self::ms(report.duration_ms)));
        out.push(format!(
            "Copied     {} at {:.2} MB/s (inside partial reads)",
            ByteFormat::string(report.copied_bytes),
            report.average_mbps
        ));
        out.push(String::new());
        out.push("FINDINGS".into());
        if report.findings.is_empty() {
            out.push("  nothing stood out".into());
        } else {
            for f in &report.findings {
                out.push(format!("  [{}] {}", f.severity, f.title));
                out.push(format!("      {}", f.detail));
            }
        }
        out.push(String::new());
        out.push("PHASES                 n     total       avg       p50       p95       max      bytes".into());
        for p in &report.phases {
            let b = if p.bytes > 0 {
                ByteFormat::string(p.bytes)
            } else {
                String::new()
            };
            out.push(format!(
                "{:<18}{:>6}{:>10}{:>10}{:>10}{:>10}{:>10}{:>11}",
                p.op,
                p.count,
                Self::ms(p.total_ms),
                Self::ms(p.avg_ms),
                Self::ms(p.p50_ms),
                Self::ms(p.p95_ms),
                Self::ms(p.max_ms),
                b
            ));
        }
        out.push(String::new());
        out.push("FILES".into());
        for f in &report.files {
            out.push(format!(
                "  {} {} {}",
                f.name,
                f.state,
                ByteFormat::string(f.bytes)
            ));
            if f.chunks > 0 {
                out.push(format!(
                    "      {} total, {} moving bytes, {} overhead, {:.2} MB/s, {} chunks, first byte {} avg, {} stalls",
                    Self::ms(f.total_ms),
                    Self::ms(f.transfer_ms),
                    Self::ms(f.overhead_ms),
                    f.mb_per_second,
                    f.chunks,
                    Self::ms(f.first_byte_avg_ms),
                    f.stalls
                ));
            }
        }
        out.push(String::new());
        if let Some(t) = &report.transfer {
            out.push("TRANSFER".into());
            out.push(format!(
                "  {} windows, {}, wire {:.2} MB/s, effective {:.2} MB/s",
                t.windows,
                ByteFormat::string(t.bytes),
                t.wire_mbps,
                t.effective_mbps
            ));
            out.push(format!(
                "  reconnects      {}, {}; {} windows died; {} asked twice; {} resumed from disk",
                t.reconnects,
                Self::ms(t.reconnect_ms),
                t.failed_windows,
                ByteFormat::string(t.resent_bytes),
                ByteFormat::string(t.resumed_bytes)
            ));
            out.push(String::new());
        }
        out.push("TRACE (ms since start, took)".into());
        for line in &report.lines {
            let took = line
                .took
                .map(|v| format!(" ({})", Self::ms(v)))
                .unwrap_or_default();
            out.push(format!(
                "{:9.1} {:<4} [{}] {}{}  {}",
                line.ms, line.dir, line.op, line.title, took, line.detail
            ));
            if !line.hex.is_empty() {
                out.push(format!("           {}", line.hex));
            }
        }
        out.join("\n") + "\n"
    }

    pub fn save(dir: &Path, report: &Report) -> std::io::Result<(PathBuf, PathBuf)> {
        fs::create_dir_all(dir)?;
        let txt = dir.join(format!("{}.txt", report.stamp));
        let json = dir.join(format!("{}.json", report.stamp));
        fs::write(&txt, Self::text(report))?;
        fs::write(&json, serde_json::to_vec_pretty(report)?)?;
        Ok((txt, json))
    }

    pub fn ms(value: f64) -> String {
        if value >= 10_000.0 {
            format!("{:.1} s", value / 1000.0)
        } else if value >= 1000.0 {
            format!("{:.2} s", value / 1000.0)
        } else if value >= 10.0 {
            format!("{value:.0} ms")
        } else {
            format!("{value:.1} ms")
        }
    }
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f64) * q)
        .round()
        .clamp(0.0, (sorted.len() - 1) as f64) as usize;
    sorted[idx]
}
