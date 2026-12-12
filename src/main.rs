use anyhow::{Context, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};
use moon::learning::DistillBatchProposal;
use moon::learning::budget::{Kind, WorkerBudget};
use moon::redaction::redact_text;
use moon::{
    ContextRequest, DistillInput, EmbeddingProvider, EvidenceInput, HashEmbedding, IngestDocument,
    LocalEmbedding, MemoryInput, ReviewOutcome, RuntimeMetricInput, SearchMode, SearchRequest,
    Store,
};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};
use walkdir::WalkDir;

const MAX_INPUT_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Parser)]
#[command(name = "moon", version, about)]
struct Cli {
    /// Moon runtime root.
    #[arg(long, env = "MOON_HOME")]
    home: Option<PathBuf>,

    /// Override the SQLite database path.
    #[arg(long, env = "MOON_DATABASE")]
    database: Option<PathBuf>,

    /// Fixed vector dimensions for this database.
    #[arg(long, env = "MOON_EMBEDDING_DIMENSIONS", default_value_t = 384)]
    dimensions: usize,

    // Adapter snapshot. Rust also checks the current cap at lease acquisition.
    #[arg(long, global = true, hide = true)]
    worker_limit: Option<u32>,

    /// Emit machine-readable JSON.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create or migrate the isolated database.
    Init,
    /// Inspect or initialise learning settings in the selected home's moon.toml.
    Config(ConfigArgs),
    /// Manage audience-bound memory, explicit publication, and legacy quarantine.
    Privacy(PrivacyArgs),
    /// Read public records, save an admitted private request, or audit explicit writes.
    Vault(VaultArgs),
    /// Store one structured canonical memory.
    Remember(RememberArgs),
    /// Record one completed session as immutable, secret-scrubbed evidence.
    Record(RecordArgs),
    /// Distill or confirm one evidence-backed canonical memory.
    Distill(DistillArgs),
    /// Distill a validated batch from one completed evidence session.
    DistillBatch(DistillBatchArgs),
    /// Prepare, validate and commit durable daily memory reconciliation.
    Learning(LearningArgs),
    /// Capture and inspect immutable, scoped source revisions as JSON.
    Source(SourceArgs),
    /// Compile and review scoped topics with explicit source dependencies.
    Topic(TopicArgs),
    /// Assemble a bounded, cited memory packet for an agent turn.
    Context(ContextArgs),
    /// Retrieve audience-bound candidates for up to three queries supplied as a JSON array on stdin.
    RecallCandidates(RecallArgs),
    /// Incrementally index a file or directory.
    Ingest(IngestArgs),
    /// Embed queued chunks inside SQLite.
    Embed(EmbedArgs),
    /// Search indexed memory.
    Search(SearchArgs),
    /// Read old Moon files and import them without modifying the source.
    ImportLegacy(ImportLegacyArgs),
    /// Check database integrity, schema, indexes, and queue state.
    Health,
    /// Create a consistent online SQLite backup.
    Backup(BackupArgs),
    /// Export canonical structured memories as generated Markdown.
    Export(ExportArgs),
    /// Compare native results with a read-only lexical scan of old Moon files.
    Shadow(ShadowArgs),
    /// Rebuild the FTS5 index from canonical chunks.
    RebuildFts,
    /// Clear vectors and enqueue all active chunks for re-embedding.
    RequeueEmbeddings,
    /// Read or write JSON runtime state.
    State(StateArgs),
    /// Measure repeated search latency against the current database.
    Benchmark(BenchmarkArgs),
    /// Inspect, review, export, or prune privacy-preserving context metrics.
    Metrics(MetricsArgs),
    /// Keep the local embedding model warm over a private JSON-lines channel.
    Serve(ServeArgs),
    /// Check for or apply a signed compatibility-set update.
    Update(UpdateArgs),
}

#[derive(Debug, Args)]
struct VaultArgs {
    #[command(subcommand)]
    command: VaultCommand,
}

#[derive(Debug, Subcommand)]
enum VaultCommand {
    /// Write a portable audit archive for one exact scope (local operator only).
    AuditExport {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Verify an audit archive offline, optionally pinning its scope and transfer digest.
    AuditVerify {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        scope: Option<String>,
        #[arg(long)]
        sha256: Option<String>,
    },
    /// Return up to five public matches for the plain-text query on stdin.
    Search,
    /// Open only the exact published wording identified by a search reference.
    Read {
        #[arg(long)]
        reference: String,
    },
    /// Search evidence-backed private memories for one host-verified personal reader.
    PrivateSearch {
        #[arg(long)]
        reader: String,
        #[command(flatten)]
        master: MasterSnapshot,
    },
    /// Open a current private memory for the host-verified personal reader.
    PrivateRead {
        #[arg(long)]
        reader: String,
        #[command(flatten)]
        master: MasterSnapshot,
        #[arg(long)]
        reference: String,
    },
    /// Find public categories by name, alias or opaque category reference on stdin.
    Browse {
        #[arg(long)]
        after: Option<String>,
    },
    /// Inspect the retained history of a category within an operator-selected scope.
    CategoryHistory {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        reference: String,
    },
    /// Follow the reviewed public links and backlinks of an exact publication.
    Links {
        #[arg(long)]
        reference: String,
    },
    /// Trusted local inspection of links for an exact scoped document.
    InspectLinks {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        document_id: i64,
    },
    /// Commit an explicitly requested, privately attributed save or correction from JSON stdin.
    Write,
    /// Operator only: inspect an explicit record's retained write receipts and source wording.
    History {
        #[arg(long)]
        reference: String,
    },
}

#[derive(Debug, Args)]
struct ConfigArgs {
    #[command(subcommand)]
    command: ConfigCommand,
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Show resolved settings without opening or creating the database.
    Show,
    /// Check settings without opening or creating the database.
    Validate,
    /// Create a starter moon.toml without replacing an existing file.
    Init {
        /// Enable L1 learning, nightly L2 and weekly organisation in the new file.
        #[arg(long)]
        automatic: bool,
        /// Enrol queued and future source/topic jobs in this exact scope. Repeatable.
        #[arg(long = "auto-process-scope", requires = "automatic")]
        scopes: Vec<String>,
    },
    /// Pin the first verified sender for one channel account to the configured Master.
    EnrollMasterChannel {
        #[arg(long)]
        profile_id: String,
        #[arg(long)]
        channel: String,
        #[arg(long)]
        account_id: String,
        #[arg(long)]
        sender_id: String,
        #[arg(long, value_enum, default_value = "allowlist")]
        source: moon::config::EnrollmentSource,
    },
}

#[derive(Debug, Args)]
struct SourceArgs {
    #[command(subcommand)]
    command: SourceCommand,
}

#[derive(Debug, Subcommand)]
enum SourceCommand {
    /// Capture sanitised UTF-8 text; never fetch an origin or interpret body instructions.
    Import {
        #[arg(long)]
        scope: String,
        /// Version-1 JSON from a regular file or stdin (-).
        #[arg(long, default_value = "-")]
        input: PathBuf,
        /// Required when changing an existing source; protects against stale writes.
        #[arg(long)]
        expected_revision: Option<String>,
        /// Queue explicit source learning; does not call a model or approve claims.
        #[arg(long)]
        allow_learning: bool,
    },
    /// Read the current or one retained revision, including its sanitised body.
    Get {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: String,
        #[arg(long)]
        revision: Option<String>,
    },
    /// List current source summaries within one exact scope.
    List {
        #[arg(long)]
        scope: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        after_key: Option<String>,
    },
    /// List retained revisions, newest first, without their bodies.
    History {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        before_revision: Option<i64>,
    },
    /// Resolve an exact UTF-8 byte range against a retained sanitised revision.
    Cite {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: String,
        #[arg(long)]
        revision: String,
        /// Inclusive zero-based byte offset.
        #[arg(long)]
        start_byte: usize,
        /// Exclusive zero-based byte offset.
        #[arg(long)]
        end_byte: usize,
    },
    /// Inspect withdrawal state and the generation used for lifecycle changes.
    State {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: String,
    },
    /// Stop learning and recall support while retaining source history.
    Withdraw(SourceLifecycleArgs),
    /// Explicitly restore a withdrawn source without approving new claims.
    Restore(SourceLifecycleArgs),
    /// Preview explicit deletion and its affected source-derived records.
    DeletePreview {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: String,
    },
    /// Apply one unchanged deletion plan; logical deletion is not secure erasure.
    DeleteApply {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: String,
        #[arg(long)]
        expected_plan_hash: String,
        /// Confirm the reviewed plan outside the untrusted input payload.
        #[arg(long, required = true)]
        yes: bool,
    },
    /// Prepare, submit and review bounded source-derived claim proposals.
    Learning(SourceLearningArgs),
    /// Inspect source-derived claims and their exact supporting quotes.
    Claims(SourceClaimsArgs),
}

#[derive(Debug, Args)]
struct SourceLifecycleArgs {
    #[arg(long)]
    scope: String,
    #[arg(long)]
    key: String,
    #[arg(long)]
    expected_revision: String,
    #[arg(long)]
    expected_generation: i64,
    /// A concise nonsecret reason, retained with the lifecycle change.
    #[arg(long)]
    reason: String,
}

#[derive(Debug, Args)]
struct SourceLearningArgs {
    #[command(subcommand)]
    command: SourceLearningCommand,
}

#[derive(Debug, Subcommand)]
enum SourceLearningCommand {
    /// Lease one bounded source job, or inspect its packet without a lease.
    Prepare {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: Option<String>,
        #[arg(long, default_value_t = 65_536)]
        max_bytes: usize,
        #[arg(long, default_value_t = 300_000)]
        lease_ms: i64,
        #[arg(long)]
        preview: bool,
    },
    /// Submit versioned JSON containing only proposed verbatim source quotes.
    Submit {
        /// Enrol this exact proposal for a separate nightly model review.
        #[arg(long)]
        allow_model_review: bool,
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
        #[arg(long)]
        lease_token: String,
        #[arg(long, default_value = "-")]
        input: PathBuf,
    },
    /// Approve the exact reviewed result for eligible, current source recall.
    Accept {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
        #[arg(long)]
        expected_result_hash: String,
        /// Confirm the reviewed result outside the untrusted model payload.
        #[arg(long, required = true)]
        yes: bool,
    },
    /// Reject the exact reviewed result and retain a concise reason.
    Reject {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
        #[arg(long)]
        expected_result_hash: String,
        #[arg(long)]
        reason: String,
    },
    /// Release a failed attempt using a fixed code, never a provider error body.
    Fail {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
        #[arg(long)]
        lease_token: String,
        #[arg(long, value_parser = moon::job_failure::CODES)]
        error_code: String,
    },
    /// Explicitly retry a recoverable source job.
    Retry {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
    },
    /// Inspect bounded job summaries or one result for review.
    Status {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Args)]
struct SourceClaimsArgs {
    #[command(subcommand)]
    command: SourceClaimsCommand,
}

#[derive(Debug, Subcommand)]
enum SourceClaimsCommand {
    /// List bounded source-claim summaries in one scope.
    List {
        #[arg(long)]
        scope: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        include_inactive: bool,
    },
    /// Inspect one claim and its retained provenance.
    Get {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        claim_id: String,
    },
}

#[derive(Debug, Args)]
struct TopicArgs {
    #[command(subcommand)]
    command: TopicCommand,
}

#[derive(Debug, Subcommand)]
enum TopicCommand {
    /// Create or revise a topic definition, explicitly selecting accepted inputs.
    Put {
        #[arg(long)]
        scope: String,
        #[arg(long, default_value = "-")]
        input: PathBuf,
        #[arg(long)]
        expected_generation: Option<i64>,
    },
    /// Inspect a topic by key or exact scoped alias, including freshness.
    Get {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: String,
    },
    /// List bounded topic summaries in one scope.
    List {
        #[arg(long)]
        scope: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Inspect retained topic revisions and their current support state.
    History {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Lease a bounded complete compilation snapshot, or preview read-only.
    Prepare {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        key: Option<String>,
        #[arg(long, default_value_t = 65_536)]
        max_bytes: usize,
        #[arg(long, default_value_t = 300_000)]
        lease_ms: i64,
        #[arg(long)]
        preview: bool,
    },
    /// Submit typed proposed statements for separate operator review.
    Submit {
        /// Enrol this exact proposal for a separate nightly model review.
        #[arg(long)]
        allow_model_review: bool,
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
        #[arg(long)]
        lease_token: String,
        #[arg(long, default_value = "-")]
        input: PathBuf,
    },
    /// Accept the exact reviewed result if every dependency remains current.
    Accept {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
        #[arg(long)]
        expected_result_hash: String,
        #[arg(long, required = true)]
        yes: bool,
    },
    /// Reject an exact reviewed compilation and retain a nonsecret reason.
    Reject {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
        #[arg(long)]
        expected_result_hash: String,
        #[arg(long)]
        reason: String,
    },
    /// Release a failed compilation using a fixed code.
    Fail {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
        #[arg(long)]
        lease_token: String,
        #[arg(long, value_parser = moon::job_failure::CODES)]
        error_code: String,
    },
    /// Explicitly retry recoverable topic work.
    Retry {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: String,
    },
    /// Inspect queued work or one proposed result without modifying storage.
    Status {
        #[arg(long)]
        scope: String,
        #[arg(long)]
        job_id: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Args)]
struct PrivacyArgs {
    #[command(subcommand)]
    command: PrivacyCommand,
}

#[derive(Debug, Subcommand)]
enum PrivacyCommand {
    /// Publish only the exact approved fact or sanitised skill text from stdin.
    Publish {
        #[arg(long)]
        actor: String,
        #[arg(long, value_parser = ["fact", "skill"])]
        kind: String,
        #[arg(long)]
        request_key: Option<String>,
    },
    /// Withdraw a publication created by the same verified actor.
    Withdraw {
        #[arg(long)]
        actor: String,
        #[arg(long)]
        id: i64,
    },
    /// Read recent role-labelled private turns for a verified destination audience.
    History {
        #[arg(long)]
        audience_json: String,
        #[arg(long, default_value_t = 4)]
        limit: usize,
        /// Restrict both original messages and replies to this host conversation.
        #[arg(long)]
        session_key: Option<String>,
    },
    /// Trusted host observation of an accepted final or a confirmed Discord delivery.
    #[command(hide = true)]
    ReplyHistory {
        #[arg(long)]
        admission_key: String,
        #[arg(long)]
        discord_message_id: Option<String>,
        #[arg(long, requires_all = ["discord_message_id", "owners_json"])]
        audience_json: Option<String>,
        #[arg(long, requires_all = ["discord_message_id", "audience_json"])]
        owners_json: Option<String>,
    },
    /// Page through active public statements.
    List {
        #[arg(long, default_value_t = 0)]
        after: i64,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Local operator only: list attributed evidence for a verified author, oldest first.
    BySender {
        #[arg(long)]
        sender: String,
        /// Evidence ID of the last record on the previous page.
        #[arg(long, default_value_t = 0)]
        after: i64,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Assign the complete pre-cutover global memory collection to its private owner.
    AssignLegacy {
        #[arg(long)]
        owner: String,
    },
    /// Content-free legacy quarantine inventory for the local operator.
    Inventory,
    /// Local operator only: page through legacy memory IDs without their content.
    Candidates {
        #[arg(long, default_value_t = 0)]
        after: i64,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Local operator only: inspect provenance for a single legacy memory.
    Review {
        #[arg(long)]
        id: i64,
    },
    /// Recover a reviewed verbatim user quote, supplied on stdin, into a verified audience.
    Recover {
        #[arg(long)]
        document_id: i64,
        #[arg(long)]
        audience_json: String,
        /// Confirm original audience and user authorship were verified by the operator.
        #[arg(long, required = true)]
        verified: bool,
    },
    /// Trusted adapter bridge between prompt preparation and durable commit.
    #[command(hide = true)]
    BindRoom {
        #[arg(long)]
        sender: String,
        #[arg(long)]
        admission_key: String,
        #[arg(long)]
        audience_json: String,
        #[arg(long)]
        owners_json: String,
        #[command(flatten)]
        master: MasterSnapshot,
    },
    /// Trusted bridge for externally authored bot evidence readable by Master.
    #[command(hide = true)]
    BindBot {
        #[arg(long)]
        sender: String,
        #[arg(long)]
        admission_key: String,
        #[arg(long)]
        audience_json: String,
        #[command(flatten)]
        master: MasterSnapshot,
    },
    /// Restricted Discord principals, including those from retired profiles.
    #[command(hide = true)]
    MasterDiscordPrincipals,
    #[command(hide = true)]
    Audience {
        #[arg(long)]
        admission_key: String,
    },
}

#[derive(Debug, Args)]
struct MasterSnapshot {
    #[arg(long, requires = "master_memory_principal")]
    master_profile_id: Option<String>,
    #[arg(long, requires = "master_profile_id")]
    master_memory_principal: Option<String>,
}

impl MasterSnapshot {
    fn check_private_reader(&self, home: &std::path::Path, reader: &str) -> Result<()> {
        if self.master_profile_id.is_some() {
            anyhow::ensure!(
                self.configured(home)?.memory_principal == reader,
                "private reader differs from Master binding"
            );
        } else {
            anyhow::ensure!(
                reader.starts_with("openclaw:")
                    && moon::config::load(home)?
                        .master
                        .is_none_or(|m| m.memory_principal != reader),
                "private reader requires a verified personal profile binding"
            );
        }
        Ok(())
    }

    fn configured(&self, home: &std::path::Path) -> Result<moon::config::MasterConfig> {
        let master = moon::config::load(home)?
            .master
            .context("a configured Master profile is required")?;
        if let Some(profile) = &self.master_profile_id {
            anyhow::ensure!(
                profile == &master.profile_id
                    && self.master_memory_principal.as_ref() == Some(&master.memory_principal),
                "Master profile or memory principal changed"
            );
        }
        Ok(master)
    }
}

fn parse_audience(json: &str) -> Result<Vec<String>> {
    serde_json::from_str(json)
        .map_err(|_| anyhow::anyhow!("expected a JSON array of reader identifiers"))
}

#[derive(Debug, Args)]
struct RememberArgs {
    #[arg(long, conflicts_with = "file")]
    content: Option<String>,
    #[arg(long, conflicts_with = "content")]
    file: Option<PathBuf>,
    #[arg(long, default_value = "fact")]
    kind: String,
    #[arg(long, default_value = "global")]
    scope: String,
    #[arg(long)]
    title: Option<String>,
    #[arg(long, default_value_t = 0.5)]
    importance: f64,
    #[arg(long, default_value_t = 1.0)]
    confidence: f64,
    #[arg(long)]
    pinned: bool,
}

#[derive(Debug, Args)]
struct RecordArgs {
    #[arg(long)]
    session_id: String,
    #[arg(long, conflicts_with = "file")]
    content: Option<String>,
    #[arg(long, conflicts_with = "content")]
    file: Option<PathBuf>,
    #[arg(long, conflicts_with = "audience_json")]
    scope: Option<String>,
    /// Verified admission for an accepted human turn.
    #[arg(long, conflicts_with_all = ["audience_json", "scope"])]
    admission_key: Option<String>,
    /// Atomically queue L1 extraction of a newly admitted user turn.
    #[arg(long, requires = "admission_key")]
    queue_l1: bool,
    /// Reserve original evidence for its authenticated explicit write; exclude from extraction.
    #[arg(long, requires = "admission_key", conflicts_with = "queue_l1")]
    explicit_write: bool,
    /// Verified reader set provided by the local host.
    #[arg(long)]
    audience_json: Option<String>,
    #[arg(long)]
    title: Option<String>,
    /// Unix timestamp in milliseconds; defaults to the current time.
    #[arg(long)]
    completed_at_ms: Option<i64>,
    #[arg(long, default_value = "{}")]
    metadata_json: String,
}

#[derive(Debug, Args)]
struct DistillArgs {
    #[arg(long)]
    key: String,
    #[arg(long)]
    session_id: String,
    #[arg(long, required_unless_present = "proposal_json")]
    evidence_quote: Option<String>,
    #[arg(long, conflicts_with = "file")]
    content: Option<String>,
    #[arg(long, conflicts_with = "content")]
    file: Option<PathBuf>,
    /// Read `content` and `evidence_quote` as one JSON object from stdin.
    #[arg(
        long,
        conflicts_with_all = ["content", "file", "evidence_quote"]
    )]
    proposal_json: bool,
    #[arg(long, default_value = "fact")]
    kind: String,
    #[arg(long, default_value = "global")]
    scope: String,
    #[arg(long)]
    title: Option<String>,
    #[arg(long, default_value_t = 0.5)]
    importance: f64,
    #[arg(long, default_value_t = 1.0)]
    confidence: f64,
    #[arg(long)]
    pinned: bool,
    /// Active memory document id being deliberately replaced.
    #[arg(long)]
    supersedes: Option<i64>,
    /// Expiry of a temporary observation, measured from the source evidence.
    #[arg(long)]
    valid_until_ms: Option<i64>,
}

#[derive(Debug, Args)]
struct LearningArgs {
    #[command(subcommand)]
    command: LearningCommand,
}

#[derive(Debug, Args)]
struct ReviewAttempt {
    #[arg(long)]
    job_id: i64,
    #[arg(long)]
    lease_token: String,
}

#[derive(Debug, Subcommand)]
enum LearningCommand {
    /// Reserve a separate automatic model fallback against the daily allowance.
    ReserveFallback {
        #[arg(long, value_enum)]
        kind: Kind,
    },
    /// Check whether an embedding worker can claim a chunk now, without loading a model.
    EmbeddingReady,
    /// Inspect the weekly organisation backlog and the latest occurrence.
    WeeklyStatus,
    /// Lease one weekly proposer or reviewer call.
    WeeklyPrepare {
        #[arg(long)]
        occurrence: String,
        #[arg(long)]
        before_ms: i64,
        #[arg(long, default_value_t = 8)]
        batch_size: usize,
        #[arg(long, default_value_t = 4)]
        max_batches: usize,
        #[arg(long, default_value_t = 8)]
        max_calls: usize,
        #[arg(long, default_value_t = 300_000)]
        lease_ms: i64,
    },
    /// Submit a weekly organisation proposal from JSON stdin.
    WeeklyPropose(ReviewAttempt),
    /// Submit an independent judgement on the exact weekly proposal.
    WeeklyReview(ReviewAttempt),
    /// Release a failed weekly model attempt.
    WeeklyFail {
        #[command(flatten)]
        attempt: ReviewAttempt,
        #[arg(long)]
        retry_fallback: bool,
    },
    /// Lease one enrolled source or topic proposal for independent nightly review.
    KnowledgePrepare {
        #[arg(long)]
        occurrence: String,
        #[arg(long)]
        before_ms: i64,
        #[arg(long, default_value_t = 300_000)]
        lease_ms: i64,
    },
    /// Apply an independent review to the exact current proposal and evidence.
    KnowledgeDecide {
        #[arg(long)]
        lease_token: String,
        #[arg(long)]
        packet_hash: String,
        #[arg(long, value_parser = ["accept", "hold"])]
        decision: String,
    },
    /// Lease one pair or independent review for a bounded relationship pass.
    LinkPrepare {
        #[arg(long)]
        l2_only: bool,
        #[arg(long, value_parser = ["l1", "l2"])]
        stage: String,
        #[arg(long, default_value_t = 8)]
        limit: usize,
        #[arg(long)]
        occurrence: Option<String>,
        #[arg(long, default_value_t = 300_000)]
        lease_ms: i64,
        #[arg(long)]
        before_ms: Option<i64>,
    },
    /// Submit a detached proposer's judgement on the leased originals.
    LinkPropose {
        #[command(flatten)]
        attempt: ReviewAttempt,
        /// Preserve stricter review requested when the worker began this attempt.
        #[arg(long)]
        require_review: bool,
    },
    /// Independently review a fingerprinted relationship proposal.
    LinkReview(ReviewAttempt),
    /// Release an unsuccessful relationship model attempt.
    LinkFail(ReviewAttempt),
    /// Lease a pending accepted human turn for detached L1 extraction.
    L1Prepare {
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long, default_value_t = 300_000)]
        lease_ms: i64,
    },
    /// Commit the stdin proposal batch and its L1 receipt atomically.
    L1Apply {
        #[arg(long)]
        session_id: String,
        #[arg(long)]
        lease_token: String,
    },
    /// Release a failed attempt for delayed retry.
    L1Fail {
        #[arg(long)]
        session_id: String,
        #[arg(long)]
        lease_token: String,
    },
    Prepare {
        #[arg(long)]
        run_key: String,
        #[arg(long, default_value_t = 32)]
        limit: usize,
        #[arg(long, default_value_t = 64_000)]
        max_chars: usize,
        #[arg(long, default_value_t = 1_200_000)]
        lease_ms: i64,
        #[arg(long, default_value_t = 3)]
        max_attempts: usize,
        #[arg(long)]
        before_ms: Option<i64>,
        #[arg(long)]
        after_ms: Option<i64>,
        /// Group batches from one scheduled review so they share a retry boundary.
        #[arg(long)]
        occurrence: Option<String>,
        /// Identify the grounding rules for this review. Omit to retain the stored version.
        #[arg(long, default_value = "")]
        rule_version: String,
        /// Request a review of this previously deferred session.
        #[arg(long)]
        review_session: Option<String>,
        #[arg(long)]
        preview: bool,
    },
    Apply {
        #[arg(long)]
        run_id: String,
        #[arg(long, default_value = "-")]
        input: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    Fail {
        #[arg(long)]
        run_id: String,
    },
    Related {
        #[arg(
            long,
            required_unless_present = "query_stdin",
            conflicts_with = "query_stdin"
        )]
        query: Option<String>,
        #[arg(long)]
        query_stdin: bool,
        /// Allow recent same-speaker facts for this leased L1 turn if lexical lookup misses.
        #[arg(long, requires = "l1_lease")]
        l1_session: Option<String>,
        #[arg(long, requires = "l1_session")]
        l1_lease: Option<String>,
        #[arg(long)]
        scope: String,
        #[arg(long, default_value_t = 32)]
        limit: usize,
        #[arg(long, default_value_t = 16_000)]
        max_chars: usize,
    },
    /// List deferred sessions and their retry state without reading conversation text.
    Deferred {
        #[arg(long, default_value_t = 0)]
        after_id: i64,
        #[arg(long, default_value_t = 32)]
        limit: usize,
    },
    Status,
}

#[derive(Debug, Args)]
struct DistillBatchArgs {
    #[arg(long)]
    session_id: String,
    #[arg(long, default_value = "global")]
    scope: String,
}

#[derive(Debug, Args)]
struct ContextArgs {
    #[arg(
        long,
        required_unless_present = "query_stdin",
        conflicts_with = "query_stdin"
    )]
    query: Option<String>,
    /// Read the query privately from stdin.
    #[arg(long)]
    query_stdin: bool,
    #[arg(long, default_value = "hybrid")]
    mode: SearchMode,
    #[arg(long, default_value_t = 8)]
    limit: usize,
    #[arg(long, conflicts_with = "audience_json")]
    scope: Option<String>,
    #[arg(long)]
    audience_json: Option<String>,
    #[arg(long, default_value_t = 3_500)]
    max_chars: usize,
    #[arg(long, default_value_t = 2)]
    evidence_per_memory: usize,
    /// Emit the private adapter envelope; requires --json.
    #[arg(long, hide = true)]
    adapter: bool,
    #[command(flatten)]
    provider: ProviderArgs,
}

#[derive(Debug, Args)]
struct RecallArgs {
    #[arg(long)]
    audience_json: String,
    #[arg(long, default_value = "hybrid")]
    mode: SearchMode,
    #[arg(long, default_value_t = 8)]
    limit: usize,
    #[arg(long, default_value_t = 3_500)]
    max_chars: usize,
    /// The authenticated host grants access to original messages for temporal queries.
    #[arg(long)]
    allow_originals: bool,
    #[command(flatten)]
    provider: ProviderArgs,
}

#[derive(Debug, Args)]
struct IngestArgs {
    #[arg(long)]
    path: PathBuf,
    #[arg(long, default_value = "library")]
    kind: String,
    #[arg(long, default_value = "global")]
    scope: String,
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    recursive: bool,
}

#[derive(Debug, Args, Clone)]
struct ProviderArgs {
    /// Deterministic, local-only vector plumbing provider.
    #[arg(long, default_value = "hash")]
    provider: String,
}

#[derive(Debug, Args, Clone)]
struct EmbedArgs {
    #[command(flatten)]
    provider: ProviderArgs,
    #[arg(long, default_value_t = 64)]
    limit: usize,
    /// Keep the provider warm and drain every currently available job.
    #[arg(long)]
    drain: bool,
}

#[derive(Debug, Args)]
struct SearchArgs {
    #[arg(long)]
    query: String,
    #[arg(long, default_value = "hybrid")]
    mode: SearchMode,
    #[arg(long, default_value_t = 8)]
    limit: usize,
    #[arg(long)]
    scope: Option<String>,
    #[arg(long)]
    kind: Option<String>,
    #[command(flatten)]
    provider: ProviderArgs,
}

#[derive(Debug, Args)]
struct ImportLegacyArgs {
    #[arg(long, default_value = "~/.moon")]
    source_home: String,
    #[arg(long)]
    include_raw: bool,
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, Args)]
struct BackupArgs {
    #[arg(long)]
    destination: PathBuf,
}

#[derive(Debug, Args)]
struct ExportArgs {
    #[arg(long)]
    destination: PathBuf,
}

#[derive(Debug, Args)]
struct ShadowArgs {
    #[arg(long)]
    query: String,
    #[arg(long, default_value = "~/.moon")]
    legacy_home: String,
    #[arg(long, default_value_t = 8)]
    limit: usize,
    #[arg(long)]
    scope: Option<String>,
    #[command(flatten)]
    provider: ProviderArgs,
}

#[derive(Debug, Args)]
struct StateArgs {
    #[command(subcommand)]
    command: StateCommand,
}

#[derive(Debug, Subcommand)]
enum StateCommand {
    Get { key: String },
    Set { key: String, value_json: String },
}

#[derive(Debug, Args)]
struct BenchmarkArgs {
    #[arg(long)]
    query: String,
    #[arg(long, default_value = "hybrid")]
    mode: SearchMode,
    #[arg(long, default_value_t = 100)]
    iterations: usize,
    #[arg(long, default_value_t = 8)]
    limit: usize,
    #[command(flatten)]
    provider: ProviderArgs,
}

#[derive(Debug, Args)]
struct MetricsArgs {
    #[command(subcommand)]
    command: MetricsCommand,
}

#[derive(Debug, Subcommand)]
enum MetricsCommand {
    /// Summarize context volume, injection, review outcomes, and latency.
    Summary {
        #[arg(long, default_value = "7d")]
        since: String,
    },
    /// List recent opaque request records without queries or recalled content.
    Recent {
        #[arg(long, default_value = "7d")]
        since: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Attach a human quality label to one opaque context request.
    Review {
        #[arg(long)]
        request: String,
        #[arg(long)]
        outcome: ReviewOutcome,
        #[arg(long)]
        expected_rank: Option<usize>,
    },
    #[command(hide = true)]
    MarkInjection {
        #[arg(long)]
        request: String,
        #[arg(long)]
        injected: bool,
    },
    #[command(hide = true)]
    RecordRuntime {
        #[arg(long)]
        kind: String,
        #[arg(long)]
        status: String,
        #[arg(long)]
        duration_us: u64,
        #[arg(long)]
        evidence_changed: bool,
        #[arg(long)]
        learning_eligible: bool,
        #[arg(long)]
        proposed_memories: Option<usize>,
        #[arg(long)]
        accepted_memories: Option<usize>,
        #[arg(long)]
        compacted: bool,
        #[arg(long)]
        tokens_before: Option<usize>,
        #[arg(long)]
        tokens_after: Option<usize>,
    },
    /// Export redacted numeric records to a new owner-only JSON file.
    Export {
        #[arg(long, default_value = "7d")]
        since: String,
        #[arg(long)]
        destination: PathBuf,
    },
    /// Preview or delete records older than the retention window.
    Prune {
        #[arg(long, default_value = "30d")]
        older_than: String,
        /// Apply the deletion; without this flag Moon only reports the count.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Args)]
struct ServeArgs {
    #[command(flatten)]
    provider: ProviderArgs,
    /// Read and write one JSON object per line over stdin/stdout.
    #[arg(long, default_value_t = true)]
    stdio: bool,
}

#[derive(Debug, Args)]
struct UpdateArgs {
    /// Inspect the stable channel without changing local state.
    #[arg(long, conflicts_with_all = ["dry_run", "yes", "allow_downgrade"])]
    check: bool,
    /// Select one exact stable release.
    #[arg(long)]
    version: Option<String>,
    /// Verify the release and show the plan without changing production state.
    #[arg(long, conflicts_with_all = ["check", "yes"])]
    dry_run: bool,
    /// Apply without an interactive confirmation prompt.
    #[arg(long)]
    yes: bool,
    /// Permit an explicit downgrade to the selected signed release.
    #[arg(long, requires = "version")]
    allow_downgrade: bool,
}

fn main() {
    // Source data and identifiers are untrusted. Even argument failures use a
    // fixed JSON message so clap cannot echo a supplied secret or control byte.
    let source_command = env::args_os()
        .skip(1)
        .any(|argument| argument == "source" || argument == "topic");
    let wants_json = source_command || env::args_os().any(|argument| argument == "--json");
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            use clap::error::ErrorKind;
            if error.kind() == ErrorKind::DisplayVersion && wants_json {
                match json_version_info() {
                    Ok(version) => println!(
                        "{}",
                        serde_json::to_string(&version).expect("version identity is serializable")
                    ),
                    Err(error) => {
                        let safe_message = redact_text(&format!("{error:#}")).value;
                        eprintln!(
                            "{}",
                            serde_json::json!({
                                "ok": false,
                                "error": {
                                    "code": "version_identity_failed",
                                    "message": safe_message,
                                }
                            })
                        );
                        std::process::exit(1);
                    }
                }
                return;
            }
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) {
                print!("{error}");
                return;
            }
            if wants_json {
                let mut failure = serde_json::json!({
                    "ok": false,
                    "error": {
                        "code": "invalid_arguments",
                        "message": if source_command {
                            "invalid knowledge command arguments; use moon source --help or moon topic --help".to_string()
                        } else {
                            error.to_string()
                        },
                    }
                });
                if source_command {
                    failure["schema_version"] = serde_json::json!(1);
                }
                eprintln!("{failure}");
            } else {
                let _ = error.print();
            }
            std::process::exit(error.exit_code());
        }
    };
    let source_command = matches!(&cli.command, Command::Source(_) | Command::Topic(_));
    let wants_json = cli.json || source_command;
    if let Err(error) = run(cli) {
        let safe_message = if source_command && error.downcast_ref::<rusqlite::Error>().is_some() {
            // A damaged or tampered database can supply arbitrary trigger text.
            "knowledge storage operation failed".to_string()
        } else {
            redact_text(&format!("{error:#}")).value
        };
        let code = moon::update::error_code(&error).unwrap_or("operation_failed");
        if wants_json {
            let mut failure = serde_json::json!({
                "ok": false,
                "error": {
                        "code": code,
                    "message": safe_message,
                }
            });
            if source_command {
                failure["schema_version"] = serde_json::json!(1);
            }
            eprintln!("{failure}");
        } else {
            eprintln!("moon error: {safe_message}");
        }
        std::process::exit(1);
    }
}

fn json_version_info() -> Result<moon::version::VersionInfo> {
    // DisplayVersion stops parsing early; reparse it as a flag to resolve home
    // with normal CLI/environment precedence, including arguments after it.
    let matches = Cli::command()
        .disable_version_flag(true)
        .arg(
            clap::Arg::new("version")
                .long("version")
                .short('V')
                .action(clap::ArgAction::SetTrue),
        )
        .subcommand_required(false)
        .arg_required_else_help(false)
        .try_get_matches()?;
    let home = resolve_home(matches.get_one::<PathBuf>("home").map(PathBuf::as_path))?;
    moon::version::VersionInfo::current_for_home(&home)
}

fn run(cli: Cli) -> Result<()> {
    if let Command::Vault(VaultArgs {
        command:
            VaultCommand::AuditVerify {
                bundle,
                scope,
                sha256,
            },
    }) = &cli.command
    {
        return emit(
            &moon::audit::verify(bundle, scope.as_deref(), sha256.as_deref())?,
            cli.json,
        );
    }
    let home = resolve_home(cli.home.as_deref())?;
    if let Command::Update(args) = &cli.command {
        return run_update(&home, cli.dimensions, cli.json, args);
    }
    if let Command::Config(args) = &cli.command {
        let config = match args.command {
            ConfigCommand::Show => moon::config::load(&home)?,
            ConfigCommand::Validate => moon::config::validate(&home)?,
            ConfigCommand::Init {
                automatic,
                ref scopes,
            } => {
                if automatic {
                    moon::config::init_automatic(&home, scopes)?
                } else {
                    moon::config::init(&home)?
                }
            }
            ConfigCommand::EnrollMasterChannel {
                ref profile_id,
                ref channel,
                ref account_id,
                ref sender_id,
                source,
            } => {
                let identity = moon::config::MasterChannel {
                    channel: channel.clone(),
                    account_id: account_id.clone(),
                    sender_id: sender_id.clone(),
                    source,
                };
                return emit(
                    &moon::config::enroll_master_channel(&home, profile_id, identity)?,
                    cli.json,
                );
            }
        };
        return emit(&config, cli.json);
    }
    let database = cli
        .database
        .clone()
        .unwrap_or_else(|| home.join("state/moon.sqlite"));
    if matches!(
        &cli.command,
        Command::Privacy(PrivacyArgs {
            command: PrivacyCommand::MasterDiscordPrincipals
        })
    ) {
        return emit(&Store::master_discord_principals(&database)?, cli.json);
    }
    let worker_budget = cli
        .worker_limit
        .map(|limit| WorkerBudget::new(&moon::config::load(&home)?.learning, limit))
        .transpose()?;
    if let Command::Source(args) = &cli.command {
        return run_source(&database, cli.dimensions, args, worker_budget);
    }
    if let Command::Topic(args) = &cli.command {
        return run_topic(&database, cli.dimensions, args, worker_budget);
    }
    if matches!(&cli.command, Command::Health) {
        let store = Store::open_existing(&database, cli.dimensions)?;
        let report = store.health()?;
        emit(&report, cli.json)?;
        if !report.ok {
            anyhow::bail!("health check failed");
        }
        return Ok(());
    }
    let read_only_learning = matches!(
        &cli.command,
        Command::Learning(LearningArgs {
            command: LearningCommand::EmbeddingReady
                | LearningCommand::Status
                | LearningCommand::WeeklyStatus
                | LearningCommand::Deferred { .. }
                | LearningCommand::Related { .. }
                | LearningCommand::Prepare { preview: true, .. }
        })
    );
    let privacy_read = matches!(
        &cli.command,
        Command::Privacy(PrivacyArgs {
            command: PrivacyCommand::Candidates { .. }
                | PrivacyCommand::Review { .. }
                | PrivacyCommand::Inventory
                | PrivacyCommand::BySender { .. }
                | PrivacyCommand::History { .. }
                | PrivacyCommand::Audience { .. }
                | PrivacyCommand::List { .. }
        })
    );
    let mut store = if read_only_learning
        || privacy_read
        || matches!(
            &cli.command,
            Command::Vault(VaultArgs {
                command: VaultCommand::AuditExport { .. }
                    | VaultCommand::Search
                    | VaultCommand::PrivateSearch { .. }
                    | VaultCommand::PrivateRead { .. }
                    | VaultCommand::Browse { .. }
                    | VaultCommand::CategoryHistory { .. }
                    | VaultCommand::Read { .. }
                    | VaultCommand::Links { .. }
                    | VaultCommand::InspectLinks { .. }
                    | VaultCommand::History { .. },
            })
        ) {
        Store::open_existing(&database, cli.dimensions)?
    } else {
        Store::open(&database, cli.dimensions)?
    };

    if let Some(policy) = worker_budget {
        store.set_worker_budget(policy);
    }
    match cli.command {
        Command::Vault(args) => match args.command {
            VaultCommand::AuditExport { scope, output } => {
                emit(&moon::audit::export(&store, &scope, &output)?, cli.json)
            }
            VaultCommand::AuditVerify { .. } => {
                unreachable!("offline verification handled before opening Moon")
            }
            VaultCommand::Write => {
                let input = serde_json::from_str(&read_bounded_stdin("vault write")?)
                    .map_err(|_| anyhow::anyhow!("invalid vault write request"))?;
                emit(&store.vault_write(&input)?, cli.json)
            }
            VaultCommand::History { reference } => {
                emit(&store.vault_write_history(&reference)?, cli.json)
            }
            VaultCommand::Search => {
                let records = store.vault_search(&read_bounded_stdin("vault query")?)?;
                emit(&serde_json::json!({ "records": records }), cli.json)
            }
            VaultCommand::PrivateSearch { reader, master } => {
                master.check_private_reader(&home, &reader)?;
                let records =
                    store.private_vault_search(&reader, &read_bounded_stdin("vault query")?)?;
                emit(&serde_json::json!({"records": records}), cli.json)
            }
            VaultCommand::PrivateRead {
                reader,
                reference,
                master,
            } => {
                master.check_private_reader(&home, &reader)?;
                let record = store.private_vault_read(&reader, &reference)?;
                emit(&serde_json::json!({"record": record}), cli.json)
            }
            VaultCommand::Browse { after } => {
                let page = store.vault_browse_categories_page(
                    &read_bounded_stdin("category query")?,
                    after.as_deref(),
                )?;
                emit(&page, cli.json)
            }
            VaultCommand::CategoryHistory { scope, reference } => {
                emit(&store.vault_category_history(&scope, &reference)?, cli.json)
            }
            VaultCommand::InspectLinks { scope, document_id } => {
                let links = store.vault_relations(&scope, document_id)?;
                emit(&serde_json::json!({ "links":links }), cli.json)
            }
            VaultCommand::Links { reference } => {
                let links = store.vault_public_relations(&reference)?;
                emit(&serde_json::json!({ "links": links }), cli.json)
            }
            VaultCommand::Read { reference } => {
                let record = store.vault_read(&reference)?;
                emit(&serde_json::json!({ "record": record }), cli.json)
            }
        },
        Command::Init => emit(
            &serde_json::json!({
                "ok": true,
                "home": home,
                "database": store.path(),
                "dimensions": store.embedding_dimensions(),
            }),
            cli.json,
        ),
        Command::Privacy(args) => {
            let result = match args.command {
                PrivacyCommand::BySender {
                    sender,
                    after,
                    limit,
                } => serde_json::to_value(store.evidence_by_sender(&sender, after, limit)?)?,
                PrivacyCommand::Inventory => store.legacy_memory_inventory()?,
                PrivacyCommand::AssignLegacy { owner } => store.assign_legacy_collection(&owner)?,
                PrivacyCommand::Candidates { after, limit } => {
                    serde_json::to_value(store.legacy_memory_candidates(after, limit)?)?
                }
                PrivacyCommand::Review { id } => store.legacy_memory_review(id)?,

                PrivacyCommand::Recover {
                    document_id,
                    audience_json,
                    verified,
                } => {
                    anyhow::ensure!(
                        verified,
                        "the operator must attest the original readers and wording"
                    );
                    let text = read_bounded_stdin("reviewed user quote")?;
                    let id = store.recover_legacy_memory(
                        document_id,
                        &parse_audience(&audience_json)?,
                        &text,
                    )?;
                    serde_json::json!({"document_id":id})
                }
                PrivacyCommand::Publish {
                    actor,
                    kind,
                    request_key,
                } => {
                    let text = read_bounded_stdin("public wording")?;
                    store.publish_memory(&actor, &kind, &text, request_key.as_deref())?
                }
                PrivacyCommand::Withdraw { actor, id } => store.withdraw_publication(&actor, id)?,
                PrivacyCommand::History {
                    audience_json,
                    limit,
                    session_key,
                } => serde_json::to_value(store.private_turn_history_for_session(
                    &parse_audience(&audience_json)?,
                    limit,
                    session_key.as_deref(),
                )?)?,
                PrivacyCommand::ReplyHistory {
                    admission_key,
                    discord_message_id,
                    audience_json,
                    owners_json,
                } => {
                    let readers = audience_json.as_deref().map(parse_audience).transpose()?;
                    let owners = owners_json.as_deref().map(parse_audience).transpose()?;
                    let delivery = match (
                        discord_message_id.as_deref(),
                        readers.as_deref(),
                        owners.as_deref(),
                    ) {
                        (None, None, None) => None,
                        (Some(message_id), Some(readers), Some(owners)) => {
                            Some(moon::history::ReplyDelivery {
                                message_id,
                                readers,
                                owners,
                            })
                        }
                        _ => anyhow::bail!(
                            "delivery requires a verified destination and owner snapshot"
                        ),
                    };
                    store.observe_private_reply(
                        &admission_key,
                        &read_bounded_stdin("reply text")?,
                        delivery,
                    )?;
                    serde_json::json!({"received":true})
                }
                PrivacyCommand::List { after, limit } => {
                    serde_json::to_value(store.public_memories(after, limit)?)?
                }
                PrivacyCommand::BindRoom {
                    sender,
                    admission_key,
                    audience_json,
                    owners_json,
                    master,
                } => {
                    let audience = parse_audience(&audience_json)?;
                    let owners = parse_audience(&owners_json)?;
                    let owners = if master.master_profile_id.is_some() {
                        store.bind_master_turn_owners(
                            &admission_key,
                            &audience,
                            &sender,
                            &owners,
                            &master.configured(&home)?,
                        )?
                    } else {
                        store.bind_turn_owners(&admission_key, &audience, &sender, &owners)?
                    };
                    serde_json::json!({"bound":true,"owners":owners})
                }
                PrivacyCommand::Audience { admission_key } => {
                    serde_json::to_value(store.turn_admission(&admission_key)?)?
                }
                PrivacyCommand::BindBot {
                    sender,
                    admission_key,
                    audience_json,
                    master,
                } => {
                    let owners = store.bind_bot_turn(
                        &admission_key,
                        &parse_audience(&audience_json)?,
                        &sender,
                        &master.configured(&home)?,
                    )?;
                    serde_json::json!({"bound":true,"owners":owners})
                }
                PrivacyCommand::MasterDiscordPrincipals => unreachable!("read-only path above"),
            };
            emit(&result, cli.json)
        }
        Command::Remember(args) => {
            let content = read_explicit_content(args.content, args.file.as_deref())?;
            let outcome = store.remember(MemoryInput {
                memory_kind: args.kind,
                scope: args.scope,
                title: args.title,
                content,
                importance: args.importance,
                confidence: args.confidence,
                pinned: args.pinned,
            })?;
            emit(&outcome, cli.json)
        }
        Command::Record(args) => {
            let content = read_explicit_content(args.content, args.file.as_deref())?;
            let scope = if let Some(key) = args.admission_key.as_deref() {
                store.admitted_memory_scope(key, &args.session_id)?
            } else if let Some(json) = args.audience_json.as_deref() {
                store.register_private_audience(&parse_audience(json)?)?
            } else {
                args.scope.unwrap_or_else(|| "global".into())
            };
            // Do not retain a partly redacted multi-line secret or send the original
            // turn to an L1 helper. The host treats this receipt as a completed no-op.
            if (args.audience_json.is_some() || args.admission_key.is_some())
                && redact_text(&content).count > 0
            {
                return emit(
                    &serde_json::json!({"session_id":args.session_id,"changed":false,
                    "redactions":1,"scope":scope}),
                    cli.json,
                );
            }
            let outcome = store.record_turn_intake(
                EvidenceInput {
                    session_id: args.session_id,
                    scope: scope.clone(),
                    title: args.title,
                    content,
                    completed_at_ms: args.completed_at_ms.unwrap_or_else(current_time_ms),
                    metadata_json: args.metadata_json,
                },
                args.admission_key.as_deref(),
                if args.explicit_write {
                    moon::memory::IntakeMode::ExplicitWrite
                } else if args.queue_l1 && moon::config::load(&home)?.learning.l1.enabled {
                    moon::memory::IntakeMode::QueueL1
                } else {
                    moon::memory::IntakeMode::EvidenceOnly
                },
            )?;
            let mut response = serde_json::to_value(outcome)?;
            response["scope"] = scope.into();
            if let Some(key) = args.admission_key.as_deref() {
                response["verified_sender"] = store.turn_admission(key)?.sender.into();
            }
            emit(&response, cli.json)
        }
        Command::Distill(args) => {
            let (content, evidence_quote, title) = if args.proposal_json {
                let payload: DistillProposalPayload =
                    serde_json::from_str(&read_bounded_stdin("distillation proposal")?)
                        .context("distillation proposal must be valid JSON")?;
                (
                    payload.content,
                    payload.evidence_quote,
                    payload.title.or(args.title),
                )
            } else {
                (
                    read_explicit_content(args.content, args.file.as_deref())?,
                    args.evidence_quote
                        .context("--evidence-quote is required unless --proposal-json is used")?,
                    args.title,
                )
            };
            let outcome = store.distill_memory(DistillInput {
                canonical_key: args.key,
                memory_kind: args.kind,
                scope: args.scope,
                title,
                content,
                importance: args.importance,
                confidence: args.confidence,
                pinned: args.pinned,
                evidence_session_id: args.session_id,
                evidence_quote,
                supersedes: args.supersedes,
                valid_until_ms: args.valid_until_ms,
            })?;
            emit(&outcome, cli.json)
        }
        Command::DistillBatch(args) => {
            let inputs = read_distill_proposals()?
                .into_iter()
                .map(|p| p.into_input(&args.scope, &args.session_id))
                .collect();
            let outcomes = store.distill_batch(inputs)?;
            emit(
                &serde_json::json!({
                    "distilled": outcomes.len(),
                    "outcomes": outcomes,
                }),
                cli.json,
            )
        }
        Command::Learning(args) => {
            let review_link = matches!(&args.command, LearningCommand::LinkReview(_));
            let worker_review = matches!(
                &args.command,
                LearningCommand::LinkPropose {
                    require_review: true,
                    ..
                }
            );
            let outcome = match args.command {
                LearningCommand::ReserveFallback { kind } => store.reserve_fallback(kind)?,
                LearningCommand::EmbeddingReady => {
                    serde_json::json!({"ready":store.has_ready_embeddings()?})
                }
                LearningCommand::WeeklyStatus => moon::weekly::status(&store)?,
                LearningCommand::WeeklyPrepare {
                    occurrence,
                    before_ms,
                    batch_size,
                    max_batches,
                    max_calls,
                    lease_ms,
                } => moon::weekly::prepare(
                    &mut store,
                    &occurrence,
                    before_ms,
                    batch_size,
                    max_batches,
                    max_calls,
                    lease_ms,
                )?,
                LearningCommand::WeeklyPropose(attempt) => moon::weekly::propose(
                    &mut store,
                    attempt.job_id,
                    &attempt.lease_token,
                    read_weekly_decision()?,
                )?,
                LearningCommand::WeeklyReview(attempt) => moon::weekly::review(
                    &mut store,
                    attempt.job_id,
                    &attempt.lease_token,
                    read_weekly_decision()?,
                )?,
                LearningCommand::WeeklyFail {
                    attempt,
                    retry_fallback,
                } => moon::weekly::fail(
                    &mut store,
                    attempt.job_id,
                    &attempt.lease_token,
                    retry_fallback,
                )?,
                LearningCommand::KnowledgePrepare {
                    occurrence,
                    before_ms,
                    lease_ms,
                } => store.knowledge_review_prepare(&occurrence, before_ms, lease_ms)?,
                LearningCommand::KnowledgeDecide {
                    lease_token,
                    packet_hash,
                    decision,
                } => store.knowledge_review_decide(&lease_token, &packet_hash, &decision)?,
                LearningCommand::LinkPrepare {
                    stage,
                    limit,
                    occurrence,
                    lease_ms,
                    before_ms,
                    l2_only,
                } => moon::relationships::review::prepare(
                    &mut store,
                    &stage,
                    limit,
                    occurrence.as_deref(),
                    lease_ms,
                    before_ms,
                    l2_only,
                )?,
                LearningCommand::LinkPropose { attempt, .. }
                | LearningCommand::LinkReview(attempt) => {
                    let input =
                        serde_json::from_str(&read_bounded_stdin("relationship judgement")?)
                            .map_err(|_| anyhow::anyhow!("invalid relationship judgement"))?;
                    let command = if review_link {
                        moon::relationships::review::adjudicate
                    } else if moon::config::load(&home)?.learning.l1.require_link_review
                        || worker_review
                    {
                        moon::relationships::review::propose_for_review
                    } else {
                        moon::relationships::review::propose
                    };
                    command(&mut store, attempt.job_id, &attempt.lease_token, input)?
                }
                LearningCommand::LinkFail(attempt) => moon::relationships::review::fail(
                    &mut store,
                    attempt.job_id,
                    &attempt.lease_token,
                )?,
                LearningCommand::L1Prepare {
                    session_id,
                    lease_ms,
                } => store.l1_prepare(session_id.as_deref(), lease_ms)?,
                LearningCommand::L1Apply {
                    session_id,
                    lease_token,
                } => store.l1_apply(&session_id, &lease_token, read_distill_proposals()?)?,
                LearningCommand::L1Fail {
                    session_id,
                    lease_token,
                } => store.l1_fail(&session_id, &lease_token)?,
                LearningCommand::Prepare {
                    run_key,
                    limit,
                    max_chars,
                    lease_ms,
                    max_attempts,
                    before_ms,
                    after_ms,
                    occurrence,
                    rule_version,
                    review_session,
                    preview,
                } => store.learning_prepare(&moon::learning::PrepareRequest {
                    run_key,
                    limit,
                    max_chars,
                    lease_ms,
                    max_attempts,
                    before_ms,
                    after_ms,
                    occurrence,
                    rule_version,
                    review_session,
                    preview,
                })?,
                LearningCommand::Apply {
                    run_id,
                    input,
                    dry_run,
                } => {
                    let content = if input == Path::new("-") {
                        read_bounded_stdin("learning actions")?
                    } else {
                        read_explicit_content(None, Some(&input))?
                    };
                    let payload = serde_json::from_str(&content)
                        .context("learning input must be valid JSON")?;
                    store.learning_apply(&run_id, payload, dry_run)?
                }
                LearningCommand::Fail { run_id } => store.learning_fail(&run_id)?,
                LearningCommand::Related {
                    query,
                    query_stdin: _,
                    l1_session,
                    l1_lease,
                    scope,
                    limit,
                    max_chars,
                } => store.learning_related_for_turn(
                    &scope,
                    &read_explicit_content(query, None)?,
                    limit,
                    max_chars,
                    l1_session.as_deref().zip(l1_lease.as_deref()),
                )?,
                LearningCommand::Deferred { after_id, limit } => {
                    store.learning_deferred(after_id, limit)?
                }
                LearningCommand::Status => {
                    let mut status = store.learning_status()?;
                    // Queue diagnostics must remain accessible even when the
                    // operator needs to fix an invalid configuration.
                    match moon::config::load(&home) {
                        Ok(cfg) if cfg.learning.daily_calls.is_some() => {
                            status["daily_calls"] = store.daily_call_status(&cfg.learning)?;
                        }
                        Err(_) => {
                            status["daily_calls"] = serde_json::json!({"status":"invalid_config"})
                        }
                        _ => {}
                    }
                    status
                }
            };
            emit(&outcome, cli.json)
        }
        Command::RecallCandidates(args) => {
            let request = moon::recall::RecallRequest {
                queries: serde_json::from_str(&read_bounded_stdin("recall queries")?)
                    .context("expected a JSON array of recall queries")?,
                audience: parse_audience(&args.audience_json)?,
                mode: args.mode,
                limit: args.limit,
                max_chars: args.max_chars,
                allow_originals: args.allow_originals,
                observe: true,
            };
            let provider = if args.mode == SearchMode::Lexical {
                None
            } else {
                Some(build_provider(&args.provider, cli.dimensions, &home)?)
            };
            emit(
                &store.recall_candidates(&request, provider.as_deref())?,
                cli.json,
            )
        }
        Command::Context(args) => {
            let provider = if args.mode == SearchMode::Lexical {
                None
            } else {
                Some(build_provider(&args.provider, cli.dimensions, &home)?)
            };
            let request = ContextRequest {
                query: read_explicit_content(args.query, None)?,
                mode: args.mode,
                limit: args.limit,
                scope: args.scope,
                max_chars: args.max_chars,
                evidence_per_memory: args.evidence_per_memory,
            };
            let checked_audience = args.audience_json.is_some();
            let observation = match args.audience_json {
                Some(json) => store.observe_audience_context(
                    &request,
                    provider.as_deref(),
                    &parse_audience(&json)?,
                )?,
                None => store.observe_context(&request, provider.as_deref())?,
            };
            let packet = observation.packet;
            if args.adapter {
                if !cli.json {
                    anyhow::bail!("--adapter requires --json");
                }
                let rendered = (!packet.is_empty()).then(|| packet.render_markdown());
                emit(
                    &serde_json::json!({
                        "request_id": observation.request_id,
                        "packet": rendered,
                        "public_only": checked_audience && store.packet_is_public(&packet)?,
                        "memory_count": packet.memories.len(),
                        "reference_count": packet.references.len(),
                        "packet_chars": packet.used_chars,
                        "truncated": packet.truncated,
                    }),
                    true,
                )
            } else if cli.json {
                emit(&packet, true)
            } else if packet.is_empty() {
                Ok(())
            } else {
                print!("{}", packet.render_markdown());
                Ok(())
            }
        }
        Command::Ingest(args) => {
            let paths = ingest_paths(&args.path, args.recursive)?;
            let mut outcomes = Vec::new();
            for path in paths {
                outcomes.push(store.ingest(document_from_path(
                    &path,
                    &args.kind,
                    &args.scope,
                    args.title.clone(),
                )?)?);
            }
            emit(&outcomes, cli.json)
        }
        Command::Embed(args) => {
            let provider = build_provider(&args.provider, cli.dimensions, &home)?;
            let mut report = store.observe_embeddings(provider.as_ref(), args.limit)?;
            if args.drain {
                loop {
                    if report.selected == 0 || report.remaining == 0 {
                        break;
                    }
                    let next = store.observe_embeddings(provider.as_ref(), args.limit)?;
                    report.selected += next.selected;
                    report.embedded += next.embedded;
                    report.remaining = next.remaining;
                }
            }
            emit(&report, cli.json)
        }
        Command::Search(args) => {
            let provider = if args.mode == SearchMode::Lexical {
                None
            } else {
                Some(build_provider(&args.provider, cli.dimensions, &home)?)
            };
            let results = store.search(
                &SearchRequest {
                    query: args.query,
                    mode: args.mode,
                    limit: args.limit,
                    scope: args.scope,
                    source_kind: args.kind,
                },
                provider.as_deref(),
            )?;
            emit(&results, cli.json)
        }
        Command::ImportLegacy(args) => {
            let source_home = expand_tilde(&args.source_home)?;
            let report = moon::legacy::import_legacy(
                &mut store,
                &source_home,
                args.include_raw,
                args.dry_run,
            )?;
            emit(&report, cli.json)
        }
        Command::Health => unreachable!("health is handled without creating or migrating storage"),
        Command::Backup(args) => {
            store.backup_to(&args.destination)?;
            emit(
                &serde_json::json!({"ok": true, "destination": args.destination}),
                cli.json,
            )
        }
        Command::Export(args) => {
            let exported = store.export_memories(&args.destination)?;
            emit(
                &serde_json::json!({
                    "ok": true,
                    "destination": args.destination,
                    "exported": exported,
                }),
                cli.json,
            )
        }
        Command::Shadow(args) => {
            let provider = build_provider(&args.provider, cli.dimensions, &home)?;
            let native = store.search(
                &SearchRequest {
                    query: args.query.clone(),
                    mode: SearchMode::Hybrid,
                    limit: args.limit,
                    scope: args.scope,
                    source_kind: None,
                },
                Some(provider.as_ref()),
            )?;
            let legacy_home = expand_tilde(&args.legacy_home)?;
            let legacy = moon::legacy::search_legacy(&legacy_home, &args.query, args.limit)?;
            let common_source_count = native
                .iter()
                .filter(|hit| {
                    legacy.iter().any(|legacy_hit| {
                        hit.source_uri
                            .strip_prefix("legacy://")
                            .is_some_and(|path| Path::new(path) == legacy_hit.path)
                    })
                })
                .count();
            emit(
                &moon::ShadowReport {
                    query: args.query,
                    native,
                    legacy,
                    common_source_count,
                },
                cli.json,
            )
        }
        Command::RebuildFts => {
            let indexed = store.rebuild_fts()?;
            emit(
                &serde_json::json!({"ok": true, "indexed": indexed}),
                cli.json,
            )
        }
        Command::RequeueEmbeddings => {
            let queued = store.requeue_embeddings()?;
            emit(&serde_json::json!({"ok": true, "queued": queued}), cli.json)
        }
        Command::State(args) => match args.command {
            StateCommand::Get { key } => emit(
                &serde_json::json!({"key": key, "value": store.get_state(&key)?}),
                cli.json,
            ),
            StateCommand::Set { key, value_json } => {
                let value = serde_json::from_str(&value_json)
                    .context("value_json must contain valid JSON")?;
                store.set_state(&key, &value)?;
                emit(&serde_json::json!({"ok": true, "key": key}), cli.json)
            }
        },
        Command::Benchmark(args) => {
            let iterations = args.iterations.clamp(1, 10_000);
            let provider = if args.mode == SearchMode::Lexical {
                None
            } else {
                Some(build_provider(&args.provider, cli.dimensions, &home)?)
            };
            let request = SearchRequest {
                query: args.query,
                mode: args.mode,
                limit: args.limit,
                scope: None,
                source_kind: None,
            };
            let _ = store.search(&request, provider.as_deref())?;
            let mut latencies = Vec::with_capacity(iterations);
            for _ in 0..iterations {
                let start = Instant::now();
                let _ = store.search(&request, provider.as_deref())?;
                latencies.push(start.elapsed().as_secs_f64() * 1_000.0);
            }
            latencies.sort_by(f64::total_cmp);
            emit(
                &serde_json::json!({
                    "iterations": iterations,
                    "p50_ms": percentile(&latencies, 0.50),
                    "p95_ms": percentile(&latencies, 0.95),
                    "p99_ms": percentile(&latencies, 0.99),
                }),
                cli.json,
            )
        }
        Command::Metrics(args) => match args.command {
            MetricsCommand::Summary { since } => {
                let since_ms = since_timestamp_ms(&since)?;
                emit(&store.metrics_summary(since_ms)?, cli.json)
            }
            MetricsCommand::Recent { since, limit } => {
                let since_ms = since_timestamp_ms(&since)?;
                emit(&store.context_metrics_recent(since_ms, limit)?, cli.json)
            }
            MetricsCommand::Review {
                request,
                outcome,
                expected_rank,
            } => emit(
                &store.review_context_metric(&request, outcome, expected_rank)?,
                cli.json,
            ),
            MetricsCommand::MarkInjection { request, injected } => {
                store.mark_context_injected(&request, injected)?;
                emit(
                    &serde_json::json!({"ok": true, "request_id": request}),
                    cli.json,
                )
            }
            MetricsCommand::RecordRuntime {
                kind,
                status,
                duration_us,
                evidence_changed,
                learning_eligible,
                proposed_memories,
                accepted_memories,
                compacted,
                tokens_before,
                tokens_after,
            } => {
                let is_learning = kind == "learning";
                let is_compaction = kind == "compaction";
                let event_id = store.record_runtime_metric(&RuntimeMetricInput {
                    event_kind: kind,
                    status,
                    duration_us,
                    evidence_changed: is_learning.then_some(evidence_changed),
                    learning_eligible: is_learning.then_some(learning_eligible),
                    proposed_memories,
                    accepted_memories,
                    compacted: is_compaction.then_some(compacted),
                    tokens_before,
                    tokens_after,
                    ..RuntimeMetricInput::default()
                })?;
                emit(
                    &serde_json::json!({"ok": true, "event_id": event_id}),
                    cli.json,
                )
            }
            MetricsCommand::Export { since, destination } => {
                let since_ms = since_timestamp_ms(&since)?;
                let exported = store.export_metrics(&destination, since_ms)?;
                emit(
                    &serde_json::json!({
                        "ok": true,
                        "destination": destination,
                        "exported": exported,
                        "redacted": true,
                    }),
                    cli.json,
                )
            }
            MetricsCommand::Prune { older_than, yes } => {
                let before_ms = since_timestamp_ms(&older_than)?;
                let matched = store.prune_metrics(before_ms, yes)?;
                emit(
                    &serde_json::json!({
                        "ok": true,
                        "matched": matched,
                        "deleted": if yes { matched } else { 0 },
                        "changed": yes && matched > 0,
                        "dry_run": !yes,
                        "before_ms": before_ms,
                    }),
                    cli.json,
                )
            }
        },
        Command::Serve(args) => {
            if !args.stdio {
                anyhow::bail!("only the private --stdio transport is supported");
            }
            let provider = build_provider(&args.provider, cli.dimensions, &home)?;
            let stdin = io::stdin();
            let stdout = io::stdout();
            moon::server::serve_stdio(&mut store, provider.as_ref(), stdin.lock(), stdout.lock())
        }
        Command::Update(_) => unreachable!("update is handled without opening storage for writes"),
        Command::Config(_) => unreachable!("config is handled without opening storage"),
        Command::Source(_) | Command::Topic(_) => {
            unreachable!("knowledge commands use their own input and storage boundary")
        }
    }
}

fn run_source(
    database: &Path,
    dimensions: usize,
    args: &SourceArgs,
    worker_budget: Option<WorkerBudget>,
) -> Result<()> {
    let outcome = match &args.command {
        SourceCommand::Import {
            scope,
            input,
            expected_revision,
            allow_learning,
        } => {
            // Read and parse before creating a database. Discard parser causes:
            // serde errors can include arbitrary submitted field names/values.
            let payload = read_source_input(input)?;
            let input =
                serde_json::from_str::<moon::sources::SourceInput>(&payload).map_err(|_| {
                    anyhow::anyhow!("source input must match the versioned JSON schema")
                })?;
            input.validate(scope, expected_revision.as_deref())?;
            let mut store = open_source_store(database, dimensions, false)?;
            store.source_import(scope, input, expected_revision.as_deref(), *allow_learning)?
        }
        SourceCommand::Withdraw(lifecycle) | SourceCommand::Restore(lifecycle) => {
            let mut store = open_source_store(database, dimensions, false)?;
            store.source_set_withdrawn(
                &lifecycle.scope,
                &lifecycle.key,
                &lifecycle.expected_revision,
                lifecycle.expected_generation,
                matches!(&args.command, SourceCommand::Withdraw(_)),
                &lifecycle.reason,
            )?
        }
        SourceCommand::DeleteApply {
            scope,
            key,
            expected_plan_hash,
            yes: _,
        } => {
            let mut store = open_source_store(database, dimensions, false)?;
            store.source_delete_apply(scope, key, expected_plan_hash)?
        }
        SourceCommand::Learning(args) => {
            run_source_learning(database, dimensions, &args.command, worker_budget)?
        }
        command => {
            let store = open_source_store(database, dimensions, true)?;
            match command {
                SourceCommand::Get {
                    scope,
                    key,
                    revision,
                } => store.source_get(scope, key, revision.as_deref())?,
                SourceCommand::List {
                    scope,
                    limit,
                    after_key,
                } => store.source_list(scope, *limit, after_key.as_deref())?,
                SourceCommand::History {
                    scope,
                    key,
                    limit,
                    before_revision,
                } => store.source_history(scope, key, *limit, *before_revision)?,
                SourceCommand::Cite {
                    scope,
                    key,
                    revision,
                    start_byte,
                    end_byte,
                } => store.source_cite(scope, key, revision, *start_byte, *end_byte)?,
                SourceCommand::State { scope, key } => store.source_state(scope, key)?,
                SourceCommand::DeletePreview { scope, key } => {
                    store.source_delete_preview(scope, key)?
                }
                SourceCommand::Claims(args) => match &args.command {
                    SourceClaimsCommand::List {
                        scope,
                        limit,
                        include_inactive,
                    } => store.source_claim_list(scope, *limit, *include_inactive)?,
                    SourceClaimsCommand::Get { scope, claim_id } => {
                        store.source_claim_get(scope, claim_id)?
                    }
                },
                SourceCommand::Import { .. }
                | SourceCommand::Withdraw(_)
                | SourceCommand::Restore(_)
                | SourceCommand::DeleteApply { .. }
                | SourceCommand::Learning(_) => unreachable!("source writes handled above"),
            }
        }
    };
    // JSON escaping is required even without --json: source content is not
    // trusted terminal markup and may contain embedded control characters.
    emit(&outcome, true)
}

fn open_source_store(database: &Path, dimensions: usize, read_only: bool) -> Result<Store> {
    if read_only {
        Store::open_existing(database, dimensions).map_err(|_| {
            anyhow::anyhow!(
                "source database is unavailable or incompatible; initialise the selected database with a compatible Moon binary"
            )
        })
    } else {
        Store::open(database, dimensions)
            .map_err(|_| anyhow::anyhow!("source database could not be opened or migrated"))
    }
}

fn run_source_learning(
    database: &Path,
    dimensions: usize,
    command: &SourceLearningCommand,
    worker_budget: Option<WorkerBudget>,
) -> Result<serde_json::Value> {
    match command {
        SourceLearningCommand::Submit {
            allow_model_review,
            scope,
            job_id,
            lease_token,
            input,
        } => {
            let payload = read_source_input(input)?;
            let input =
                serde_json::from_str::<moon::source_learning::SourceProposalInput>(&payload)
                    .map_err(|_| {
                        anyhow::anyhow!("source proposal must match the versioned JSON schema")
                    })?;
            input.validate()?;
            let mut store = open_source_store(database, dimensions, false)?;
            store.source_learning_submit_for_review(
                scope,
                job_id,
                lease_token,
                input,
                *allow_model_review,
            )
        }
        SourceLearningCommand::Prepare {
            scope,
            key,
            max_bytes,
            lease_ms,
            preview,
        } => {
            let mut store = open_source_store(database, dimensions, *preview)?;
            if let Some(policy) = worker_budget {
                store.set_worker_budget(policy);
            }
            store.source_learning_prepare(&moon::source_learning::SourcePrepareRequest {
                scope: scope.clone(),
                key: key.clone(),
                max_bytes: *max_bytes,
                lease_ms: *lease_ms,
                preview: *preview,
            })
        }
        SourceLearningCommand::Status {
            scope,
            job_id,
            limit,
        } => {
            let store = open_source_store(database, dimensions, true)?;
            store.source_learning_status(scope, job_id.as_deref(), *limit)
        }
        command => {
            let mut store = open_source_store(database, dimensions, false)?;
            match command {
                SourceLearningCommand::Accept {
                    scope,
                    job_id,
                    expected_result_hash,
                    yes: _,
                } => store.source_learning_accept(scope, job_id, expected_result_hash),
                SourceLearningCommand::Reject {
                    scope,
                    job_id,
                    expected_result_hash,
                    reason,
                } => store.source_learning_reject(scope, job_id, expected_result_hash, reason),
                SourceLearningCommand::Fail {
                    scope,
                    job_id,
                    lease_token,
                    error_code,
                } => store.source_learning_fail(scope, job_id, lease_token, error_code),
                SourceLearningCommand::Retry { scope, job_id } => {
                    store.source_learning_retry(scope, job_id)
                }
                SourceLearningCommand::Prepare { .. }
                | SourceLearningCommand::Submit { .. }
                | SourceLearningCommand::Status { .. } => {
                    unreachable!("source preparation, submission and inspection handled above")
                }
            }
        }
    }
}

fn run_topic(
    database: &Path,
    dimensions: usize,
    args: &TopicArgs,
    worker_budget: Option<WorkerBudget>,
) -> Result<()> {
    use moon::topics::{TopicInput, TopicPrepareRequest, TopicProposalInput};
    let open = |read_only| {
        open_source_store(database, dimensions, read_only)
        .map_err(|_| anyhow::anyhow!("topic database is unavailable or incompatible; initialise the selected database with a compatible Moon binary"))
    };
    let input_text = |path: &Path| {
        read_source_input(path).map_err(|_| {
            anyhow::anyhow!("topic input must be bounded UTF-8 JSON from stdin or a regular file")
        })
    };
    let outcome = match &args.command {
        TopicCommand::Put {
            scope,
            input,
            expected_generation,
        } => {
            let input: TopicInput = serde_json::from_str(&input_text(input)?).map_err(|_| {
                anyhow::anyhow!("topic definition must match the versioned JSON schema")
            })?;
            input.validate()?;
            open(false)?.topic_put(scope, input, *expected_generation)?
        }
        TopicCommand::Submit {
            allow_model_review,
            scope,
            job_id,
            lease_token,
            input,
        } => {
            let input: TopicProposalInput =
                serde_json::from_str(&input_text(input)?).map_err(|_| {
                    anyhow::anyhow!("topic proposal must match the versioned JSON schema")
                })?;
            input.validate()?;
            open(false)?.topic_submit_for_review(
                scope,
                job_id,
                lease_token,
                input,
                *allow_model_review,
            )?
        }
        TopicCommand::Prepare {
            scope,
            key,
            max_bytes,
            lease_ms,
            preview,
        } => {
            let mut store = open(*preview)?;
            if let Some(policy) = worker_budget {
                store.set_worker_budget(policy);
            }
            store.topic_prepare(&TopicPrepareRequest {
                scope: scope.clone(),
                key: key.clone(),
                max_bytes: *max_bytes,
                lease_ms: *lease_ms,
                preview: *preview,
            })?
        }
        TopicCommand::Get { scope, key } => open(true)?.topic_get(scope, key)?,
        TopicCommand::List { scope, limit } => open(true)?.topic_list(scope, *limit)?,
        TopicCommand::History { scope, key, limit } => {
            open(true)?.topic_history(scope, key, *limit)?
        }
        TopicCommand::Status {
            scope,
            job_id,
            limit,
        } => open(true)?.topic_status(scope, job_id.as_deref(), *limit)?,
        TopicCommand::Accept {
            scope,
            job_id,
            expected_result_hash,
            yes: _,
        } => open(false)?.topic_accept(scope, job_id, expected_result_hash)?,
        TopicCommand::Reject {
            scope,
            job_id,
            expected_result_hash,
            reason,
        } => open(false)?.topic_reject(scope, job_id, expected_result_hash, reason)?,
        TopicCommand::Fail {
            scope,
            job_id,
            lease_token,
            error_code,
        } => open(false)?.topic_fail(scope, job_id, lease_token, error_code)?,
        TopicCommand::Retry { scope, job_id } => open(false)?.topic_retry(scope, job_id)?,
    };
    emit(&outcome, true)
}

fn read_source_input(path: &Path) -> Result<String> {
    fn read(reader: impl Read) -> Result<String> {
        let mut bytes = Vec::new();
        reader
            .take(MAX_INPUT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| anyhow::anyhow!("source input could not be read"))?;
        if bytes.len() as u64 > MAX_INPUT_BYTES {
            anyhow::bail!("source input exceeds the maximum JSON request size");
        }
        String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("source input must be UTF-8 JSON"))
    }
    if path == Path::new("-") {
        return read(io::stdin().lock());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK avoids hanging while opening a FIFO; metadata is checked
        // on the opened descriptor to close the stat/open race for file type.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if fs::symlink_metadata(path)
        .map_err(|_| anyhow::anyhow!("source input file could not be inspected"))?
        .file_type()
        .is_symlink()
    {
        anyhow::bail!("source input must be a regular file, not a symbolic link");
    }
    let file = options
        .open(path)
        .map_err(|_| anyhow::anyhow!("source input file could not be opened"))?;
    let metadata = file
        .metadata()
        .map_err(|_| anyhow::anyhow!("source input file could not be inspected"))?;
    if !metadata.is_file() {
        anyhow::bail!("source input must be a regular file");
    }
    read(file)
}

fn run_update(home: &Path, dimensions: usize, json: bool, args: &UpdateArgs) -> Result<()> {
    // Recovery must remain available offline and when a partial installation
    // would fail ordinary release preflight or appear already up to date.
    if moon::update::has_incomplete_update(home)? {
        if args.check || args.dry_run {
            return emit(
                &serde_json::json!({
                    "ok": true,
                    "changed": false,
                    "recovery_required": true,
                    "status": "recovery_required",
                }),
                json,
            );
        }
        if !args.yes {
            if json || !io::stdin().is_terminal() {
                return moon::update::fail(
                    "authorization_required",
                    "recovering an interrupted update non-interactively requires --yes",
                );
            }
            print!("Recover the interrupted Moon update and restart OpenClaw? [y/N] ");
            io::stdout().flush()?;
            let mut response = String::new();
            io::stdin().read_line(&mut response)?;
            if !matches!(response.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                return moon::update::fail(
                    "update_cancelled",
                    "recovery cancelled before mutation",
                );
            }
        }
        let context = moon::update::ApplyContext {
            home: home.to_path_buf(),
            dimensions,
            identity: moon::version::VersionInfo::current_for_home(home)?,
            openclaw: moon::update::inspect_openclaw_config()?,
            skill_path: moon::update::default_skill_path()?,
            allow_downgrade: args.allow_downgrade,
        };
        let openclaw = moon::update::SystemOpenClaw::discover()?;
        let recovered = moon::update::recover_pending_update(&context, &openclaw)?;
        return emit(
            &serde_json::json!({
                "ok": true,
                "changed": recovered,
                "recovered": recovered,
                "retry_required": true,
                "message": "Recovery checked; run the canonical moon update command again to check or apply a release.",
            }),
            json,
        );
    }
    let client = moon::update::ReleaseClient::production()?;
    let release = client.fetch_release(args.version.as_deref())?;
    let check =
        moon::update::check_for_update(home, dimensions, args.version.as_deref(), &release)?;
    if args.check {
        return emit(&check, json);
    }

    let identity = moon::version::VersionInfo::current_for_home(home)?;
    let context = moon::update::ApplyContext {
        home: home.to_path_buf(),
        dimensions,
        identity,
        openclaw: moon::update::inspect_openclaw_config()?,
        skill_path: moon::update::default_skill_path()?,
        allow_downgrade: args.allow_downgrade,
    };
    let asset = release.asset_for_current_target()?;
    let archive = client.fetch_archive(&release, asset)?;
    let openclaw = moon::update::SystemOpenClaw::discover()?;
    let plan = moon::update::preflight_update(&context, &release, &archive, &openclaw)?;
    if args.dry_run {
        return emit(
            &serde_json::json!({
                "ok": true,
                "changed": false,
                "dry_run": true,
                "check": check,
                "plan": plan,
                "archive_verified": true,
            }),
            json,
        );
    }

    if !args.yes {
        if json || !io::stdin().is_terminal() {
            return moon::update::fail(
                "authorization_required",
                "applying an update non-interactively requires --yes",
            );
        }
        println!("{}", serde_json::to_string_pretty(&plan)?);
        print!("Apply this Moon update? [y/N] ");
        io::stdout().flush()?;
        let mut response = String::new();
        io::stdin().read_line(&mut response)?;
        if !matches!(response.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return moon::update::fail("update_cancelled", "update cancelled before mutation");
        }
    }

    let result = moon::update::apply_update(&context, &release, &archive, &openclaw)?;
    emit(&result, json)
}

fn resolve_home(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    let executable_name = env::current_exe().ok().and_then(|path| {
        path.file_stem()
            .and_then(|value| value.to_str())
            .map(str::to_owned)
    });
    let runtime_name = default_runtime_name(executable_name.as_deref());
    dirs::home_dir()
        .map(|home| home.join(runtime_name))
        .ok_or_else(|| anyhow::anyhow!("home directory could not be resolved"))
}

fn default_runtime_name(_executable_name: Option<&str>) -> &'static str {
    ".moon"
}

fn expand_tilde(value: &str) -> Result<PathBuf> {
    if value == "~" {
        return dirs::home_dir().ok_or_else(|| anyhow::anyhow!("home directory unavailable"));
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return dirs::home_dir()
            .map(|home| home.join(rest))
            .ok_or_else(|| anyhow::anyhow!("home directory unavailable"));
    }
    Ok(PathBuf::from(value))
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DistillProposalPayload {
    content: String,
    evidence_quote: String,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum DistillBatchPayload {
    Array(Vec<DistillBatchProposal>),
    Object { memories: Vec<DistillBatchProposal> },
}

fn read_distill_proposals() -> Result<Vec<DistillBatchProposal>> {
    let payload: DistillBatchPayload =
        serde_json::from_str(&read_bounded_stdin("distillation batch")?)
            .context("distillation batch must be valid JSON")?;
    let proposals = match payload {
        DistillBatchPayload::Array(proposals) => proposals,
        DistillBatchPayload::Object { memories } => memories,
    };
    anyhow::ensure!(
        proposals.len() <= 32,
        "distillation batch may contain at most 32 proposals"
    );
    Ok(proposals)
}

fn read_explicit_content(content: Option<String>, file: Option<&Path>) -> Result<String> {
    match (content, file) {
        (Some(content), None) if !content.trim().is_empty() => {
            if content.len() as u64 > MAX_INPUT_BYTES {
                anyhow::bail!("content exceeds the maximum size of {MAX_INPUT_BYTES} bytes");
            }
            Ok(content)
        }
        (Some(_), None) => anyhow::bail!("content must not be empty"),
        (None, Some(path)) => read_bounded_text(path),
        (None, None) => read_bounded_stdin("content"),
        (Some(_), Some(_)) => unreachable!("clap rejects conflicting content inputs"),
    }
}

fn read_weekly_decision() -> Result<serde_json::Value> {
    serde_json::from_str(&read_bounded_stdin("weekly review")?)
        .map_err(|_| anyhow::anyhow!("invalid weekly review payload"))
}

fn read_bounded_stdin(label: &str) -> Result<String> {
    let mut input = io::stdin().take(MAX_INPUT_BYTES + 1);
    let mut value = String::new();
    input
        .read_to_string(&mut value)
        .with_context(|| format!("failed to read {label} from stdin"))?;
    if value.len() as u64 > MAX_INPUT_BYTES {
        anyhow::bail!("{label} exceeds the maximum size of {MAX_INPUT_BYTES} bytes");
    }
    if value.trim().is_empty() {
        anyhow::bail!("{label} must not be empty");
    }
    Ok(value)
}

fn read_bounded_text(path: &Path) -> Result<String> {
    let metadata =
        fs::metadata(path).with_context(|| format!("failed to inspect {}", path.display()))?;
    if metadata.len() > MAX_INPUT_BYTES {
        anyhow::bail!(
            "{} exceeds the maximum input size of {MAX_INPUT_BYTES} bytes",
            path.display()
        );
    }
    fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))
}

fn ingest_paths(path: &Path, recursive: bool) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    if !path.is_dir() {
        anyhow::bail!("ingest path does not exist: {}", path.display());
    }
    if !recursive {
        anyhow::bail!("directory ingestion requires --recursive");
    }
    let mut paths = WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| {
                    ["md", "txt", "jsonl"]
                        .iter()
                        .any(|ext| value.eq_ignore_ascii_case(ext))
                })
        })
        .map(|entry| entry.into_path())
        .collect::<Vec<_>>();
    paths.sort();
    Ok(paths)
}

fn document_from_path(
    path: &Path,
    kind: &str,
    scope: &str,
    explicit_title: Option<String>,
) -> Result<IngestDocument> {
    let canonical = path
        .canonicalize()
        .with_context(|| format!("failed to resolve {}", path.display()))?;
    let content = read_bounded_text(&canonical)?;
    let metadata = fs::metadata(&canonical)?;
    let modified_at_ms = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);
    let title = explicit_title.or_else(|| {
        canonical
            .file_stem()
            .and_then(|value| value.to_str())
            .map(ToString::to_string)
    });
    Ok(IngestDocument {
        source_uri: format!("file://{}", canonical.display()),
        source_kind: kind.to_string(),
        scope: scope.to_string(),
        title,
        content,
        modified_at_ms,
        metadata_json: serde_json::json!({"path": canonical}).to_string(),
    })
}

fn build_provider(
    args: &ProviderArgs,
    dimensions: usize,
    home: &Path,
) -> Result<Box<dyn EmbeddingProvider>> {
    match args.provider.trim().to_ascii_lowercase().as_str() {
        "hash" | "offline" => Ok(Box::new(HashEmbedding::new(dimensions))),
        "local" | "multilingual" => Ok(Box::new(LocalEmbedding::new(
            &home.join("models/fastembed"),
            dimensions,
        )?)),
        unknown => anyhow::bail!("unknown embedding provider `{unknown}`"),
    }
}

fn emit(value: &impl Serialize, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(value)?);
    } else {
        println!("{}", serde_json::to_string_pretty(value)?);
    }
    Ok(())
}

fn percentile(sorted: &[f64], percentile: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f64 * percentile).round() as usize;
    sorted[index]
}

fn current_time_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn since_timestamp_ms(value: &str) -> Result<i64> {
    let value = value.trim();
    let (number, multiplier) = if let Some(number) = value.strip_suffix('d') {
        (number, 86_400_000i64)
    } else if let Some(number) = value.strip_suffix('h') {
        (number, 3_600_000i64)
    } else if let Some(number) = value.strip_suffix('m') {
        (number, 60_000i64)
    } else if let Some(number) = value.strip_suffix('s') {
        (number, 1_000i64)
    } else {
        anyhow::bail!("duration must use a d, h, m, or s suffix (for example 7d or 12h)");
    };
    let amount = number
        .parse::<i64>()
        .context("duration must start with a positive whole number")?;
    if amount <= 0 {
        anyhow::bail!("duration must be greater than zero");
    }
    let duration_ms = amount
        .checked_mul(multiplier)
        .context("duration is too large")?;
    Ok(current_time_ms().saturating_sub(duration_ms))
}

#[cfg(test)]
mod tests {
    use super::default_runtime_name;

    #[test]
    fn installed_moon_uses_the_production_runtime_name() {
        assert_eq!(default_runtime_name(Some("moon")), ".moon");
        assert_eq!(default_runtime_name(Some("renamed-moon")), ".moon");
        assert_eq!(default_runtime_name(None), ".moon");
    }
}
