//! Warm public vault API qualification. The fixture and all SQLite files
//! live inside a new temporary directory for each run.
use anyhow::{Context, Result, ensure};
use moon::Store;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{path::Path, time::Instant};

const ACTOR: &str = "discord:10000000000000001";
const ROUNDS: usize = 16;
const WARMUPS: usize = 3;

// Known answers include similar names, qualified statements, exact identifiers,
// accented and CJK text, near-adjacent procedures and a withdrawn control.
const CASES: &[(&str, &str, &str)] = &[
    (
        "fact",
        "Atlas optics sapphire",
        "The Atlas optics station aligns the north telescope with a sapphire filter.",
    ),
    (
        "skill",
        "Atlas ocean salinity",
        "At the Atlas ocean station, check the salinity recorder before the tide turns.",
    ),
    (
        "skill",
        "night handover amber",
        "On night handover place the amber seal inside the receiving team's locked drawer.",
    ),
    (
        "fact",
        "day handover violet",
        "The day handover uses the violet seal when the receiving team is on site.",
    ),
    (
        "fact",
        "Méridien enamel dial",
        "The Méridien chronometer has an enamel dial, unlike the relay clock.",
    ),
    (
        "skill",
        "紫镜 标定",
        "北台的光学记录：紫镜 标定 只在冬季执行。",
    ),
    ("fact", "藍鷺 值班表", "海湾档案：藍鷺 值班表 属于晚班。"),
    (
        "skill",
        "beacon RF731 standby",
        "Keep beacon RF731 on standby until the dock officer signs the release.",
    ),
    (
        "fact",
        "Riverglass redacted inventories",
        "Riverglass inventories exclude redacted editions but retain the previous label.",
    ),
    (
        "skill",
        "Cedar greenhouse January",
        "In January the Cedar greenhouse propagates cuttings on the upper shelf.",
    ),
];
const MISSES: &[&str] = &["quasizymurgyvatrix", "篁鹬麤", "quartzzephyrwidget"];

fn background(i: usize) -> String {
    const PLACES: &[&str] = &[
        "north quay",
        "hill archive",
        "instrument room",
        "garden station",
        "coastal shed",
        "telescope dome",
        "library workshop",
        "relay station",
    ];
    const OBJECTS: &[&str] = &[
        "salinity recorder",
        "temperature sensor",
        "barometer",
        "chronometer",
        "mirror mount",
        "radio interlock",
        "filter tray",
        "paper logbook",
        "packing seal",
        "vent controller",
        "optical encoder",
    ];
    let place = PLACES[i % PLACES.len()];
    let item = OBJECTS[(i / PLACES.len()) % OBJECTS.len()];
    match i % 7 {
        0 => format!(
            "At the {place}, work order R{i:05} records a replacement {item}. The technician checks its label against the receiving log."
        ),
        1 => format!(
            "Check the {item} before opening the {place}. Keep the previous worksheet attached to card R{i:05}."
        ),
        2 => format!(
            "Card R{i:05}. The {place} team stores the {item} beside the inspection shelf until the next shift."
        ),
        3 => format!(
            "The March inventory for {place} lists {item} R{i:05} as awaiting a second reading."
        ),
        4 => format!(
            "校验步骤 R{i:05}。记录员在交班时核对铭牌，并把备份存入台账。地点 {place}。仪器 {item}。"
        ),
        5 => format!(
            "Day and night handover share docket R{i:05} at the {place}. Release the {item} after its test value agrees with the worksheet, even if a previous shift signed off. Note the inspection date."
        ),
        _ => format!(
            "Do not use the {item} at the {place} during a storm. Procedure R{i:05} assigns final clearance to the shift supervisor."
        ),
    }
}

fn distribution(mut us: Vec<f64>) -> Value {
    us.sort_by(f64::total_cmp);
    let quantile = |p: usize| us[(us.len() * p).div_ceil(100) - 1];
    json!({"samples":us.len(),"p50_ms":quantile(50),"p95_ms":quantile(95),"p99_ms":quantile(99)})
}

fn timed<T>(samples: &mut Vec<f64>, record: bool, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let start = Instant::now();
    let result = f()?;
    if record {
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(result)
}

fn run(home: &Path, count: usize) -> Result<Value> {
    let path = home.join("state/moon.sqlite");
    let mut store = Store::open(&path, 384)?;
    let lost_text = "Withdraw the quartzzephyrwidget lens plate.";
    let lost = store.publish_memory(ACTOR, "fact", lost_text, None)?;
    let lost_ref = store.vault_search(MISSES[2])?.remove(0).reference;
    store.withdraw_publication(
        ACTOR,
        lost["document_id"].as_i64().context("fixture receipt")?,
    )?;
    let mut texts = Vec::new();
    for i in 0..count {
        let (kind, text) = if i % (count / CASES.len()) == 0 {
            let n = i / (count / CASES.len());
            let (kind, _, body) = CASES[n];
            let text = format!("{body} Register QF{n:03}.");
            texts.push(text.clone());
            (kind, text)
        } else {
            (if i % 3 == 0 { "skill" } else { "fact" }, background(i))
        };
        store.publish_memory(ACTOR, kind, &text, None)?;
    }
    let mut references = Vec::new();
    for (i, expected) in texts.iter().enumerate() {
        let hits = store.vault_search(&format!("QF{i:03}"))?;
        ensure!(
            hits.len() == 1 && hits[0].excerpt == *expected,
            "invalid fixture record"
        );
        references.push(hits[0].reference.clone());
    }
    let conn = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let chunks = conn.query_row(
        "SELECT count(*) FROM chunks c JOIN documents d ON c.document_id=d.id WHERE d.active=1",
        [],
        |r| r.get::<_, i64>(0),
    )?;
    drop(conn);
    let mut search = Vec::new();
    let mut miss = Vec::new();
    let mut broad = Vec::new();
    let mut read = Vec::new();
    let mut read_miss = Vec::new();
    let (mut top1, mut top5, mut exact, mut abstentions) = (0, 0, 0, 0);
    for round in 0..WARMUPS + ROUNDS {
        let record = round >= WARMUPS;
        // Rotate the first measured case to distribute cold-cache effects.
        for offset in 0..CASES.len() {
            let i = (offset + round) % CASES.len();
            let hits = timed(&mut search, record, || store.vault_search(CASES[i].1))?;
            let rank = hits.iter().position(|h| h.reference == references[i]);
            let result = timed(&mut read, record, || store.vault_read(&references[i]))?;
            let right = result.is_some_and(|r| r.text == texts[i] && r.kind == CASES[i].0);
            if record {
                top1 += usize::from(rank == Some(0));
                top5 += usize::from(rank.is_some());
                exact += usize::from(right);
            }
        }
        for q in MISSES {
            let empty = timed(&mut miss, record, || store.vault_search(q))?.is_empty();
            if record {
                abstentions += usize::from(empty);
            }
        }
        let hits = timed(&mut broad, record, || {
            store.vault_search("temperature sensor")
        })?;
        ensure!(
            hits.len() == 5
                && hits
                    .iter()
                    .all(|h| h.excerpt.contains("temperature sensor")),
            "broad lookup lost public evidence"
        );
        ensure!(
            timed(&mut read_miss, record, || store.vault_read(&lost_ref))?.is_none(),
            "withdrawn exact read returned evidence"
        );
    }
    ensure!(
        exact == read.len() && top5 == search.len() && abstentions == miss.len(),
        "public retrieval quality regression"
    );
    Ok(
        json!({"active_publications":count,"active_chunks":chunks,"vector_dimensions":384,"embeddings":"none",
        "mode":"public lexical search with bounded fuzzy fallback; exact public read",
        "target_queries":CASES.iter().map(|c|c.1).collect::<Vec<_>>(),"abstention_queries":MISSES,
        "target_top1":top1,"target_top5":top5,"exact_correct":exact,"correct_abstentions":abstentions,
        "warmups_per_query":WARMUPS,"rounds":ROUNDS,"target_search":distribution(search),"no_hit_search":distribution(miss),
        "broad_search":distribution(broad),"exact_read":distribution(read),"withdrawn_read":distribution(read_miss)}),
    )
}

fn main() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut runs = Vec::new();
    for n in [1000, 10000] {
        runs.push(run(&temp.path().join(n.to_string()), n)?);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"architecture":std::env::consts::ARCH,
        "os":std::env::consts::OS,"debug_assertions":cfg!(debug_assertions),"runs":runs}))?
    );
    Ok(())
}
