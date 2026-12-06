use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::{AlertConfig, MonitorConfig};

pub const MAX_HISTORY: usize = 90;
pub const MAX_INCIDENTS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckPoint {
    pub ts: u64,
    pub up: bool,
    pub latency_ms: u64,
    pub status_code: Option<u16>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Incident {
    pub ts: u64,
    pub monitor_id: String,
    pub monitor_name: String,
    pub event: String, // "DOWN" | "RECOVERED"
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorSnapshot {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub target: String,
    pub interval_secs: u64,
    pub current_up: Option<bool>,
    pub uptime_pct: f64,
    pub avg_ms: u64,
    pub p50_ms: u64,
    pub p95_ms: u64,
    pub last_message: String,
    pub history: Vec<CheckPoint>,
}

#[derive(Debug, Clone)]
pub struct MonitorState {
    pub cfg: MonitorConfig,
    pub history: VecDeque<CheckPoint>,
    pub last_up: Option<bool>,
}

impl MonitorState {
    pub fn new(cfg: MonitorConfig) -> Self {
        Self {
            cfg,
            history: VecDeque::with_capacity(MAX_HISTORY),
            last_up: None,
        }
    }

    pub fn push(&mut self, point: CheckPoint) -> Option<Incident> {
        let transition = match (self.last_up, point.up) {
            (Some(true), false) | (None, false) => Some("DOWN"),
            (Some(false), true) => Some("RECOVERED"),
            _ => None,
        };
        self.last_up = Some(point.up);

        if self.history.len() >= MAX_HISTORY {
            self.history.pop_front();
        }
        let detail = point.message.clone();
        let ts = point.ts;
        self.history.push_back(point);

        transition.map(|ev| Incident {
            ts,
            monitor_id: self.cfg.id.clone(),
            monitor_name: self.cfg.name.clone(),
            event: ev.to_string(),
            detail,
        })
    }

    pub fn snapshot(&self) -> MonitorSnapshot {
        let total = self.history.len();
        let up_count = self.history.iter().filter(|p| p.up).count();
        let uptime_pct = if total == 0 {
            100.0
        } else {
            ((up_count as f64) * 100.0 / (total as f64) * 100.0).round() / 100.0
        };

        let mut latencies: Vec<u64> = self
            .history
            .iter()
            .filter(|p| p.up)
            .map(|p| p.latency_ms)
            .collect();
        latencies.sort_unstable();

        let (avg_ms, p50_ms, p95_ms) = if latencies.is_empty() {
            (0, 0, 0)
        } else {
            let sum: u64 = latencies.iter().sum();
            let avg = sum / (latencies.len() as u64);
            let p50 = latencies[latencies.len() / 2];
            let p95_idx = ((latencies.len() as f64) * 0.95).ceil() as usize;
            let p95 = latencies[p95_idx.saturating_sub(1).min(latencies.len() - 1)];
            (avg, p50, p95)
        };

        let last_message = self
            .history
            .back()
            .map(|p| p.message.clone())
            .unwrap_or_else(|| "Pending first check".to_string());

        MonitorSnapshot {
            id: self.cfg.id.clone(),
            name: self.cfg.name.clone(),
            kind: self.cfg.kind.clone(),
            target: self.cfg.target.clone(),
            interval_secs: self.cfg.interval_secs,
            current_up: self.last_up,
            uptime_pct,
            avg_ms,
            p50_ms,
            p95_ms,
            last_message,
            history: self.history.iter().cloned().collect(),
        }
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn run_check(cfg: &MonitorConfig) -> CheckPoint {
    let ts = now_unix();
    let started = Instant::now();
    let timeout = Duration::from_secs(cfg.timeout_secs.max(1));

    if cfg.kind.eq_ignore_ascii_case("tcp") {
        let addr_res = cfg.target.to_socket_addrs().and_then(|mut iter| {
            iter.next().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "DNS resolved empty")
            })
        });
        match addr_res.and_then(|addr| TcpStream::connect_timeout(&addr, timeout)) {
            Ok(_) => CheckPoint {
                ts,
                up: true,
                latency_ms: started.elapsed().as_millis() as u64,
                status_code: None,
                message: "TCP connected".to_string(),
            },
            Err(e) => CheckPoint {
                ts,
                up: false,
                latency_ms: started.elapsed().as_millis() as u64,
                status_code: None,
                message: format!("TCP error: {e}"),
            },
        }
    } else {
        let agent = ureq::AgentBuilder::new().timeout(timeout).build();
        let res = agent
            .get(&cfg.target)
            .set("User-Agent", concat!("kuma-rs/", env!("CARGO_PKG_VERSION")))
            .call();

        let elapsed = started.elapsed().as_millis() as u64;
        match res {
            Ok(resp) => {
                let code = resp.status();
                let status_ok = match cfg.expect_status {
                    Some(exp) => code == exp,
                    None => (200..300).contains(&code),
                };
                if !status_ok {
                    return CheckPoint {
                        ts,
                        up: false,
                        latency_ms: elapsed,
                        status_code: Some(code),
                        message: format!("Unexpected HTTP {code}"),
                    };
                }
                if let Some(ref keyword) = cfg.expect_body {
                    match resp.into_string() {
                        Ok(body) if body.contains(keyword.as_str()) => CheckPoint {
                            ts,
                            up: true,
                            latency_ms: elapsed,
                            status_code: Some(code),
                            message: format!("HTTP {code} (keyword ok)"),
                        },
                        Ok(_) => CheckPoint {
                            ts,
                            up: false,
                            latency_ms: elapsed,
                            status_code: Some(code),
                            message: format!("HTTP {code} missing keyword `{keyword}`"),
                        },
                        Err(e) => CheckPoint {
                            ts,
                            up: false,
                            latency_ms: elapsed,
                            status_code: Some(code),
                            message: format!("Body read error: {e}"),
                        },
                    }
                } else {
                    CheckPoint {
                        ts,
                        up: true,
                        latency_ms: elapsed,
                        status_code: Some(code),
                        message: format!("HTTP {code} OK"),
                    }
                }
            }
            Err(ureq::Error::Status(code, _)) => {
                let up = cfg.expect_status == Some(code);
                CheckPoint {
                    ts,
                    up,
                    latency_ms: elapsed,
                    status_code: Some(code),
                    message: if up {
                        format!("HTTP {code} (expected)")
                    } else {
                        format!("HTTP {code}")
                    },
                }
            }
            Err(ureq::Error::Transport(e)) => CheckPoint {
                ts,
                up: false,
                latency_ms: elapsed,
                status_code: None,
                message: format!("Transport error: {e}"),
            },
        }
    }
}

pub fn send_alert(alert: &AlertConfig, incident: &Incident) {
    let text = format!(
        "[kuma-rs] {} is {} ({})",
        incident.monitor_name, incident.event, incident.detail
    );
    let payload = match alert.format.to_ascii_lowercase().as_str() {
        "discord" => json!({ "content": text }),
        "slack" => json!({ "text": text }),
        _ => json!({
            "source": "kuma-rs",
            "event": incident.event,
            "monitor_id": incident.monitor_id,
            "monitor_name": incident.monitor_name,
            "detail": incident.detail,
            "ts": incident.ts
        }),
    };
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .build();
    let _ = agent.post(&alert.webhook_url).send_json(payload);
}

pub fn append_history_jsonl(path: &Path, monitor_id: &str, point: &CheckPoint) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let line = json!({
            "monitor_id": monitor_id,
            "ts": point.ts,
            "up": point.up,
            "latency_ms": point.latency_ms,
            "status_code": point.status_code,
            "message": point.message
        });
        let _ = writeln!(file, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;
    use tiny_http::{Response, Server};

    #[test]
    fn verifies_http_keyword_failure_and_tcp_checks() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok(req) = server.recv() {
                    let _ = req.respond(Response::from_string("service healthy ok"));
                }
            }
        });

        let ok_cfg = MonitorConfig {
            id: "local-ok".to_string(),
            name: "Local OK".to_string(),
            kind: "http".to_string(),
            target: format!("http://{addr}/health"),
            interval_secs: 10,
            timeout_secs: 4,
            expect_status: Some(200),
            expect_body: Some("healthy".to_string()),
        };
        let p1 = run_check(&ok_cfg);
        assert!(p1.up);
        assert_eq!(p1.status_code, Some(200));

        let bad_kw_cfg = MonitorConfig {
            expect_body: Some("NONEXISTENT_STRING".to_string()),
            ..ok_cfg
        };
        let p2 = run_check(&bad_kw_cfg);
        assert!(!p2.up);
        handle.join().unwrap();

        // TCP check
        let tcp_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp_addr = tcp_listener.local_addr().unwrap();
        let tcp_cfg = MonitorConfig {
            id: "local-tcp".to_string(),
            name: "Local TCP".to_string(),
            kind: "tcp".to_string(),
            target: tcp_addr.to_string(),
            interval_secs: 10,
            timeout_secs: 4,
            expect_status: None,
            expect_body: None,
        };
        let p3 = run_check(&tcp_cfg);
        assert!(p3.up);
    }

    #[test]
    fn tracks_uptime_percentiles_and_incidents() {
        let cfg = MonitorConfig {
            id: "api".to_string(),
            name: "API".to_string(),
            kind: "http".to_string(),
            target: "http://127.0.0.1".to_string(),
            interval_secs: 30,
            timeout_secs: 5,
            expect_status: None,
            expect_body: None,
        };
        let mut st = MonitorState::new(cfg);
        assert!(st
            .push(CheckPoint {
                ts: 1,
                up: true,
                latency_ms: 20,
                status_code: Some(200),
                message: "OK".to_string()
            })
            .is_none());
        let down = st.push(CheckPoint {
            ts: 2,
            up: false,
            latency_ms: 500,
            status_code: Some(500),
            message: "HTTP 500".to_string(),
        });
        assert_eq!(down.unwrap().event, "DOWN");
        let rec = st.push(CheckPoint {
            ts: 3,
            up: true,
            latency_ms: 40,
            status_code: Some(200),
            message: "OK".to_string(),
        });
        assert_eq!(rec.unwrap().event, "RECOVERED");

        let snap = st.snapshot();
        assert_eq!(snap.p50_ms, 40);
        assert!((snap.uptime_pct - 66.67).abs() < 0.05);
    }
}
