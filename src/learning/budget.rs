//! A worker lease reserves one potential model dispatch. Commit that reservation
//! with the lease, never with a later receipt. A crash cannot restore capacity.
use crate::{
    Store,
    config::{DailyCalls, LearningConfig},
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum Kind {
    Intake,
    Links,
    Knowledge,
    Review,
}
use Kind::*;

#[derive(Clone, Copy)]
pub struct WorkerBudget {
    timezone: Tz,
    limits: DailyCalls,
    requested: u32,
}

impl WorkerBudget {
    pub fn new(config: &LearningConfig, requested: u32) -> Result<Self> {
        let limits = config
            .daily_calls
            .context("worker limits no longer configured")?;
        ensure!(requested <= 10_000, "invalid worker limit");
        Ok(Self {
            timezone: config
                .l2
                .timezone
                .parse()
                .ok()
                .context("invalid worker timezone")?,
            limits,
            requested,
        })
    }

    fn day(self, now: DateTime<Utc>) -> String {
        now.with_timezone(&self.timezone).date_naive().to_string()
    }

    fn limit(self, kind: Kind) -> (&'static str, u32) {
        let (name, limit) = match kind {
            Intake => ("intake", self.limits.intake),
            Links => ("links", self.limits.links),
            Knowledge => ("knowledge", self.limits.knowledge),
            Review => ("review", self.limits.review),
        };
        // A config edit between the worker tick and preparation can tighten
        // the limit. It cannot expand this tick's allowance.
        (name, limit.min(self.requested))
    }

    fn reserve(
        self,
        tx: &Transaction<'_>,
        kind: Kind,
        fallback: bool,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let (name, limit) = self.limit(kind);
        if limit == 0 {
            return Ok(false);
        }
        let changed = tx.execute(
            "INSERT INTO learning_daily_calls(day,kind,calls,fallbacks) VALUES(?1,?2,1,?3)
             ON CONFLICT(day,kind) DO UPDATE SET calls=calls+1,fallbacks=fallbacks+excluded.fallbacks
             WHERE calls<?4",
            params![self.day(now), name, fallback, limit],
        )?;
        Ok(changed == 1)
    }
}

pub(crate) fn claim(
    tx: &Transaction<'_>,
    budget: Option<WorkerBudget>,
    kind: Kind,
) -> Result<bool> {
    match budget {
        Some(policy) => policy.reserve(tx, kind, false, Utc::now()),
        None => Ok(true),
    }
}

pub(crate) fn exhausted() -> Value {
    json!({"schema_version":1,"status":"daily_limit"})
}

impl Store {
    pub fn set_worker_budget(&mut self, policy: WorkerBudget) {
        self.worker_budget = Some(policy);
    }

    pub fn reserve_fallback(&mut self, kind: Kind) -> Result<Value> {
        let policy = self.worker_budget.context("missing worker limit")?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let reserved = policy.reserve(&tx, kind, true, Utc::now())?;
        tx.commit()?;
        Ok(json!({"status": if reserved {"reserved"} else {"daily_limit"}}))
    }

    pub fn daily_call_status(&self, config: &LearningConfig) -> Result<Value> {
        let policy = WorkerBudget::new(config, 10_000)?;
        let day = policy.day(Utc::now());
        let mut result = json!({"day":day,"timezone":config.l2.timezone});
        let mut totals = self
            .connection
            .prepare("SELECT calls,fallbacks FROM learning_daily_calls WHERE day=?1 AND kind=?2")?;
        for kind in [Intake, Links, Knowledge, Review] {
            let (name, limit) = policy.limit(kind);
            let (calls, fallbacks) = totals
                .query_row(params![day, name], |row| {
                    Ok((row.get::<_, u32>(0)?, row.get::<_, u32>(1)?))
                })
                .optional()?
                .unwrap_or_default();
            result[name] = json!({"limit":limit,"reserved":calls,"fallbacks":fallbacks,"remaining":limit.saturating_sub(calls)});
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LearningConfig;

    fn policy() -> WorkerBudget {
        WorkerBudget::new(
            &LearningConfig {
                daily_calls: Some(DailyCalls {
                    intake: 1,
                    links: 2,
                    knowledge: 0,
                    review: 1,
                }),
                ..Default::default()
            },
            10,
        )
        .unwrap()
    }

    #[test]
    fn local_midnight_resets_capacity_but_a_fold_does_not() {
        let db = tempfile::tempdir().unwrap();
        let mut store = Store::open(db.path().join("moon.sqlite"), 8).unwrap();
        let policy = policy();
        let tx = store.connection.transaction().unwrap();
        let attempt = |stamp: &str| {
            policy
                .reserve(&tx, Intake, false, stamp.parse().unwrap())
                .unwrap()
        };
        // Sydney 23:59, 02:30 AEDT, the repeated 02:30 AEST, then midnight.
        assert!(attempt("2026-04-04T12:59:00Z"));
        assert!(attempt("2026-04-04T15:30:00Z"));
        assert!(!attempt("2026-04-04T16:30:00Z"));
        assert!(!attempt("2026-04-05T13:59:00Z"));
        assert!(attempt("2026-04-05T14:00:00Z"));
        assert!(!attempt("2026-04-04T16:30:00Z"));
    }

    #[test]
    fn reservation_and_job_share_a_rollback_boundary() {
        let home = tempfile::tempdir().unwrap();
        let mut store = Store::open(home.path().join("moon.sqlite"), 8).unwrap();
        let policy = policy();
        let now = Utc::now();
        let tx = store.connection.transaction().unwrap();
        assert!(policy.reserve(&tx, Links, false, now).unwrap());
        tx.rollback().unwrap();
        let tx = store.connection.transaction().unwrap();
        assert!(policy.reserve(&tx, Links, false, now).unwrap());
        assert!(policy.reserve(&tx, Links, true, now).unwrap());
        assert!(!policy.reserve(&tx, Links, true, now).unwrap());
        assert!(!policy.reserve(&tx, Knowledge, false, now).unwrap());
        assert!(policy.reserve(&tx, Intake, false, now).unwrap());
        assert!(policy.reserve(&tx, Review, false, now).unwrap());
    }
}
