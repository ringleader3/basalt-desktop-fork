//! A stand-in for the Basalt engine, for the end-to-end tests that run without a GPU: `basalt serve --config C
//! --api-key-file K --host H --port P`. It lists the models in the config, holds one at a time as the engine does (the
//! first at start; `POST /v1/load` or a request for another model swaps), and fails to load one whose file name has
//! "TooBig" in it. It answers chat completions by the markers in the last question: [model], [slow], [cut], [diff], [create], [edit], [run], [reads], [sweep], [task], [code], [mix], [fast], [think], [docs], [steady]; anything else gets a
//! short greeting. `GET /v1/fake/log` lists every chat request as `{id, started_ms, ended_ms, end}` where `end` is "done" or
//! "cancelled" (its client went away before the reply was whole), null while it runs. `POST /v1/answer_now` ends a running reply's thinking, by its `x-client-request-id`. A request without streaming that asks for a commit message gets one, and one that asks to compress a long conversation gets a short summary.
use std::convert::Infallible;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream;
use serde_json::{json, Value};

#[derive(Clone)]
struct Key(Option<String>);

/// A configured model: its alias (the id it is served as), its file name and its status row.
#[derive(Clone)]
struct Served {
    id: String,
    file: String,
    status: Value,
}

/// The configured models. When the first is not the stand-in "fake", they also get a real-looking frame (two cards, a
/// request history) for the screenshots.
static MODELS: std::sync::Mutex<Vec<Served>> = std::sync::Mutex::new(Vec::new());
/// One load at a time.
static LOADS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn known(id: &str) -> Option<Served> {
    MODELS.lock().unwrap().iter().find(|m| m.id == id).cloned()
}

fn set_status(id: &str, status: Value) {
    if let Some(m) = MODELS.lock().unwrap().iter_mut().find(|m| m.id == id) {
        m.status = status;
    }
}

/// Swap to `id`. The model before it is unloaded first, so a load that fails leaves none, as in the engine.
async fn swap(id: &str) -> Result<(), Box<Response>> {
    let _turn = LOADS.lock().await;
    let Some(model) = known(id) else {
        let body = json!({"error": {"message": "model not found"}});
        return Err(Box::new((StatusCode::NOT_FOUND, Json(body)).into_response()));
    };
    if model.status["value"] == "loaded" {
        return Ok(());
    }
    for m in MODELS.lock().unwrap().iter_mut().filter(|m| m.status["value"] == "loaded") {
        m.status = json!({"value": "unloaded"});
    }
    set_status(id, json!({"value": "loading"}));
    // long enough for a state frame, one a second, to show it
    tokio::time::sleep(Duration::from_millis(1200)).await;
    if model.file.contains("TooBig") {
        let why = "--max-context 65536 needs 3435 MiB, 3327 MiB available; lower --max-context or use --kv fp8";
        set_status(id, json!({"value": "failed", "error": why}));
        let body = json!({"error": {"message": format!("{id} did not load: {why}")}});
        return Err(Box::new((StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response()));
    }
    set_status(id, json!({"value": "loaded"}));
    Ok(())
}

async fn load(Json(b): Json<Value>) -> Response {
    match swap(b["model"].as_str().unwrap_or_default()).await {
        Ok(()) => Json(json!({"status": "loaded"})).into_response(),
        Err(e) => *e,
    }
}

/// The requests answered so far, newest first, as the engine's state frame lists them.
static REQUESTS: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());

/// Requests asked to answer now, by the id their client sent.
static ANSWER_NOW: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

async fn answer_now(Json(b): Json<Value>) -> Response {
    let id = b["request_id"].as_str().unwrap_or("").to_string();
    if id.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": {"code": "no_target"}}))).into_response();
    }
    ANSWER_NOW.lock().unwrap().push(id.clone());
    Json(json!({"object": "answer_now", "request_id": id, "state": "thinking"})).into_response()
}

/// Every chat request, in order: when it started and ended (ms since the first request) and how it ended.
static LOG: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());
static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// One chat request in the log. Dropped before `finish`, its client went away: the engine's cancel.
struct Tracked {
    at: usize,
    done: bool,
}

impl Tracked {
    fn new() -> Tracked {
        let ms = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
        let mut l = LOG.lock().unwrap();
        let id = l.len();
        l.push(json!({"id": id, "started_ms": ms, "ended_ms": null, "end": null}));
        Tracked { at: id, done: false }
    }

    /// The reply went out whole.
    fn finish(mut self) {
        self.done = true;
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        let ms = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
        let mut l = LOG.lock().unwrap();
        l[self.at]["ended_ms"] = json!(ms);
        l[self.at]["end"] = json!(if self.done { "done" } else { "cancelled" });
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
    if args.first().is_some_and(|a| a == "doctor") {
        // Report the binding the Manager asked about and leave the port for serve.
        let message = format!("port {} on {}", arg("--port"), arg("--host"));
        let check = json!({"id": "port", "status": "ok", "message": message});
        println!("{}", json!({"schema": 1, "ok": true, "checks": [check]}));
        return;
    }
    if args.iter().any(|a| a == "--gpu-plan") {
        // BASALT_FAKE_PLAN_MS: the plan takes this long, as the real one does while it opens a context on each card
        if let Some(ms) = std::env::var("BASALT_FAKE_PLAN_MS").ok().and_then(|v| v.parse().ok()) {
            std::thread::sleep(Duration::from_millis(ms));
        }
        // BASALT_FAKE_PLAN_OLD: an engine from before the plan's memory section (the app offers the update)
        if std::env::var_os("BASALT_FAKE_PLAN_OLD").is_some() {
            println!("{}", json!({"cards": [], "error": ""}));
            return;
        }
        println!(
            "{}",
            plan(
                &arg("--model"),
                &arg("--gpu"),
                &arg("--gpu-mode"),
                &arg("--kv"),
                &arg("--kv-pool"),
                arg("--max-context").parse().unwrap_or(8192),
                &arg("--plan-reclaim-mib")
            )
        );
        return;
    }
    // started without --api-key-file the engine takes any request, as the real one does
    let key = args
        .iter()
        .any(|a| a == "--api-key-file")
        .then(|| std::fs::read_to_string(arg("--api-key-file")).unwrap_or_default().trim().to_string());
    let cfg: Value =
        std::fs::read_to_string(arg("--config")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut models = cfg["models"].as_array().cloned().unwrap_or_default();
    if models.is_empty() {
        models.push(Value::Null);
    }
    let served = models.iter().enumerate().map(|(i, m)| Served {
        id: m["alias"].as_str().unwrap_or("fake").to_string(),
        file: m["model"].as_str().map_or("fake".into(), |p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string()),
        status: json!({"value": if i == 0 { "loaded" } else { "unloaded" }}),
    });
    *MODELS.lock().unwrap() = served.collect();
    let app = Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok", "images": false})) }))
        .route("/api/state/stream", get(state))
        .route(
            "/api/salty/config",
            get(|| async {
                Json(json!({"config": {"models": []}, "config_path": "fake.json", "command_line": ["serve"]}))
            }),
        )
        .route("/v1/chat/completions", post(chat))
        .route("/v1/load", post(load))
        .route("/v1/answer_now", post(answer_now))
        .route("/v1/fake/log", get(|| async { Json(Value::Array(LOG.lock().unwrap().clone())) }))
        .layer(middleware::from_fn_with_state(Key(key), guard))
        .with_state(());
    let l = tokio::net::TcpListener::bind(format!("{}:{}", arg("--host"), arg("--port"))).await.expect("bind");
    axum::serve(l, app).await.expect("serve");
}

/// The stand-in cards: what `nvidia-smi` on the PATH lists (the e2e boxes' stand-ins), else one RTX 5090. Each is its
/// name and its memory in bytes.
fn smi_cards() -> Vec<(String, u64)> {
    let out = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=index,name,compute_cap,memory.total,memory.used,driver_version",
            "--format=csv,noheader,nounits",
        ])
        .output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let cards: Vec<(String, u64)> = text
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            let mib: u64 = f.get(3)?.parse().ok()?;
            Some((f.get(1)?.replace("NVIDIA ", "").replace("GeForce ", ""), mib << 20))
        })
        .collect();
    if cards.is_empty() {
        vec![("RTX 5090".into(), 32_607 << 20)]
    } else {
        cards
    }
}

/// `--gpu-plan` with its memory section, as the engine prints it, for a stand-in Qwen4-35B-A3B on the stand-in cards: one
/// card holds the weights, KV and workspace, then experts; peer (up to 4 cards) deals the experts the main card leaves
/// out over the peers; split (up to 8) divides the 40 layers by the cards' free memory, each with its layers' weights, KV
/// and experts. A mode past its card count is refused in the engine's words. Every other stand-in engine running holds
/// 20 GiB of the first card, as the stand-in nvidia-smi lists it; `--plan-reclaim-mib` counts memory as free again.
fn plan(model: &str, gpu: &str, mode: &str, kv: &str, kv_pool: &str, context: u64, reclaim: &str) -> String {
    const GIB: u64 = 1 << 30;
    const LAYERS: u64 = 40;
    // the stand-in models: a dense 27B (no routed experts), a mixture of experts whose experts sit inside its weights (no
    // expert section), and the default Qwen4 above; a KV pool backs almost nothing at start and grows with the context
    // (BASALT_FAKE_KV_POOL makes any of them one); `--kv-pool full` holds the whole context from start
    let dense = model.contains("27B");
    let inside = model.contains("Qwen3.6");
    let pool = (inside || std::env::var_os("BASALT_FAKE_KV_POOL").is_some()) && kv_pool != "full";
    let (weights, work, reserve, slot, all) = match (dense, inside) {
        (true, _) => (16 * GIB, GIB, 544 << 20, 1_769_472u64, 0),
        (_, true) => (21 * GIB, 3 * GIB / 2, 544 << 20, 1_769_472u64, 0),
        _ => (3 * GIB, GIB, 544 << 20, 1_769_472u64, 10_240u64),
    };
    let per_token = |kv: &str| match kv {
        "int8" => 12_100u64,
        "nvfp4" => 6_400,
        _ => 24_200,
    };
    let kv = if kv.is_empty() { "fp16" } else { kv };
    let box_cards = smi_cards();
    let named = gpu.split(',').filter(|g| !g.trim().is_empty()).count().max(1);
    let picked: Vec<usize> =
        gpu.split(',').filter_map(|g| g.trim().parse().ok()).filter(|&g| g < box_cards.len()).collect();
    let picked = if picked.is_empty() { vec![0] } else { picked };
    let names = json!(picked
        .iter()
        .map(|&d| json!({"visible": d, "token": d.to_string(), "smi": d, "name": format!("NVIDIA GeForce {}", box_cards[d].0)}))
        .collect::<Vec<_>>());
    let head = json!({"arch": "qwen4exp", "kv": {"supported": ["fp16", "int8", "nvfp4"], "default": "fp16", "experimental": ["nvfp4"]},
        "max_context": 262144, "cards": names, "mode": if picked.len() > 1 { mode } else { "" }});
    // a mode with one card is refused, as the engine refuses it (an unset gpu is card 0)
    if named == 1 && !mode.is_empty() {
        let mut h = head;
        h["mode"] = json!("");
        let shown = if gpu.trim().is_empty() { "0" } else { gpu.trim() };
        h["error"] = json!(format!("gpu-mode {mode}: gpu names one card (gpu \"{shown}\"); a mode needs two or more"));
        return h.to_string();
    }
    // a model of one card runs no mode
    if model.contains("Gemma-4") && !mode.is_empty() {
        let mut h = head;
        h["error"] = json!(format!("gpu-mode {mode}: Gemma-4 does not run it; it runs one card"));
        return h.to_string();
    }
    let most = if mode == "split" { 8 } else { 4 };
    if picked.len() > most {
        let mut h = head;
        let peers = if mode == "split" { String::new() } else { format!(" (the main card and {} peers)", most - 1) };
        h["error"] = json!(format!(
            "gpu-mode {mode}: Qwen4-35B-A3B takes at most {most} cards{peers}; gpu names {}",
            picked.len()
        ));
        return h.to_string();
    }
    let total = |d: usize| box_cards[d].1;
    // other running copies of this stand-in (a running engine), matched by binary so no real engine on the box counts
    let me = std::env::current_exe().ok();
    let others = std::fs::read_dir("/proc")
        .map(|d| {
            d.flatten()
                .filter(|e| e.file_name().to_string_lossy().parse::<u32>().is_ok_and(|p| p != std::process::id()))
                .filter(|e| std::fs::read_link(e.path().join("exe")).ok() == me)
                .count()
        })
        .unwrap_or(0) as u64;
    let held = |d: usize| if d == 0 { others * (20_480 << 20) } else { 0 };
    let reclaimed = |d: usize| {
        let asked: u64 = reclaim
            .split(',')
            .filter_map(|p| p.split_once(':'))
            .filter(|(c, _)| c.trim().parse() == Ok(d))
            .filter_map(|(_, m)| m.trim().parse::<u64>().ok())
            .sum();
        (asked << 20).min(held(d))
    };
    let free = |d: usize| total(d) - (512 << 20) - held(d) + reclaimed(d);
    let split = picked.len() > 1 && mode == "split";
    let card = |i: usize, d: usize, role: &str, w: u64, k: u64, ws: u64, n: u64| {
        // a pool backs a tenth of a GiB at start; its growth takes the experts' last slots
        let now = if pool { k.min(GIB / 10) } else { k };
        let give = (k - now).div_ceil(slot).min(n);
        json!({"device": i, "visible": d, "role": role, "free": free(d), "total": total(d), "reclaimed": reclaimed(d), "reserve": reserve, "weights": w,
            "kv": {"bytes": now, "per_token": if k > 0 { k / context.max(1) } else { 0 }, "full": k}, "workspace": ws, "runtime": 0,
            "vision": 0, "experts": {"count": n, "full": n - give, "bytes": n * slot, "share": n as f64 / all.max(1) as f64}, "used": w + now + ws + n * slot})
    };
    let mut left = all;
    let mut cards = Vec::new();
    let mut short = false;
    if split {
        // the layers by the cards' free memory, the last card taking what rounding leaves
        let sum: u64 = picked.iter().map(|&d| free(d)).sum();
        let mut first = 0u64;
        for (i, &d) in picked.iter().enumerate() {
            let n = if i + 1 == picked.len() { LAYERS - first } else { (LAYERS * free(d) / sum).max(1) };
            let (w, k, ws) =
                (weights * n / LAYERS, per_token(kv) * context * n / LAYERS, if i == 0 { work } else { work / 4 });
            let room = free(d) as i64 - (w + k + ws + reserve) as i64;
            short |= room < 0;
            let x = (room.max(0) as u64 / slot).min(n * all / LAYERS).min(left);
            left -= x;
            cards.push(card(i, d, if i == 0 { "main" } else { "split" }, w, k, ws, x));
            first += n;
        }
    } else {
        // the main card's experts, then the rest dealt over the peers by their free memory
        let room = free(picked[0]) as i64 - (weights + per_token(kv) * context + work + reserve) as i64;
        short = room < 0;
        let x = (room.max(0) as u64 / slot).min(left);
        left -= x;
        cards.push(card(0, picked[0], "main", weights, per_token(kv) * context, work, x));
        let (rest, peers_free) = (left, picked[1..].iter().map(|&d| free(d)).sum::<u64>().max(1));
        for (i, &d) in picked.iter().enumerate().skip(1) {
            let x = ((free(d) - reserve) / slot).min(rest * free(d) / peers_free + 1).min(left);
            left -= x;
            cards.push(card(i, d, "peer", 0, 0, 0, x));
        }
    }
    let verdict = if short {
        "no"
    } else if left > 0 {
        "ram"
    } else {
        "fits"
    };
    // the KV the cards have room for past the weights: the main card's alone, or every card's with a split
    let spare_of = |full: bool| -> i64 {
        let cards: Vec<usize> = if split { picked.clone() } else { vec![picked[0]] };
        let room: i64 = cards.iter().map(|&d| free(d) as i64 - reserve as i64).sum::<i64>() - (weights + work) as i64;
        room - if full { (all * slot) as i64 } else { 0 }
    };
    let largest = |kv: &str, full: bool| (spare_of(full).max(0) as u64 / per_token(kv)).min(1_048_576) / 1024 * 1024;
    let lc: serde_json::Map<String, Value> = ["fp16", "int8", "nvfp4"]
        .iter()
        .map(|k| (k.to_string(), json!({"starts": largest(k, false), "fits": largest(k, true)})))
        .collect();
    let why = if verdict == "no" { "the KV cache and the weights do not fit on the main card" } else { "" };
    let mut h = head;
    h["error"] = json!("");
    h["memory"] = json!({"kv": kv, "context": context, "verdict": verdict, "why": why, "experts": {"total": all, "bytes": all * slot},
        "cards": cards, "host": {"experts": left, "expert_bytes": all * slot, "ple_mode": "direct", "ple": 0,
        "pinned": GIB, "total": all * slot + GIB, "available": 48 * GIB}, "largest_context": lc});
    h.to_string()
}

async fn guard(State(Key(k)): State<Key>, req: Request, next: Next) -> Response {
    let ok = k.as_ref().is_none_or(|k| {
        req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {k}"))
    });
    if ok {
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "bad key"}}))).into_response()
    }
}

fn frame() -> Value {
    let models = MODELS.lock().unwrap().clone();
    let shown = models.iter().find(|m| m.status["value"] == "loaded").unwrap_or(&models[0]);
    let mut rows: Vec<Value> = models
        .iter()
        .map(|m| {
            json!({"id": m.id, "status": m.status, "reasoning": {"supported_efforts": ["xhigh", "high", "low", "none"]},
            "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]}})
        })
        .collect();
    let dressed = models[0].id != "fake";
    if dressed {
        // models that take --kv: their formats, as the engine reports them on a checked row (the "fake" model takes none)
        for row in &mut rows {
            row["kv"] = json!({"supported": ["fp16", "int8", "nvfp4"], "default": "fp16", "experimental": ["nvfp4"]});
        }
    }
    let reqs: Vec<Value> = REQUESTS.lock().unwrap().iter().take(20).cloned().collect();
    let mut f = json!({"engine": {"model": shown.file, "version": "fake", "max_context": 8192}, "live": {"state": "idle", "slots": {"total": 1, "active": 0}, "tok_s": 0},
           "models": rows, "slots": [{"is_processing": false}], "requests": reqs});
    if dressed {
        let best = reqs.iter().filter_map(|r| r["decode_tok_s"].as_f64()).fold(0.0, f64::max);
        f["engine"]["max_context"] = json!(131072);
        f["best"] = json!({"decode": {"tok_s": best}});
        f["hardware_static"] =
            json!({"gpus": [{"name": "NVIDIA GeForce RTX 5090"}, {"name": "NVIDIA GeForce RTX 5060 Ti"}]});
        f["hardware"] = json!({"cpu": 7.0, "ram_used": 21474836480u64, "ram_total": 68719476736u64, "gpus": [
            {"index": 0, "name": "NVIDIA GeForce RTX 5090", "util": 4.0, "mem_used": 28991029248u64, "mem_total": 34359738368u64, "power": 92.0, "temp": 41.0},
            {"index": 1, "name": "NVIDIA GeForce RTX 5060 Ti", "util": 1.0, "mem_used": 9663676416u64, "mem_total": 17179869184u64, "power": 31.0, "temp": 36.0}]});
        f["engine"]["gpu_weight_bytes"] = json!(21474836480u64);
    }
    f
}

/// Note a request in the history, with speeds that vary the way a real card's do.
fn record(prompt: usize, out: usize) {
    let mut r = REQUESTS.lock().unwrap();
    let n = r.len() as f64;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let prompt = prompt.max(1) + 900 + (n as usize * 137) % 2400;
    let reused = if r.is_empty() { 0 } else { prompt * 7 / 10 };
    r.insert(0, json!({"time": now, "path": "/v1/chat/completions", "prompt_tokens": prompt, "reused": reused, "output_tokens": out.max(1) + 40,
        "decode_tok_s": 540.0 + 30.0 * (n * 1.7).sin(), "prompt_ms": (prompt - reused) as f64 / (9800.0 + 900.0 * (n * 0.9).cos()) * 1000.0,
        "drafts_offered": 400, "drafts_accepted": 300 + (n as u64 * 13) % 70}));
}

async fn state() -> Response {
    let s = stream::unfold(true, |first| async move {
        if !first {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        Some((Ok::<_, Infallible>(format!("data: {}\n\n", frame())), false))
    });
    ([(header::CONTENT_TYPE, "text/event-stream")], Body::from_stream(s)).into_response()
}

/// One streamed frame with this delta.
fn chunk(d: Value) -> String {
    format!("data: {}\n\n", json!({"choices": [{"delta": d}]}))
}

/// The frames of a round that calls tools: its note first (when it has one), then each call with its arguments in two
/// halves, then the end of the round.
fn call_frames(items: &mut Vec<(u64, Option<String>, bool)>, prompt: usize, note: &str, calls: &[(&str, String)]) {
    for w in note.split_inclusive(' ') {
        items.push((20, Some(chunk(json!({"content": w}))), false));
    }
    // ids differ from round to round, as a real engine's do
    let round = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    for (i, (name, args)) in calls.iter().enumerate() {
        let id = format!("call_{round}_{i}");
        items.push((10, Some(chunk(json!({"tool_calls": [{"index": i, "id": id, "type": "function", "function": {"name": name, "arguments": ""}}]}))), false));
        let mid = args.len() / 2;
        items.push((
            10,
            Some(chunk(json!({"tool_calls": [{"index": i, "function": {"arguments": &args[..mid]}}]}))),
            false,
        ));
        items.push((
            10,
            Some(chunk(json!({"tool_calls": [{"index": i, "function": {"arguments": &args[mid..]}}]}))),
            false,
        ));
    }
    items.push((0, Some(format!("data: {}\n\n", json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": prompt, "completion_tokens": 5}}))), false));
    items.push((0, Some("data: [DONE]\n\n".into()), false));
}

fn text_of(m: &Value) -> String {
    match &m["content"] {
        Value::String(s) => s.clone(),
        Value::Array(p) => p.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// What the model does this round: words to say, or calls to make (after a short note, when it has one).
enum Step {
    Say { words: Vec<String>, delay: u64, cut: bool, think: Vec<String> },
    Call(Vec<(&'static str, String)>),
    Note(&'static str, Vec<(&'static str, String)>),
}

fn decide(b: &Value) -> Step {
    let msgs = b["messages"].as_array().cloned().unwrap_or_default();
    let last = msgs.last().cloned().unwrap_or(Value::Null);
    let tools = b["tools"].as_array().map_or(0, Vec::len);
    let say = |t: &str| Step::Say {
        words: t.split_inclusive(' ').map(String::from).collect(),
        delay: 30,
        cut: false,
        think: vec![],
    };
    let system = msgs.first().map(text_of).unwrap_or_default();
    if system.starts_with("You help a coding assistant") {
        return if last["role"] == "tool" {
            say("The helper found greet.txt.")
        } else {
            Step::Call(vec![("search", json!({"query": "Hello"}).to_string())])
        };
    }
    // the question, not the picture message the agent adds after a view_image result
    let q = msgs
        .iter()
        .rev()
        .filter(|m| m["role"] == "user")
        .map(text_of)
        .find(|t| !t.starts_with("Image attached below"))
        .unwrap_or_default();
    // Salty looking over the config the editor sent: the same file back with a longer context on its first model
    if system.starts_with("You are Salty") && q.starts_with("Look over my config file") {
        let body = q.split_once("```\n").and_then(|(_, r)| r.rsplit_once("\n```")).map_or("", |(b, _)| b);
        let Ok(mut cfg) = serde_json::from_str::<Value>(body) else {
            return say("I could not read that file as JSON.");
        };
        if let Some(m) = cfg["models"].get_mut(0) {
            m["max-context"] = json!(65536);
        }
        let pretty = serde_json::to_string_pretty(&cfg).unwrap_or_default();
        return say(&format!(
            "It reads well. One change: give the first model a longer context.\n\n```json\n{pretty}\n```"
        ));
    }
    // Salty's checks: [state] answers with the live state his prompt carries, [config] with what live_state returns
    if system.starts_with("You are Salty") && q.contains("[state]") {
        let block = system.find("Live server state").map_or("no live state in the prompt", |i| &system[i..]);
        return say(&format!("From the live state:\n\n```\n{block}\n```"));
    }
    if tools > 0 && system.starts_with("You are Salty") && q.contains("[config]") {
        return if last["role"] == "tool" {
            say(&format!("From live_state:\n\n```\n{}\n```", text_of(&last)))
        } else {
            Step::Call(vec![("live_state", "{}".into())])
        };
    }
    if tools > 0 && q.contains("[code]") {
        // a small coding task in rounds: search, read, edit, run the tests, then answer
        let done = msgs.iter().rev().take_while(|m| m["role"] != "user").filter(|m| m["role"] == "tool").count();
        let test = "for t in loads_name loads_greeting greets; do echo \"test $t ... ok\"; sleep 0.3; done; echo 'test result: ok. 3 passed; 0 failed'";
        return match done {
            0 => Step::Call(vec![("search", json!({"query": "Hello"}).to_string())]),
            1 => Step::Call(vec![("read", json!({"path": "greet.txt"}).to_string())]),
            2 => Step::Call(vec![("edit", json!({"path": "greet.txt", "old": "Hello", "new": "Hi"}).to_string())]),
            3 => Step::Call(vec![("run", json!({"command": test}).to_string())]),
            _ => say("Done. greet.txt now says Hi, and the 3 tests pass."),
        };
    }
    if tools > 0 && q.contains("[mix]") {
        // a turn that mixes a thought, a tool, a note with another tool and an answer; its last thought (about 3 s) is
        // slow enough to watch
        let done = msgs.iter().rev().take_while(|m| m["role"] != "user").filter(|m| m["role"] == "tool").count();
        return match done {
            0 => Step::Call(vec![("read", json!({"path": "greet.txt"}).to_string())]),
            1 => Step::Note("greet.txt says Hello. Now the rest of the folder.", vec![("list", "{}".into())]),
            _ => Step::Say {
                words: "greet.txt says Hello world, and nothing else in the folder needs it."
                    .split_inclusive(' ')
                    .map(String::from)
                    .collect(),
                delay: 100,
                cut: false,
                think: (0..30).map(|i| format!("weighing{i} ")).collect(),
            },
        };
    }
    if tools > 0 && q.contains("[view]") {
        // looking at the image written earlier: the call, then a word on the picture that follows its result
        let shown = last["content"].as_array().is_some_and(|p| p.iter().any(|x| x["type"] == "image_url"));
        return if shown {
            say("I can see the image: an orange hexagon.")
        } else {
            Step::Call(vec![("view_image", json!({"path": "logo.svg"}).to_string())])
        };
    }
    if tools > 0 && q.contains("[sweep]") {
        // one question that reads big.txt eight times, a round each; after a summary replaced its first rounds it
        // answers at once instead of starting over
        let done = msgs.iter().rev().take_while(|m| m["role"] != "user").filter(|m| m["role"] == "tool").count();
        return if done >= 8 || msgs.iter().any(|m| text_of(m).contains("replaced by this summary")) {
            say("Swept big.txt, and the summary kept me from reading it again.")
        } else {
            Step::Call(vec![("read", json!({"path": "big.txt"}).to_string())])
        };
    }
    if last["role"] == "tool" {
        return say("All done.");
    }
    if tools > 0 && q.contains("[img]") {
        // an image written as a new file: a one-line SVG
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="256" height="256"><polygon points="32,4 56,18 56,46 32,60 8,46 8,18" fill="#ff7a3d"/><polygon points="32,18 44,25 44,39 32,46 20,39 20,25" fill="#141517"/><script>document.title = "ran"</script></svg>"##;
        return Step::Call(vec![("write", json!({"path": "logo.svg", "content": svg}).to_string())]);
    }
    if tools > 0 && q.contains("[html]") {
        // a page written as a new file, with a script that runs and a request that the preview's CSP blocks
        let page = r##"<!DOCTYPE html><html><head><title>Hello</title><style>body{font:16px system-ui;margin:40px;color:#222}h1{color:#e0662e}</style></head><body><h1>Hello from Basalt</h1><p id="js">Scripts are off.</p><script>document.getElementById("js").textContent = "Scripts run in the preview."; fetch("http://127.0.0.1:9/").then(() => { document.title = "reached"; }, () => { document.title = "blocked"; });</script></body></html>"##;
        return Step::Call(vec![("write", json!({"path": "page.html", "content": page}).to_string())]);
    }
    if tools > 0 && q.contains("[create]") {
        // a new file is made with write
        return Step::Call(vec![("write", json!({"path": "fresh.txt", "content": "fresh\n"}).to_string())]);
    }
    if q.contains("[diff]") {
        return say("Here is the change:\n\n```diff\n-old line\n+new line\n```\n\nDone.");
    }
    if tools > 0 && q.contains("[edit]") {
        return Step::Call(vec![("edit", json!({"path": "greet.txt", "old": "Hello", "new": "Hi"}).to_string())]);
    }
    if tools > 0 && q.contains("[run]") {
        return Step::Call(vec![("run", json!({"command": "echo ran > ran.txt"}).to_string())]);
    }
    if tools > 0 && q.contains("[cmd]") {
        // a plain command that can be allowed always
        return Step::Call(vec![("run", json!({"command": "echo hello there"}).to_string())]);
    }
    if tools > 0 && q.contains("[docs]") {
        // Salty looking something up: a docs search, then a whole page
        return Step::Call(vec![
            ("search_docs", json!({"query": "model entry settings"}).to_string()),
            ("read_doc", json!({"path": "configuration/models.md"}).to_string()),
        ]);
    }
    if tools > 0 && q.contains("[reads]") {
        return Step::Call(vec![("read", json!({"path": "greet.txt"}).to_string()), ("list", "{}".into())]);
    }
    if tools > 0 && q.contains("[task]") {
        return Step::Call(vec![("task", json!({"task": "find Hello"}).to_string())]);
    }
    if q.contains("[fast]") {
        // a fast engine (hundreds of tokens a second): a long thought, then a long answer with a list and a code block
        let think: Vec<String> = (0..240).map(|i| format!("thought{i} ")).collect();
        let mut body = String::from("Here is the plan.\n\n");
        for p in 0..8 {
            body.push_str(&format!("Paragraph {p} says a fair amount about basalt columns, cooling lava and the way cracks meet at angles near one hundred and twenty degrees, so it wraps over several lines.\n\n"));
        }
        body.push_str(
            "- one\n- two\n- three\n\n```sh\nbin/basalt serve --config basalt_config.json\n```\n\nThat is all.",
        );
        return Step::Say { words: body.split_inclusive(' ').map(String::from).collect(), delay: 2, cut: false, think };
    }
    if q.contains("[think]") {
        // a long, slow thought (about 30 s) that Answer now cuts short, then a short answer
        let think: Vec<String> = (0..300).map(|i| format!("pondering{i} ")).collect();
        return Step::Say {
            words: "The answer, straight away.".split_inclusive(' ').map(String::from).collect(),
            delay: 100,
            cut: false,
            think,
        };
    }
    if q.contains("[steady]") {
        // a reply of about eight seconds: long enough to open another chat meanwhile, short enough to wait for
        return Step::Say { words: (0..80).map(|i| format!("w{i} ")).collect(), delay: 100, cut: false, think: vec![] };
    }
    if q.contains("[model]") {
        return say(&format!("This is {}.", b["model"].as_str().unwrap_or("no model")));
    }
    if q.contains("[slow]") {
        return Step::Say {
            words: (0..300).map(|i| format!("w{i} ")).collect(),
            delay: 100,
            cut: false,
            think: vec![],
        };
    }
    if q.contains("[cut]") {
        return Step::Say { words: (0..40).map(|i| format!("w{i} ")).collect(), delay: 50, cut: true, think: vec![] };
    }
    say("Hello from the fake engine.")
}

async fn chat(headers: axum::http::HeaderMap, Json(b): Json<Value>) -> Response {
    if let Some(m) = b["model"].as_str().and_then(known) {
        if let Err(e) = swap(&m.id).await {
            return *e;
        }
    }
    let tracked = Tracked::new();
    let rid = headers.get("x-client-request-id").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if b["stream"] != true {
        let commit = b["messages"][0]["content"].as_str().is_some_and(|s| s.contains("commit message"));
        // the agent's summary of a long chat, from its instructions to the model
        let summary = b["messages"][0]["content"]
            .as_str()
            .is_some_and(|s| s.starts_with("You compress the start of a long conversation"));
        let text = if commit {
            "Say Hi instead of Hello in greet.txt"
        } else if summary {
            "Goal: keep talking. The fake engine summarized the earlier turns."
        } else {
            "Fake engine greeting"
        };
        // the server's figures, as the benchmark reads them: fixed numbers, a short prompt read at 10.4K tok/s
        let prompt_n = b["messages"].as_array().map_or(0, |m| m.iter().map(|x| text_of(x).len()).sum::<usize>()) / 2;
        let n = b["max_tokens"].as_u64().unwrap_or(64).min(600);
        // a longer answer takes longer (4 ms a token), so the benchmark's steps last long enough to cancel
        tokio::time::sleep(std::time::Duration::from_millis((n * 4).max(300))).await;
        tracked.finish();
        return Json(json!({"choices": [{"message": {"role": "assistant", "content": text}}],
            "usage": {"prompt_tokens": prompt_n, "completion_tokens": n},
            "timings": {"prompt_n": prompt_n, "prompt_per_second": 10412.0, "predicted_n": n, "predicted_per_second": 548.6,
                        "draft_n": n / 2, "draft_n_accepted": n / 3}}))
        .into_response();
    }
    let prompt: usize = b["messages"].as_array().map_or(0, |m| m.iter().map(|x| text_of(x).len()).sum()) / 4;
    // (delay, frame, a thinking frame Answer now skips)
    record(prompt, 120);
    let mut items: Vec<(u64, Option<String>, bool)> =
        vec![(0, Some(chunk(json!({"reasoning_content": "Let me think. "}))), false)];
    match decide(&b) {
        Step::Say { words, delay, cut, think } => {
            let n = words.len();
            for w in think {
                items.push((delay, Some(chunk(json!({"reasoning_content": w}))), true));
            }
            for w in words {
                items.push((delay, Some(chunk(json!({"content": w}))), false));
            }
            if cut {
                items.push((delay, None, false));
            } else {
                items.push((0, Some(format!("data: {}\n\n", json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": prompt, "completion_tokens": n}}))), false));
                items.push((0, Some("data: [DONE]\n\n".into()), false));
            }
        }
        Step::Call(calls) => call_frames(&mut items, prompt, "", &calls),
        Step::Note(note, calls) => call_frames(&mut items, prompt, note, &calls),
    }
    let s = stream::unfold((items.into_iter(), tracked), move |(mut it, tracked)| {
        let rid = rid.clone();
        async move {
            let Some(mut next) = it.next() else {
                tracked.finish();
                return None;
            };
            while next.2 && !rid.is_empty() && ANSWER_NOW.lock().unwrap().contains(&rid) {
                let Some(n) = it.next() else {
                    tracked.finish();
                    return None;
                };
                next = n;
            }
            let (delay, data, _) = next;
            tokio::time::sleep(Duration::from_millis(delay)).await;
            // a missing frame is a dropped connection
            Some((data.ok_or_else(|| std::io::Error::other("the engine went away")), (it, tracked)))
        }
    });
    ([(header::CONTENT_TYPE, "text/event-stream")], Body::from_stream(s)).into_response()
}
