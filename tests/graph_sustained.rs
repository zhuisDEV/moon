//! Fixed arrival and service rates. IDs label scripted answers only after the
//! worker selects a pair. No model, live profile or credentials.
//! Run both long arms with the same admissions and daily slots using
//! `cargo test --test graph_sustained -- --ignored --test-threads=1 --nocapture`.
#[path = "support/graph_vault.rs"]
mod graph_vault;
use chrono::{Days, NaiveDate};
use graph_vault::{GUEST, OWNER, Vault, id, pair};
use moon::{
    config::{DailyCalls, LearningConfig},
    learning::budget::WorkerBudget,
};
use rusqlite::Connection;

const L1: usize = 24;
const DELAY: usize = 3;
const SUBJECTS: [&str; 14] = [
    "Birch Lodge",
    "Cobalt Orchard",
    "Alpine Finch",
    "Crimson Pond",
    "Sable Tower",
    "Silver Kite",
    "Linen Crest",
    "Hickory Survey",
    "Pearl Raven",
    "Amber Elm",
    "Maple Terrace",
    "Walnut Bay",
    "Indigo Clock",
    "Opal Garden",
];

#[derive(Default)]
struct Load {
    pairs: Vec<(i64, i64)>,
    guests: Vec<i64>,
    corrections: usize,
}

fn code(i: usize) -> String {
    format!("ZX{}", 4700 + i)
}

impl Load {
    fn arrive(&mut self, v: &mut Vault, day: usize) {
        let subject = SUBJECTS[day];
        let project = code(day);
        let a = v.fact(
            OWNER,
            &format!("trail:{day}"),
            &format!("The {project} coastal trail opens at six."),
            None,
        );
        let b = v.fact(
            OWNER,
            &format!("club:{day}"),
            &format!("{subject} meets for pottery on Tuesday."),
            None,
        );
        self.guests.push(v.fact(
            GUEST,
            &format!("trail:{day}"),
            &format!("我的 {project} 文档由李老师保管。"),
            None,
        ));
        for n in day * 10..day * 10 + 10 {
            let text = match n % 4 {
                0 => format!("编号 WQ{n:04} 的票据已放进白色文件夹。"),
                1 => format!("Parcel TK{n:04} arrives at the front desk after lunch."),
                2 => format!("Workshop GF{n:04} requires a notebook and pencil."),
                _ => format!("展品 DY{n:04} 的灯光由技术组负责。"),
            };
            v.fact(OWNER, &format!("archive:{n}"), &text, None);
        }
        let c = v.fact(
            OWNER,
            &format!("route:{day}"),
            &format!("骑行 {project} 要从西门出发。"),
            None,
        );
        let d = v.fact(
            OWNER,
            &format!("delivery:{day}"),
            &format!("{subject} 的收货点在东侧玻璃门旁。"),
            None,
        );
        self.pairs.extend([(a, c), (b, d)]);
        if let Some(old) = day.checked_sub(DELAY) {
            self.corrections += 1;
            let left = &mut self.pairs[2 * old].0;
            *left = v.fact(
                OWNER,
                &format!("trail:{old}"),
                &format!("{} 改为早上七点开放。", code(old)),
                Some(*left),
            );
        } else {
            v.fact(
                OWNER,
                &format!("music:{day}"),
                &format!("Concert MF{day:04} is in the old theatre."),
                None,
            );
        }
    }
}

fn pending(db: &Connection) -> (u32, u32, u32) {
    db.query_row(
        "SELECT (SELECT count(*) FROM relationship_jobs WHERE state IN ('l1','review','l2')),
        (SELECT count(*) FROM relationship_pending),
        (SELECT count(*) FROM relationship_discovery_windows WHERE before_id>0)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

// The test clock drives 24 polls and eight review slots per simulated day.
// A single real day can span the whole run. The higher ledger ceiling keeps
// the two clocks independent and lets us check every reservation at the end.
fn policy() -> WorkerBudget {
    let config = LearningConfig {
        daily_calls: Some(DailyCalls {
            intake: 64,
            links: 10_000,
            knowledge: 8,
            review: 10_000,
        }),
        ..Default::default()
    };
    WorkerBudget::new(&config, 10_000).unwrap()
}

#[test]
#[ignore = "multi-week comparison with uncapped discovery"]
fn unbounded_arrivals_and_idle_drain() {
    exercise(SUBJECTS.len(), false);
}

#[test]
#[ignore = "multi-week comparison with bounded discovery"]
fn sustained_arrivals_and_idle_drain() {
    exercise(SUBJECTS.len(), true);
}

#[test]
fn five_days_of_bounded_arrivals() {
    exercise(5, true);
}

fn service_day(
    v: &mut Vault,
    db: &Connection,
    day: usize,
    load: &Load,
    buckets: &mut [usize; 3],
) -> (usize, usize) {
    let mut calls = 0;
    for _ in 0..L1 {
        // Simulate the hour between polls without changing any queue,
        // claim, priority or cursor. An idle result can hide future probes.
        db.execute(
            "UPDATE relationship_discovery SET completed_at_ms=0,audit_at_ms=0",
            [],
        )
        .unwrap();
        let p = v.next(None);
        if p["status"] == "idle" {
            continue;
        }
        calls += 1;
        let priority: u32 = db
            .query_row(
                "SELECT priority FROM relationship_jobs WHERE id=?1",
                [id(&p)],
                |r| r.get(0),
            )
            .unwrap();
        buckets[priority.min(2) as usize] += 1;
        let useful = load.pairs.iter().any(|&(a, b)| pair(&p, a, b));
        v.propose(&p, useful);
    }
    let date = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + Days::new(day as u64);
    let mut approved = 0;
    for _ in 0..8 {
        let p = v.next(Some(&date.to_string()));
        if p["status"] == "idle" {
            break;
        }
        assert!(load.pairs.iter().any(|&(a, b)| pair(&p, a, b)));
        v.approve(&p, "linked");
        approved += 1;
    }
    (calls, approved)
}

fn exercise(days: usize, bounded: bool) {
    let mut v = Vault::new();
    let db = Connection::open(v.store.path()).unwrap();
    let mut load = Load::default();
    let mut buckets = [0usize; 3];
    let mut reviews = 0usize;
    let mut input_pending = 0;
    let mut peak = 0;
    let mut drain = None;
    let mut calls_in_period = 0;
    let max_days = if bounded { days + 3 } else { 120 };
    for day in 0..max_days {
        v.reopen();
        if bounded {
            v.store.set_worker_budget(policy());
        }
        if day < days {
            load.arrive(&mut v, day);
        }
        let (calls, approved) = service_day(&mut v, &db, day, &load, &mut buckets);
        reviews += approved;
        let backlog = pending(&db);
        peak = peak.max(backlog.0);
        if day + 1 == days {
            input_pending = backlog.0;
            calls_in_period = buckets.iter().sum::<usize>();
        }
        eprintln!(
            "day={} l1={calls} reviewed={approved} pending={backlog:?}",
            day + 1
        );
        if day + 1 >= days && backlog == (0, 0, 0) {
            drain = Some(day + 1 - days);
            break;
        }
    }
    let scope: String = db
        .query_row(
            "SELECT scope FROM documents WHERE id=?1",
            [load.pairs[0].0],
            |r| r.get(0),
        )
        .unwrap();
    let mut active = 0;
    for &(a, b) in &load.pairs {
        let visible = v.store.vault_relations(&scope, a).unwrap();
        if !visible.is_empty() {
            assert_eq!(visible.len(), 1);
            let other = v.store.vault_relations(&scope, b).unwrap();
            assert_eq!(other.len(), 1);
            assert_eq!(visible[0].citations[0].quote, other[0].citations[0].quote);
            active += 1;
        }
    }
    let calls = buckets.iter().sum::<usize>();
    let arrivals: u32 = db
        .query_row("SELECT count(*) FROM memory_items", [], |r| r.get(0))
        .unwrap();
    eprintln!(
        "bounded={bounded} statements={arrivals} guests={} corrections={} peak={peak} end_input={input_pending} drain={drain:?} priority_0_1_higher={buckets:?} input_l1={calls_in_period} l1={calls} approved={reviews} active={active}/{}",
        load.guests.len(),
        load.corrections,
        load.pairs.len()
    );
    assert_eq!(arrivals as usize, days * 16);
    assert_eq!(load.guests.len(), days);
    assert_eq!(load.corrections, days - DELAY);
    let drain = drain.expect("Unfinished jobs, dirty records or speculative windows");
    if bounded {
        let reserved = |kind: &str| {
            db.query_row(
                "SELECT coalesce(sum(calls),0) FROM learning_daily_calls WHERE kind=?1",
                [kind],
                |r| r.get::<_, u32>(0),
            )
            .unwrap() as usize
        };
        assert_eq!(reserved("links"), calls);
        assert_eq!(reserved("review"), reviews);
        // Daily service capacity should cover the total work, including
        // speculation after the last correction and jobs created during drain.
        assert!(calls <= days * L1);
        assert!(drain <= 2);
        assert_eq!(active, days * 2);
        assert_eq!(reviews, days * 2 + load.corrections);
    }
    for (day, &guest) in load.guests.iter().enumerate() {
        let recall = |readers: &[&str]| v.recall(&code(day), readers);
        let (a, b) = load.pairs[day * 2];
        assert_eq!(recall(&[OWNER]), vec![a.min(b), a.max(b)]);
        assert_eq!(recall(&[GUEST]), vec![guest]);
        assert!(recall(&[]).is_empty());
        assert!(recall(&[OWNER, GUEST]).is_empty());
    }
}
