//! Recommended setups: the candidates are the engine's own model list (docs/models/models.json), the fit and the settings
//! come from the engine's own plan (`basalt --gpu-plan`, see fit.rs). Each entry with a pack lists in `recommend` the KV
//! formats to try, in order, and the context its guide's setups use. The app keeps no table of sizes: for each candidate
//! the machine can hold it asks the engine for one plan on the main card, takes the first KV format whose largest starting
//! context reaches the floor, and asks again at the context it chose when that differs from the one planned. Setups are
//! ranked by speed alone, fastest first: the median of whatever community runs exist for this card class (one is enough),
//! else an estimate from the plan (see `estimate_tps`). The pick is the first of them whose model has no
//! `successor` (following the chain) with a setup that starts here; a replaced setup stays in the list in its speed order.
use std::collections::HashMap;
use std::future::Future;

use futures_util::stream::{self, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};

use crate::hw::{Gpu, Machine};
use crate::runs::{card_key, Speed};
use basalt_common::context::{self, FLOOR_CONTEXT};
use basalt_common::packs;

/// Models, and versions of a model, planned at a time (the engine runs the plans one after another; the packs' stubs come
/// in together).
const AT_ONCE: usize = 4;
/// Positions of KV each decoded token reads in the estimate: a conversation of typical length, not the context the
/// setup allows.
const KV_POSITIONS: f64 = 16384.0;
/// Bandwidth of the path the experts kept in RAM are read over, GB/s: the host's memory or the PCIe link, whichever is
/// slower on the machines the community runs name (their `h2d_gbps` and `ram_gbps` are 25 to 60).
const HOST_GBPS: f64 = 25.0;
/// The one correction applied to every estimate, from the community runs (the `calibration` test prints the table): the
/// median of the measured speed over the speed the bytes alone give is 2.05 (quartiles 1.5 and 3.0), mostly the drafter
/// producing several tokens for each read of the weights.
pub const ESTIMATE_FACTOR: f64 = 2.0;
#[derive(Debug, Serialize, Clone)]
pub struct Setup {
    pub title: String,
    pub model: String,
    pub measured: bool,
    /// Where the setup comes from: the model's guide.
    pub source: String,
    /// The model entry this setup writes, without the pack path.
    pub entry: Value,
    /// One line per key of `entry`: why it has this value, from the engine's plan.
    pub reasons: Value,
    /// How this machine takes the model: `vram` (all on the card), `ram` (experts that do not fit stay in RAM) or `no`.
    pub fit: String,
    /// The fit in plain words, with the numbers behind it.
    pub fit_note: String,
    /// The version of the model this setup starts: its pack's file name (`packs::recommend` chose it).
    pub file: String,
    /// The pack's size, and the card memory and RAM the setup needs, in GiB (from the plan).
    pub pack_gib: f64,
    pub vram_gib: u64,
    pub ram_gib: u64,
    /// Tokens a second (the median prose decode) from the community runs for this card, rounded (to 10 below 1,000, to 50 above); None when there are no runs.
    pub speed_tps: Option<u32>,
    /// Estimated tokens a second from the plan, for a model with no runs on this card class; None when measured or when
    /// the estimate cannot be made.
    pub estimated_tps: Option<u32>,
    pub recommended: bool,
    /// For the recommended setup: what was chosen and why.
    pub why: String,
}

/// A model of the engine's list that has a pack and says how to set it up.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub guide: String,
    pub max_context: u64,
    /// The routed experts can wait in RAM; else every weight has to sit on the card.
    pub experts_in_ram: bool,
    /// The KV formats to try, in order.
    pub kv: Vec<String>,
    /// The context its guide's setups use.
    pub context: u64,
    /// The newer model that replaces this one (the catalog's `successor`).
    pub successor: Option<String>,
}

/// What a plan was made of: the engine's answer (fit.rs `answer`), the pack's file name and its size in bytes.
#[derive(Debug, Clone)]
pub struct Planned {
    pub plan: Value,
    pub file: String,
    pub bytes: u64,
    /// The share of the routed experts each token reads (None for a dense model, or when the pack does not say).
    pub active: Option<f64>,
    /// The bytes of the pack's routed experts, for a plan that does not split them from the weights.
    pub expert_section: Option<u64>,
}

/// The catalog's models that have a pack and a `recommend` block.
pub fn candidates(catalog: &Value) -> Vec<Candidate> {
    catalog["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["pack"].is_string())
        .filter_map(|m| {
            let rec = &m["recommend"];
            Some(Candidate {
                id: m["id"].as_str()?.to_string(),
                name: m["name"].as_str().or(m["id"].as_str())?.to_string(),
                guide: m["guide"].as_str().unwrap_or_default().to_string(),
                max_context: m["maxContext"].as_u64()?,
                experts_in_ram: m["expertsInRam"].as_bool().unwrap_or(false),
                kv: rec["kv"].as_array()?.iter().filter_map(|k| k.as_str().map(str::to_string)).collect(),
                context: rec["context"].as_u64()?,
                successor: m["successor"].as_str().map(str::to_string),
            })
        })
        .collect()
}

/// Whether any model with a pack has a `recommend` block: an engine from before them has none.
pub fn has_recommend(catalog: &Value) -> bool {
    !candidates(catalog).is_empty()
}

/// The KV format and context to start `c` with, from a plan that names `largest_context` for each KV format: the first
/// format of `recommend.kv` the engine takes for this pack whose largest starting context, capped by the model's limit and
/// the guide's context, rounded down to a power of two, reaches the floor.
pub fn choose(c: &Candidate, plan: &Value) -> Option<(String, u64)> {
    let supported: Option<Vec<&str>> =
        plan["kv"]["supported"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect());
    c.kv.iter().find_map(|kv| {
        if supported.as_ref().is_some_and(|s| !s.contains(&kv.as_str())) {
            return None;
        }
        let context = context::longest(&plan["memory"], kv, c.max_context.min(c.context));
        (context >= FLOOR_CONTEXT).then(|| (kv.clone(), context))
    })
}

/// The entry a plan is asked for: the main card, the first KV format and the guide's context.
fn ask(c: &Candidate, main: &Gpu) -> Value {
    json!({"gpu": main.index.to_string(), "kv": c.kv.first().cloned().unwrap_or_default(),
           "max-context": c.max_context.min(c.context)})
}

pub use basalt_common::packs::quant_of;

/// The peak memory bandwidth of a card in GB/s from its name and highest memory clock in MHz (as NVML reports it, half
/// the data rate: GB/s is the clock times the bus width in bits over 4,000), the formula the engine uses. The bus width
/// is the card model's: nvidia-smi does not report it, so a small table by name stands in. None for a card not in it.
pub fn card_gbps(name: &str, clock_mhz: u32) -> Option<f64> {
    let n = card_key(name);
    if n.contains("laptop") || n.contains("max-q") {
        return None;
    }
    let width = [
        ("5090", 512.),
        ("5080", 256.),
        ("5070 ti", 256.),
        ("5070", 192.),
        ("5060 ti", 128.),
        ("5060", 128.),
        ("5050", 128.),
        ("pro 6000", 512.),
        ("pro 5000", 384.),
        ("pro 4500", 256.),
        ("pro 4000", 192.),
    ]
    .iter()
    .find(|(k, _)| n.contains(k))?
    .1;
    Some(clock_mhz as f64 * width / 4000.)
}

/// Decode tokens a second the plan implies on a card of `gbps` GB/s: what one token reads (the dense weights on the card,
/// the KV of a typical conversation, the share of the experts it uses that sit on the card) over the card's bandwidth,
/// plus the share of experts in RAM over the host's, times `ESTIMATE_FACTOR`. None when the plan or the pack do not give
/// the bytes: a model with routed experts whose used share is unknown.
pub fn estimate_tps(plan: &Value, active: Option<f64>, expert_section: Option<u64>, gbps: f64) -> Option<f64> {
    let m = &plan["memory"];
    let card = &m["cards"][0];
    let mut weights = card["weights"].as_f64()?;
    let per_token = card["kv"]["per_token"].as_f64().unwrap_or(0.);
    let context = m["context"].as_f64().unwrap_or(KV_POSITIONS);
    let kv = per_token * KV_POSITIONS.min(context);
    let mut experts = m["experts"]["bytes"].as_f64().unwrap_or(0.);
    let mut share = (card["experts"]["bytes"].as_f64().unwrap_or(0.) / experts.max(1.)).clamp(0., 1.);
    if experts == 0. {
        // a plan that holds the experts among the weights: they are all on the card, and not part of the dense bytes
        if let (Some(e), Some(_)) = (expert_section.map(|e| e as f64), active) {
            experts = e;
            share = 1.;
            weights = (weights - e).max(0.);
        }
    }
    let (on_card, in_ram) = if experts > 0. {
        let used = experts * active?;
        (used * share, used * (1. - share))
    } else {
        (0., 0.)
    };
    let seconds = (weights + kv + on_card) / (gbps * 1e9) + in_ram / (HOST_GBPS * 1e9);
    (seconds > 0.).then_some(ESTIMATE_FACTOR / seconds)
}

fn gib(bytes: f64) -> f64 {
    bytes / 1073741824.0
}

pub fn short_card(name: &str) -> String {
    name.trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").to_string()
}

pub fn compatible(gpus: &[Gpu]) -> impl Iterator<Item = &Gpu> {
    gpus.iter().filter(|g| matches!(g.sm.as_str(), "12.0" | "12.1"))
}

/// The tier a plan puts a model in: the engine's own verdict, with the RAM it needs there (`packs::fit`).
fn tier(plan: &Value) -> &'static str {
    match packs::fit(plan).map(|f| f.tier) {
        Some(packs::Tier::Card | packs::Tier::Across) => "vram",
        Some(packs::Tier::Ram) => "ram",
        _ => "no",
    }
}

/// The setup of `c` from the plan made at its chosen settings.
fn setup_of(
    c: &Candidate,
    main: &Gpu,
    kv: &str,
    context: u64,
    p: &Planned,
    speeds: &[Speed],
    gbps: Option<f64>,
) -> Setup {
    let m = &p.plan["memory"];
    let fit = tier(&p.plan);
    let card = short_card(&main.name);
    let on = &m["cards"][0];
    let used = gib(on["used"].as_f64().unwrap_or(0.));
    let total = gib(on["total"].as_f64().or(on["free"].as_f64()).unwrap_or(0.));
    let host = gib(packs::ram_need(&p.plan) as f64);
    let ram_free = gib(m["host"]["available"].as_f64().unwrap_or(0.));
    let per_token = on["kv"]["per_token"].as_f64().unwrap_or(0.) / 1024.0;
    let quant = quant_of(&p.file);
    let speed = speeds.iter().find(|x| {
        x.model == c.id.to_lowercase() && x.quant.eq_ignore_ascii_case(&quant) && x.card == card_key(&main.name)
    });
    let note = match fit {
        "vram" => format!("fits on the {card}: the engine's plan uses {used:.1} of {total:.1} GB of its memory"),
        "ram" => format!(
            "the experts the {card} cannot hold stay in RAM: the engine's plan uses {used:.1} of {total:.1} GB on the card and {host:.0} GB of RAM, of {ram_free:.0} GB free"
        ),
        _ => m["why"].as_str().filter(|s| !s.is_empty()).or(p.plan["reason"].as_str()).or(p.plan["error"].as_str()).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| {
            format!("the engine's plan does not start it on the {card} ({total:.0} GB) with {ram_free:.0} GB of RAM free")
        }),
    };
    let (entry, reasons) = if fit == "no" {
        (json!({}), json!({}))
    } else {
        (
            json!({"gpu": main.index.to_string(), "kv": kv, "max-context": context}),
            json!({
                "gpu": format!("the {}, the main card", main.name),
                "kv": format!("{kv}, the first format of the guide's order that starts {FLOOR_CONTEXT} tokens or more here; its cells take {per_token:.1} KiB a position"),
                "max-context": format!("the longest the engine's plan starts with {kv} KV on this card, at most the guide's {} and the model's {}, rounded down to a power of two", c.context, c.max_context),
            }),
        )
    };
    Setup {
        title: if fit == "ram" {
            format!(
                "{} on one {:.0} GB card, experts that do not fit in RAM",
                c.name,
                gib(main.vram_mib as f64 * 1048576.0)
            )
        } else {
            format!("{} on one {:.0} GB card", c.name, gib(main.vram_mib as f64 * 1048576.0))
        },
        model: c.id.clone(),
        measured: speed.is_some() && fit != "no",
        source: format!("models/{}", c.guide),
        entry,
        reasons,
        fit: fit.into(),
        fit_note: note,
        pack_gib: (gib(p.bytes as f64) * 10.).round() / 10.,
        vram_gib: used.ceil() as u64,
        ram_gib: host.ceil() as u64,
        speed_tps: speed.map(|x| x.tps),
        estimated_tps: if speed.is_none() && fit != "no" {
            gbps.and_then(|g| estimate_tps(&p.plan, p.active, p.expert_section, g)).map(|t| t.round() as u32)
        } else {
            None
        },
        recommended: false,
        why: String::new(),
        file: p.file.clone(),
    }
}

/// The setup of one model, from its own versions alone. `versions` is each pack's file name and size in bytes. A pack
/// larger than the card is not planned for a model whose weights all sit on it, and a model whose pick reads experts from
/// the SSD has no setup. `plan` asks the engine for the plan of a version with an entry; every version that passes is
/// planned once on the main card, the settings are picked from the plan, and it is planned again only where those differ
/// from what was asked. The setup is of the version `packs::recommend` picks from those plans (the smallest when none
/// starts). With several cards, a version is weighed by its plan across them, as its row in the Models list is
/// (`fit::choose_plan`); the setup itself is for the main card. `gbps` is the main card's memory bandwidth.
pub async fn setup<P, PF>(
    c: &Candidate,
    gpus: &[Gpu],
    versions: Vec<(String, u64)>,
    speeds: &[Speed],
    gbps: Option<f64>,
    plan: &P,
) -> Option<Setup>
where
    P: Fn(Candidate, String, Value) -> PF,
    PF: Future<Output = Result<Planned, String>>,
{
    let main = compatible(gpus).next()?;
    let card = main.vram_mib * 1048576;
    let devices: Vec<String> = compatible(gpus).map(|g| g.index.to_string()).collect();
    let devices = &devices;
    // a model whose weights all sit on the card has to fit it. One with experts in RAM is the plan's to judge: its
    // file can hold a table the start reads from the SSD and never loads
    let files: Vec<String> =
        versions.into_iter().filter(|(_, bytes)| c.experts_in_ram || *bytes <= card).map(|(f, _)| f).collect();
    let several = files.len() > 1;
    let settled: Vec<_> = stream::iter(files)
        .map(|file| async move {
            let (kv, p) = settle(c, main, &file, plan).await?;
            let mut fit = kv.as_ref().and_then(|_| packs::fit(&p.plan));
            if let Some((kv, context)) = kv.as_ref().filter(|_| several && devices.len() > 1) {
                if fit.is_some_and(|f| f.tier != packs::Tier::Card) {
                    let entry = json!({"gpu": devices[0], "kv": kv, "max-context": context});
                    let ask = |e| {
                        let answer = plan(c.clone(), file.clone(), e);
                        async move { answer.await.map(|p| p.plan) }
                    };
                    if let Ok(across) = crate::fit::choose_plan(entry, devices, false, ask, |_| {}).await {
                        fit = packs::fit(&across).or(fit);
                    }
                }
            }
            Some((kv, p, fit))
        })
        .buffered(AT_ONCE)
        .collect()
        .await;
    let settled: Vec<_> = settled.into_iter().flatten().collect();
    let list: Vec<packs::Version> =
        settled.iter().map(|(_, p, fit)| packs::Version { file: &p.file, size: p.bytes, fit: *fit }).collect();
    // none starts: the smallest says why
    let pick = packs::recommend(&list).or_else(|| packs::smallest(&list))?;
    let (kv, at, _) = &settled[pick];
    // a first setup never reads experts from the SSD
    if packs::reads_ssd(&at.plan) {
        return None;
    }
    let (kv, context) = kv.clone().unwrap_or_default();
    Some(setup_of(c, main, &kv, context, at, speeds, gbps))
}

/// Every setup this machine's main card could run (`setup` of each candidate, a few at a time), the fastest first.
/// `versions` tells a candidate's versions.
/// Ranking: speed alone (measured, else estimated), highest first; a setup that does not start comes last. The pick is
/// the first that starts and whose successor chain has no setup that starts.
pub async fn setups<S, SF, P, PF>(
    m: &Machine,
    catalog: &Value,
    speeds: &[Speed],
    gbps: Option<f64>,
    versions: S,
    plan: P,
) -> Vec<Setup>
where
    S: Fn(Candidate) -> SF,
    SF: Future<Output = Vec<(String, u64)>>,
    P: Fn(Candidate, String, Value) -> PF,
    PF: Future<Output = Result<Planned, String>>,
{
    let Some(main) = compatible(&m.gpus).next() else { return Vec::new() };
    // every model of the catalog, with or without a pack: its name and the model that replaces it
    let info: HashMap<String, (String, Option<String>)> = catalog["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let id = e["id"].as_str()?;
            Some((
                id.to_string(),
                (e["name"].as_str().unwrap_or(id).to_string(), e["successor"].as_str().map(str::to_string)),
            ))
        })
        .collect();
    let (versions, plan) = (&versions, &plan);
    let planned: Vec<(usize, Option<Setup>)> = stream::iter(candidates(catalog).into_iter().enumerate())
        .map(|(i, c)| async move {
            let versions = versions(c.clone()).await;
            (i, setup(&c, &m.gpus, versions, speeds, gbps, plan).await)
        })
        .buffered(AT_ONCE)
        .collect()
        .await;
    let mut out: Vec<(usize, Setup)> = planned.into_iter().filter_map(|(i, s)| s.map(|s| (i, s))).collect();
    let speed = |s: &Setup| if s.fit == "no" { 0 } else { s.speed_tps.or(s.estimated_tps).unwrap_or(0) };
    out.sort_by_key(|(i, s)| (s.fit == "no", std::cmp::Reverse(speed(s)), *i));
    let mut out: Vec<Setup> = out.into_iter().map(|(_, s)| s).collect();
    // a setup is not the pick when a model that replaces it (following the chain) also has a setup that starts here; it
    // stays in the list in its speed order
    let starts = |id: &str| out.iter().any(|s| s.model == id && s.fit != "no");
    let replacement = |id: &str| -> Option<String> {
        let mut at = id.to_string();
        for _ in 0..info.len() {
            let next = info.get(&at).and_then(|(_, n)| n.clone())?;
            if starts(&next) {
                return Some(next);
            }
            at = next;
        }
        None
    };
    let replaced: Vec<Option<String>> =
        out.iter().map(|s| if s.fit == "no" { None } else { replacement(&s.model) }).collect();
    let pick = out.iter().enumerate().position(|(i, s)| s.fit != "no" && replaced[i].is_none());
    if let Some(i) = pick {
        out[i].recommended = true;
        let faster: Vec<String> = (0..i)
            .filter_map(|j| {
                let name = |id: &str| info.get(id).map_or(id.to_string(), |(n, _)| n.clone());
                replaced[j]
                    .as_ref()
                    .map(|r| format!("{} is faster here, but {} replaces it.", name(&out[j].model), name(r)))
            })
            .collect();
        let mut why = why(
            &out[i],
            &out[i + 1..],
            &short_card(&main.name),
            gib(main.vram_mib as f64 * 1048576.0),
            m.ram_free_mib as f64 / 1024.0,
            !faster.is_empty(),
        );
        for f in faster {
            why.push(' ');
            why.push_str(&f);
        }
        out[i].why = why;
    }
    out
}

/// The plan of a candidate's version at the settings it starts with: the KV format and context `choose` picks from a
/// plan on the main card, planned again at them when they differ from what was asked. None when the engine gives no plan
/// or no memory section (no dry run); no settings, with the plan marked "no", when no KV format starts the floor.
async fn settle<P, PF>(c: &Candidate, main: &Gpu, file: &str, plan: &P) -> Option<(Option<(String, u64)>, Planned)>
where
    P: Fn(Candidate, String, Value) -> PF,
    PF: Future<Output = Result<Planned, String>>,
{
    let first = plan(c.clone(), file.to_string(), ask(c, main)).await.ok()?;
    if !first.plan["memory"].is_object() {
        return None;
    }
    let Some((kv, context)) = choose(c, &first.plan) else {
        // not offered as fitting, with the engine's own reason
        let mut no = first;
        no.plan["memory"]["verdict"] = json!("no");
        return Some((None, no));
    };
    let asked = ask(c, main);
    if asked["kv"] == json!(kv) && asked["max-context"] == json!(context) {
        return Some((Some((kv, context)), first));
    }
    let mut e = asked;
    e["kv"] = json!(kv);
    e["max-context"] = json!(context);
    let at = plan(c.clone(), file.to_string(), e).await.ok()?;
    Some((Some((kv, context)), at))
}

/// What was chosen and why, in plain words, from the plan's numbers.
fn why(s: &Setup, rest: &[Setup], card: &str, vram: f64, ram: f64, passed: bool) -> String {
    let head = format!("The {card} has {:.0} GB and this PC has {:.0} GB of free RAM.", vram.round(), ram.round());
    let ctx = s.entry["max-context"].as_u64().unwrap_or(0);
    let kv = s.entry["kv"].as_str().unwrap_or("");
    let fastest = if passed {
        "the fastest of the models that fit and are not replaced by a newer one that runs here"
    } else {
        "the fastest of the models that fit"
    };
    let speed = match (s.speed_tps, s.estimated_tps) {
        (Some(t), _) => format!("{fastest}: up to {t} tokens a second, measured in community runs on this card"),
        (None, Some(t)) => format!("{fastest}: about {t} tokens a second, estimated from the engine's plan (no community runs on this card yet)"),
        _ => "the first of the models that fit".to_string(),
    };
    let place = match s.fit.as_str() {
        "vram" => format!("{} sits on the card ({} GB)", s.model, s.vram_gib),
        _ => format!("{} keeps {} GB on the card and its other experts in RAM ({} GB)", s.model, s.vram_gib, s.ram_gib),
    };
    let others = rest.iter().filter(|r| r.fit == "no").map(|r| r.model.as_str()).collect::<Vec<_>>();
    let skipped = if others.is_empty() { String::new() } else { format!(" Does not fit: {}.", others.join(", ")) };
    format!("{head} This is {speed}. In the engine's plan {place}, with a {ctx}-token context and {kv} KV.{skipped}")
}

/// The short name a model answers to in the config: "Qwen4-35B-A3B" is "qwen4".
pub fn alias(id: &str) -> String {
    let first = id
        .to_lowercase()
        .split(['-', '.'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>();
    if first.is_empty() {
        "model".into()
    } else {
        first
    }
}

/// A config text with this setup's entry for the pack at `model_path`, keeping the other models and blocks of
/// `current`. An entry for the same pack is replaced.
pub fn apply(current: &Value, setup: &Setup, model_path: &str, alias: &str) -> Value {
    let mut cfg = if current.is_object() { current.clone() } else { json!({"version": 2}) };
    let mut entry = json!({"model": model_path, "alias": alias});
    if let (Some(e), Some(s)) = (entry.as_object_mut(), setup.entry.as_object()) {
        e.extend(s.clone());
    }
    let models = cfg["models"].as_array().cloned().unwrap_or_default();
    let mut kept: Vec<Value> = models.into_iter().filter(|m| m["model"] != model_path).collect();
    kept.insert(0, entry);
    cfg["models"] = Value::Array(kept);
    if cfg.get("version").is_none() {
        cfg["version"] = json!(2);
    }
    cfg
}

#[cfg(test)]
mod tests;
