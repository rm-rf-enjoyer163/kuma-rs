use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tiny_http::{Header, Response, Server};

use crate::checker::{
    append_history_jsonl, now_unix, run_check, send_alert, Incident, MonitorSnapshot, MonitorState,
    MAX_INCIDENTS,
};
use crate::config::AppConfig;

#[derive(Serialize)]
struct StatusPayload {
    title: String,
    version: &'static str,
    uptime_secs: u64,
    all_operational: bool,
    monitors_total: usize,
    monitors_up: usize,
    monitors: Vec<MonitorSnapshot>,
    incidents: Vec<Incident>,
}

struct DashboardState {
    title: String,
    started_at: u64,
    monitors: Vec<MonitorState>,
    incidents: VecDeque<Incident>,
}

fn render_badge_svg(label: &str, value: &str, up: bool) -> String {
    let label_w = (label.len() * 7 + 16).max(52);
    let val_w = (value.len() * 7 + 16).max(56);
    let total_w = label_w + val_w;
    let val_bg = if up { "#ffffff" } else { "#27272a" };
    let val_fg = if up { "#050506" } else { "#f4f4f5" };
    let lx = label_w / 2;
    let vx = label_w + val_w / 2;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{total_w}" height="22" role="img">
  <rect width="{total_w}" height="22" rx="4" fill="#09090b" stroke="#3f3f46" stroke-width="1"/>
  <rect x="{label_w}" width="{val_w}" height="22" rx="3" fill="{val_bg}"/>
  <g font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="11" font-weight="600" text-anchor="middle">
    <text x="{lx}" y="15" fill="#e4e4e7">{label}</text>
    <text x="{vx}" y="15" fill="{val_fg}">{value}</text>
  </g>
</svg>"##
    )
}

pub fn run_server(cfg: AppConfig, data_path: Option<PathBuf>) -> Result<(), String> {
    let boot = Instant::now();
    let bind_addr = format!("{}:{}", cfg.server.host, cfg.server.port);
    let server = Server::http(&bind_addr)
        .map_err(|e| format!("Failed to bind HTTP dashboard on {bind_addr}: {e}"))?;

    let shared = Arc::new(RwLock::new(DashboardState {
        title: cfg.server.title.clone(),
        started_at: now_unix(),
        monitors: cfg.monitors.iter().cloned().map(MonitorState::new).collect(),
        incidents: VecDeque::with_capacity(MAX_INCIDENTS),
    }));

    // Spawn independent check thread per monitor
    for (idx, mon_cfg) in cfg.monitors.iter().cloned().enumerate() {
        let st = Arc::clone(&shared);
        let alert_cfg = cfg.alerts.clone();
        let hist_path = data_path.clone();

        thread::spawn(move || {
            let interval = Duration::from_secs(mon_cfg.interval_secs.max(5));
            loop {
                let point = run_check(&mon_cfg);
                if let Some(ref p) = hist_path {
                    append_history_jsonl(p, &mon_cfg.id, &point);
                }
                let incident = if let Ok(mut guard) = st.write() {
                    let inc = guard.monitors[idx].push(point);
                    if let Some(ref i) = inc {
                        if guard.incidents.len() >= MAX_INCIDENTS {
                            guard.incidents.pop_back();
                        }
                        guard.incidents.push_front(i.clone());
                    }
                    inc
                } else {
                    None
                };
                if let (Some(ref alert), Some(ref inc)) = (&alert_cfg, &incident) {
                    send_alert(alert, inc);
                }
                thread::sleep(interval);
            }
        });
    }

    println!(
        "kuma-rs v{} ready in {:.2} ms — monitoring {} target(s)",
        env!("CARGO_PKG_VERSION"),
        boot.elapsed().as_secs_f64() * 1000.0,
        cfg.monitors.len()
    );
    println!("  Status Page:  http://{bind_addr}");
    println!("  JSON API:     http://{bind_addr}/api/status");
    println!("  SVG Badges:   http://{bind_addr}/api/monitors/<id>/badge.svg");

    for request in server.incoming_requests() {
        let url = request.url().split('?').next().unwrap_or("/");
        if url == "/" || url == "/status" {
            let mut resp = Response::from_string(DASHBOARD_HTML).with_status_code(200);
            if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
            {
                resp.add_header(h);
            }
            let _ = request.respond(resp);
        } else if url == "/health" {
            let mut resp = Response::from_string(r#"{"status":"ok"}"#).with_status_code(200);
            if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]) {
                resp.add_header(h);
            }
            let _ = request.respond(resp);
        } else if url == "/api/status" {
            let body = if let Ok(guard) = shared.read() {
                let snaps: Vec<MonitorSnapshot> =
                    guard.monitors.iter().map(MonitorState::snapshot).collect();
                let up = snaps
                    .iter()
                    .filter(|m| m.current_up.unwrap_or(true))
                    .count();
                let payload = StatusPayload {
                    title: guard.title.clone(),
                    version: env!("CARGO_PKG_VERSION"),
                    uptime_secs: now_unix().saturating_sub(guard.started_at),
                    all_operational: up == snaps.len(),
                    monitors_total: snaps.len(),
                    monitors_up: up,
                    monitors: snaps,
                    incidents: guard.incidents.iter().cloned().collect(),
                };
                serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string())
            } else {
                "{}".to_string()
            };
            let mut resp = Response::from_string(body).with_status_code(200);
            if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]) {
                resp.add_header(h);
            }
            if let Ok(h) = Header::from_bytes(&b"Access-Control-Allow-Origin"[..], &b"*"[..]) {
                resp.add_header(h);
            }
            let _ = request.respond(resp);
        } else if let Some(rest) = url
            .strip_prefix("/api/monitors/")
            .and_then(|s| s.strip_suffix("/badge.svg"))
        {
            let svg = if let Ok(guard) = shared.read() {
                if let Some(mon) = guard.monitors.iter().find(|m| m.cfg.id == rest) {
                    let snap = mon.snapshot();
                    let val = format!("{:.2}%", snap.uptime_pct);
                    render_badge_svg(&snap.id, &val, snap.current_up.unwrap_or(true))
                } else {
                    render_badge_svg(rest, "not found", false)
                }
            } else {
                render_badge_svg(rest, "error", false)
            };
            let mut resp = Response::from_string(svg).with_status_code(200);
            if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], &b"image/svg+xml"[..]) {
                resp.add_header(h);
            }
            let _ = request.respond(resp);
        } else {
            let _ = request.respond(Response::from_string("Not found").with_status_code(404));
        }
    }

    Ok(())
}

const DASHBOARD_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>kuma-rs — Status Page</title>
  <style>
    :root { --bg:#050506; --s1:#0d0d10; --s2:#151519; --bd:#242429; --txt:#f4f4f5; --mut:#a1a1aa; --dim:#71717a; }
    * { box-sizing:border-box; margin:0; padding:0; }
    body { background:var(--bg); color:var(--txt); font-family:-apple-system,BlinkMacSystemFont,"Inter",sans-serif; padding:36px 20px 64px; }
    .wrap { max-width:940px; margin:0 auto; }
    header { display:flex; justify-content:space-between; align-items:center; padding-bottom:22px; border-bottom:1px solid var(--bd); flex-wrap:wrap; gap:12px; }
    h1 { font-size:20px; font-weight:600; letter-spacing:-0.02em; }
    .pill { font-family:ui-monospace,Menlo,monospace; font-size:12px; padding:6px 12px; border-radius:999px; border:1px solid #3f3f46; }
    .banner { margin-top:22px; padding:18px 20px; border-radius:12px; border:1px solid var(--bd); background:var(--s1); display:flex; justify-content:space-between; align-items:center; }
    .banner.ok { border-color:#52525b; }
    .banner strong { font-size:16px; }
    .banner span { font-family:ui-monospace,Menlo,monospace; font-size:12px; color:var(--mut); }
    .list { margin-top:20px; display:flex; flex-direction:column; gap:14px; }
    .mon { background:var(--s1); border:1px solid var(--bd); border-radius:12px; padding:18px 20px; }
    .mon-top { display:flex; justify-content:space-between; align-items:center; gap:12px; flex-wrap:wrap; }
    .mon-name { font-weight:600; font-size:15px; }
    .mon-target { font-family:ui-monospace,Menlo,monospace; font-size:12px; color:var(--dim); margin-top:2px; }
    .badge { font-family:ui-monospace,Menlo,monospace; font-size:11px; font-weight:700; padding:3px 9px; border-radius:5px; }
    .badge.up { background:#fff; color:#050506; }
    .badge.down { background:#27272a; color:#f4f4f5; border:1px solid #71717a; }
    .bars { display:grid; grid-template-columns:repeat(90, 1fr); gap:2px; margin-top:14px; height:26px; align-items:end; }
    .bar { height:100%; border-radius:2px; background:#1c1c21; }
    .bar.up { background:#e4e4e7; }
    .bar.down { background:#52525b; height:45%; }
    .meta { margin-top:10px; display:flex; justify-content:space-between; font-family:ui-monospace,Menlo,monospace; font-size:11.5px; color:var(--mut); flex-wrap:wrap; gap:8px; }
    .inc { margin-top:24px; background:var(--s1); border:1px solid var(--bd); border-radius:12px; padding:16px 20px; }
    .inc h2 { font-size:13px; text-transform:uppercase; letter-spacing:0.08em; color:var(--dim); margin-bottom:10px; }
    .inc-row { padding:8px 0; border-bottom:1px solid #18181b; font-family:ui-monospace,Menlo,monospace; font-size:12px; display:flex; justify-content:space-between; gap:12px; }
    .inc-row:last-child { border-bottom:none; }
  </style>
</head>
<body>
  <div class="wrap">
    <header>
      <div><h1 id="title">kuma-rs</h1></div>
      <div class="pill" id="metaPill">Rust · &lt;5 MB RAM</div>
    </header>
    <div id="banner" class="banner ok">
      <strong id="bannerText">Loading monitor status...</strong>
      <span id="bannerSub">Auto-refresh 5s</span>
    </div>
    <div id="list" class="list"></div>
    <div class="inc">
      <h2>Recent Incidents</h2>
      <div id="incidents" style="color:#71717a;font-size:12.5px">No incidents recorded.</div>
    </div>
  </div>
  <script>
    async function poll() {
      const res = await fetch("/api/status");
      const data = await res.json();
      document.getElementById("title").textContent = data.title;
      document.getElementById("metaPill").textContent = `kuma-rs v${data.version} · ${data.monitors_up}/${data.monitors_total} UP`;
      document.getElementById("bannerText").textContent = data.all_operational
        ? "All Systems Operational"
        : `${data.monitors_total - data.monitors_up} Monitor(s) Degraded`;
      document.getElementById("bannerSub").textContent = `Daemon uptime ${data.uptime_secs}s · refresh 5s`;

      document.getElementById("list").innerHTML = data.monitors.map(m => {
        const pad = Math.max(0, 90 - m.history.length);
        const bars = Array(pad).fill('<div class="bar"></div>')
          .concat(m.history.map(h => `<div class="bar ${h.up ? "up" : "down"}" title="${h.message} (${h.latency_ms} ms)"></div>`))
          .join("");
        const stateBadge = m.current_up === false
          ? '<span class="badge down">DOWN</span>'
          : '<span class="badge up">OPERATIONAL</span>';
        return `<div class="mon">
          <div class="mon-top">
            <div><div class="mon-name">${m.name}</div><div class="mon-target">${m.kind.toUpperCase()} · ${m.target}</div></div>
            ${stateBadge}
          </div>
          <div class="bars">${bars}</div>
          <div class="meta">
            <span>Uptime: ${m.uptime_pct.toFixed(2)}%</span>
            <span>p50: ${m.p50_ms} ms · p95: ${m.p95_ms} ms · avg: ${m.avg_ms} ms</span>
            <span>${m.last_message}</span>
          </div>
        </div>`;
      }).join("");

      const incEl = document.getElementById("incidents");
      incEl.innerHTML = data.incidents.length
        ? data.incidents.map(i => `<div class="inc-row"><span><strong>${i.event}</strong> ${i.monitor_name} — ${i.detail}</span><span>${new Date(i.ts*1000).toISOString()}</span></div>`).join("")
        : '<div style="color:#71717a">No incidents recorded.</div>';
    }
    poll();
    setInterval(poll, 5000);
  </script>
</body>
</html>"#;
