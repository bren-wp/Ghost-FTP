// Ghost FTP by Brendigo
use crate::{db::Db, transfer::TransferStatus, AppState};
use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveTime, TimeZone};
use futures::{stream::FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tauri::{AppHandle, Manager, State};

pub(crate) const KEY: &str = "nativeTransferScheduleV1";
pub(crate) const EXECUTION_KEY_PREFIX: &str = "nativeTransferExecutionV1:";
const MAX_JOBS: usize = 128;
const MAX_IN_FLIGHT_ADMISSIONS: usize = 8;

fn legacy_job_id() -> String {
    "legacy".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Schedule {
    mode: String,
    date: String,
    time: String,
    transfer_id: Option<String>,
    armed: bool,
    last_run_at: i64,
    #[serde(default)]
    repeat_completed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    #[serde(default = "legacy_job_id")]
    id: String,
    config: Schedule,
    revision: u64,
    outcome: String,
    #[serde(default)]
    bound_session: Option<String>,
    #[serde(default)]
    last_execution: Option<ExecutionReceipt>,
}

// This identifies a scheduler admission, not a transfer worker or a verified
// network result. History survives schedule deletion and subsequent runs.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ExecutionReceipt {
    id: String,
    job_id: String,
    transfer_id: String,
    due_at: i64,
    outcome: String,
}

impl ExecutionReceipt {
    fn key(&self) -> String {
        format!("{EXECUTION_KEY_PREFIX}{}", self.id)
    }

    fn change(&self, prior: Option<&Self>) -> Result<(String, Option<String>, String)> {
        let expected = prior
            .filter(|old| old.id == self.id)
            .map(serde_json::to_string)
            .transpose()?;
        Ok((self.key(), expected, serde_json::to_string(self)?))
    }
}

fn record_execution(record: &mut Record, transfer_id: &str, due: i64) {
    record.last_execution = Some(ExecutionReceipt {
        id: uuid::Uuid::new_v4().to_string(),
        job_id: record.id.clone(),
        transfer_id: transfer_id.into(),
        due_at: due,
        outcome: record.outcome.clone(),
    });
}

fn update_execution_outcome(record: &mut Record) {
    if let Some(execution) = &mut record.last_execution {
        execution.outcome.clone_from(&record.outcome);
    }
}

impl Schedule {
    fn calendar(&self) -> Result<(NaiveDate, NaiveTime)> {
        anyhow::ensure!(
            matches!(self.mode.as_str(), "off" | "once" | "daily" | "weekly"),
            "invalid schedule mode"
        );
        let date = NaiveDate::parse_from_str(&self.date, "%Y-%m-%d")?;
        let time = NaiveTime::parse_from_str(&self.time, "%H:%M")?;
        anyhow::ensure!(
            date.format("%Y-%m-%d").to_string() == self.date
                && time.format("%H:%M").to_string() == self.time
                && self.last_run_at >= 0,
            "invalid schedule date, clock or occurrence marker"
        );
        anyhow::ensure!(
            self.transfer_id
                .as_ref()
                .is_none_or(|id| !id.is_empty() && id.len() <= 128),
            "invalid scheduled transfer id"
        );
        anyhow::ensure!(
            !self.armed || (self.mode != "off" && self.transfer_id.is_some()),
            "armed schedule requires a transfer and a mode"
        );
        Ok((date, time))
    }

    // IPC callers supply a calendar choice, not authorization to replay a
    // consumed occurrence. Use the native clock at the point of arming.
    fn prepare_save<T: TimeZone>(&mut self, now: DateTime<T>) -> Result<()> {
        let (date, time) = self.calendar()?;
        if !self.armed {
            return Ok(());
        }
        let marker = now.timestamp_millis();
        anyhow::ensure!(marker >= 0, "Invalid system clock");
        if self.mode == "once" {
            let due = now
                .timezone()
                .from_local_datetime(&date.and_time(time))
                .earliest()
                .context("Choose a valid future date and time")?;
            anyhow::ensure!(
                due.timestamp_millis() > marker,
                "Choose a valid future date and time"
            );
        }
        self.last_run_at = marker;
        Ok(())
    }

    fn due<T: TimeZone>(&self, now: DateTime<T>) -> Result<Option<i64>> {
        let (start, time) = self.calendar()?;
        if !self.armed || self.mode == "off" {
            return Ok(None);
        }
        let zone = now.timezone();
        let resolve = |day: NaiveDate| {
            zone.from_local_datetime(&day.and_time(time))
                .earliest()
                .map(|date| date.timestamp_millis())
        };
        let today = now.date_naive();
        let days = (today - start).num_days();
        if days < 0 {
            return Ok(None);
        }
        let offsets = match self.mode.as_str() {
            "once" => [days as u64, days as u64],
            "daily" => [0, 1],
            "weekly" => {
                let back = (today.weekday().num_days_from_monday() + 7
                    - start.weekday().num_days_from_monday())
                    % 7;
                [u64::from(back), u64::from(back) + 7]
            }
            _ => return Ok(None),
        };
        for offset in offsets {
            if let Some(day) = today.checked_sub_days(Days::new(offset)) {
                if day >= start {
                    if let Some(due) = resolve(day) {
                        if due <= now.timestamp_millis() && due > self.last_run_at {
                            return Ok(Some(due));
                        }
                    }
                }
            }
        }
        Ok(None)
    }
}

// Stari pojedinačni zapis učitavamo bez gubitka podataka. Prvi uspješni
// CAS zapis pretvara ga u kolekciju, bez dodatne migracijske transakcije.
#[derive(Deserialize)]
#[serde(untagged)]
enum StoredSchedules {
    Single(Box<Record>),
    Multiple(Vec<Record>),
}

fn read_records(db: &Db) -> Result<(Option<String>, Vec<Record>)> {
    let raw = db.scheduler_record(KEY)?;
    let records = match raw.as_deref() {
        Some(value) => match serde_json::from_str::<StoredSchedules>(value)? {
            StoredSchedules::Single(record) => vec![*record],
            StoredSchedules::Multiple(records) => records,
        },
        None => Vec::new(),
    };
    anyhow::ensure!(records.len() <= MAX_JOBS, "schedule limit exceeded");
    let mut ids = std::collections::HashSet::new();
    let mut targets = std::collections::HashSet::new();
    for record in &records {
        record.config.calendar()?;
        anyhow::ensure!(
            !record.id.is_empty() && ids.insert(&record.id),
            "invalid or duplicate schedule id"
        );
        if let Some(target) = &record.config.transfer_id {
            anyhow::ensure!(targets.insert(target), "duplicate scheduled transfer");
        }
    }
    Ok((raw, records))
}

// Svaki posao ima svoju reviziju. Promjene drugih poslova ne poništavaju
// dovršetak ovog posla; ponavljamo samo SQLite CAS, nikada mrežnu operaciju.
fn write_record(db: &Db, prior: Option<u64>, record: &Record) -> Result<bool> {
    for _ in 0..8 {
        let (raw, mut records) = read_records(db)?;
        let index = records.iter().position(|row| row.id == record.id);
        if index.map(|i| records[i].revision) != prior {
            return Ok(false);
        }
        if let Some(target) = &record.config.transfer_id {
            anyhow::ensure!(
                !records.iter().any(|row| {
                    row.id != record.id && row.config.transfer_id.as_ref() == Some(target)
                }),
                "This transfer already has a schedule; select the existing job"
            );
        }
        let receipt = if let Some(execution) = &record.last_execution {
            let previous = index.and_then(|i| records[i].last_execution.as_ref());
            if previous == Some(execution) {
                None
            } else {
                Some(execution.change(previous)?)
            }
        } else {
            None
        };
        match index {
            Some(i) => records[i] = record.clone(),
            None => {
                anyhow::ensure!(records.len() < MAX_JOBS, "schedule limit reached");
                records.push(record.clone());
            }
        }
        let next = serde_json::to_string(&records)?;
        let receipts: Vec<_> = receipt.into_iter().collect();
        if db.scheduler_compare_and_set_with_receipts(KEY, raw.as_deref(), &next, &receipts)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn next_revision(revision: u64) -> Result<u64> {
    revision
        .checked_add(1)
        .context("schedule revision exhausted")
}

// Pokreće se samo prije prvog izvršavanja rasporeda u novom procesu.
// Ne pokušavamo ponovno izvršiti nepoznatu mrežnu operaciju.
fn recover_interrupted_claims(db: &Db) -> Result<()> {
    for _ in 0..8 {
        let (raw, mut records) = read_records(db)?;
        let mut changed = false;
        let mut receipts = Vec::new();
        for record in &mut records {
            if record.outcome == "claimed" {
                record.revision = next_revision(record.revision)?;
                record.config.armed = false;
                record.outcome = "interrupted".into();
                let previous = record.last_execution.clone();
                update_execution_outcome(record);
                if let Some(execution) = &record.last_execution {
                    receipts.push(execution.change(previous.as_ref())?);
                }
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        let next = serde_json::to_string(&records)?;
        if db.scheduler_compare_and_set_with_receipts(KEY, raw.as_deref(), &next, &receipts)? {
            return Ok(());
        }
    }
    anyhow::bail!("Could not recover interrupted schedule claims")
}

fn ensure_editable(db: &Db, id: &str, expected_revision: u64) -> Result<()> {
    let (_, records) = read_records(db)?;
    let record = records
        .iter()
        .find(|record| record.id == id)
        .context("Schedule no longer exists")?;
    anyhow::ensure!(
        record.revision == expected_revision,
        "The schedule changed; reload it before saving"
    );
    anyhow::ensure!(
        record.outcome != "claimed",
        "Schedule admission is unresolved; check the transfer before editing"
    );
    Ok(())
}

// Zadržavamo prazan trajni zapis nakon brisanja zadnjeg rasporeda.
// Tako stari lokalni zapis više ne može biti ponovno uvezen.
#[derive(Serialize)]
pub struct ScheduleSnapshot {
    initialized: bool,
    jobs: Vec<Record>,
}

#[tauri::command]
pub async fn transfer_schedule_get(state: State<'_, AppState>) -> Result<ScheduleSnapshot, String> {
    read_records(&state.db)
        .map(|(raw, jobs)| ScheduleSnapshot {
            initialized: raw.is_some(),
            jobs,
        })
        .map_err(|_| "Could not read the native transfer schedules".into())
}

fn delete_record(db: &Db, id: &str, expected_revision: u64) -> Result<Vec<Record>> {
    for _ in 0..8 {
        let (raw, mut records) = read_records(db)?;
        let index = records
            .iter()
            .position(|record| record.id == id)
            .context("Schedule no longer exists")?;
        let record = &records[index];
        anyhow::ensure!(
            record.revision == expected_revision,
            "The schedule changed; reload it before deleting"
        );
        anyhow::ensure!(
            !record.config.armed && record.outcome != "claimed",
            "Cancel the schedule and resolve any pending admission before deleting"
        );
        records.remove(index);
        let next = serde_json::to_string(&records)?;
        if db.scheduler_compare_and_set(KEY, raw.as_deref(), &next)? {
            return Ok(records);
        }
    }
    anyhow::bail!("The schedules changed; reload them before deleting")
}

#[tauri::command]
pub async fn transfer_schedule_delete(
    job_id: String,
    expected_revision: u64,
    state: State<'_, AppState>,
) -> Result<Vec<Record>, String> {
    delete_record(&state.db, &job_id, expected_revision).map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn transfer_schedule_save(
    mut config: Schedule,
    expected_revision: Option<u64>,
    job_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Record, String> {
    config.calendar().map_err(|e| e.to_string())?;
    match (job_id.as_deref(), expected_revision) {
        (Some(id), Some(revision)) => {
            ensure_editable(&state.db, id, revision).map_err(|error| error.to_string())?;
        }
        (None, None) => {}
        _ => return Err("Invalid schedule revision".into()),
    }
    let mut bound_session = None;
    if config.armed {
        let id = config.transfer_id.as_deref().ok_or("Missing transfer")?;
        let target = state
            .transfers
            .get(id)
            .await
            .ok_or("Transfer no longer exists")?;
        if config.repeat_completed {
            if !matches!(
                target.status,
                TransferStatus::Done | TransferStatus::Error | TransferStatus::Canceled
            ) {
                return Err("Only terminal transfers can be scheduled for repetition".into());
            }
            bound_session = Some(
                state
                    .transfers
                    .validate_scheduled_repeat(id, &state.sessions)
                    .await
                    .map_err(|e| e.to_string())?,
            );
        } else {
            if !matches!(
                target.status,
                TransferStatus::Error | TransferStatus::Canceled
            ) {
                return Err("Only failed or canceled transfers can be scheduled for retry".into());
            }
            bound_session = Some(
                state
                    .transfers
                    .validate_scheduled_retry(id, &state.sessions)
                    .await
                    .map_err(|e| e.to_string())?,
            );
        }
    }
    // Recheck after asynchronous session validation: a one-shot occurrence
    // may have elapsed while waiting for the original connection.
    config
        .prepare_save(Local::now())
        .map_err(|error| error.to_string())?;
    let record = Record {
        id: job_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        config,
        revision: next_revision(expected_revision.unwrap_or(0)).map_err(|e| e.to_string())?,
        outcome: "saved".into(),
        bound_session,
        last_execution: None,
    };
    if !write_record(&state.db, expected_revision, &record).map_err(|e| e.to_string())? {
        return Err("The schedule changed; reload it before saving".into());
    }
    Ok(record)
}

async fn tick_job(app: &AppHandle, mut record: Record) -> Result<()> {
    let state = app.state::<AppState>();
    // Nepoznat ishod nakon pada zahtijeva izričitu korisničku odluku.
    if record.outcome == "claimed" {
        return Ok(());
    }
    let Some(due) = record.config.due(Local::now())? else {
        return Ok(());
    };
    // Održavanje i instalacija nadogradnje imaju prednost pred rasporedom.
    let Ok(_admission) = state.transfers.background_admission() else {
        return Ok(());
    };
    let id = record
        .config
        .transfer_id
        .clone()
        .context("missing target")?;
    let status = state.transfers.get(&id).await.map(|row| row.status);
    let retryable = matches!(
        status,
        Some(TransferStatus::Error | TransferStatus::Canceled)
    ) || (record.config.repeat_completed && status == Some(TransferStatus::Done));
    let active = matches!(
        status,
        Some(TransferStatus::Queued | TransferStatus::Transferring | TransferStatus::Paused)
    );

    // Prvo trajno bilježimo pokušaj, zatim šaljemo zahtjev. Prekid procesa
    // između ta dva koraka ostavlja nepoznat ishod, nikad automatski replay.
    let previous_revision = record.revision;
    record.revision = next_revision(previous_revision)?;
    record.config.last_run_at = due;
    if record.config.mode == "once" || (!retryable && !active) {
        record.config.armed = false;
    }
    record.outcome = if retryable {
        "claimed"
    } else if active {
        "alreadyActive"
    } else {
        "notRetryable"
    }
    .into();
    record_execution(&mut record, &id, due);
    if !write_record(&state.db, Some(previous_revision), &record)? || !retryable {
        return Ok(());
    }
    let claimed_revision = record.revision;
    let result = if record.config.repeat_completed {
        if let Some(session_id) = record.bound_session.as_deref() {
            state
                .transfers
                .scheduled_repeat(&id, app, &state.sessions, session_id)
                .await
                .map_err(|e| e.to_string())
        } else {
            Err("Original connection binding is missing".into())
        }
    } else if let Some(session_id) = record.bound_session.as_deref() {
        state
            .transfers
            .scheduled_retry(&id, app, &state.sessions, session_id)
            .await
            .map_err(|e| e.to_string())
    } else {
        Err("Original connection binding is missing".into())
    };
    finish_admission(&mut record, result.is_ok())?;
    // Noviji korisnički unos ne smije biti prepisan starim dovršetkom.
    let _ = write_record(&state.db, Some(claimed_revision), &record)?;
    Ok(())
}

// A failed admission may have partially changed local state. Stop the job
// rather than automatically trying again at the next calendar occurrence.
fn finish_admission(record: &mut Record, admitted: bool) -> Result<()> {
    record.revision = next_revision(record.revision)?;
    if !admitted {
        record.config.armed = false;
    }
    record.outcome = if admitted { "queued" } else { "failed" }.into();
    update_execution_outcome(record);
    Ok(())
}

fn select_due_jobs<T: TimeZone>(
    records: Vec<Record>,
    in_flight: &HashSet<String>,
    now: DateTime<T>,
    limit: usize,
) -> Vec<Record> {
    records
        .into_iter()
        .filter(|record| {
            record.outcome != "claimed"
                && !in_flight.contains(&record.id)
                && record
                    .config
                    .due(now.clone())
                    .is_ok_and(|due| due.is_some())
        })
        .take(limit)
        .collect()
}

pub async fn run(app: AppHandle) {
    let mut timer = tokio::time::interval(std::time::Duration::from_secs(10));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut recovered = false;
    let mut in_flight = HashSet::new();
    let mut pending = FuturesUnordered::new();
    loop {
        tokio::select! {
            _ = timer.tick() => {
                let state = app.state::<AppState>();
                if !recovered {
                    if recover_interrupted_claims(&state.db).is_err() {
                        tracing::warn!("Interrupted schedule recovery failed; dispatch remains blocked");
                        continue;
                    }
                    recovered = true;
                }
                let capacity = MAX_IN_FLIGHT_ADMISSIONS.saturating_sub(in_flight.len());
                if capacity == 0 {
                    continue;
                }
                match read_records(&state.db) {
                    Ok((_, records)) => {
                        for record in select_due_jobs(records, &in_flight, Local::now(), capacity) {
                            in_flight.insert(record.id.clone());
                            let app = app.clone();
                            pending.push(async move {
                                let id = record.id.clone();
                                (id, tick_job(&app, record).await)
                            });
                        }
                    }
                    Err(_) => tracing::warn!("Native transfer schedules could not be loaded"),
                }
            }
            Some((id, result)) = pending.next(), if !pending.is_empty() => {
                in_flight.remove(&id);
                if result.is_err() {
                    tracing::warn!("Native transfer schedule could not be processed");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn schedule(mode: &str) -> Schedule {
        Schedule {
            mode: mode.into(),
            date: "2026-12-01".into(),
            time: "13:00".into(),
            transfer_id: Some("saved-transfer".into()),
            armed: true,
            last_run_at: 0,
            repeat_completed: false,
        }
    }

    #[test]
    fn native_calendar_respects_anchor_and_consumed_occurrence() {
        let zone = FixedOffset::east_opt(3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 12, 3, 15, 0, 0).unwrap();
        let mut daily = schedule("daily");
        let due = daily.due(now).unwrap().unwrap();
        assert_eq!(
            due,
            zone.with_ymd_and_hms(2026, 12, 3, 13, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        daily.last_run_at = due;
        assert_eq!(daily.due(now).unwrap(), None);
        let once = schedule("once");
        assert_eq!(
            once.due(now).unwrap(),
            Some(
                zone.with_ymd_and_hms(2026, 12, 1, 13, 0, 0)
                    .unwrap()
                    .timestamp_millis()
            )
        );
    }

    #[test]
    fn native_arming_ignores_client_occurrence_marker() {
        let zone = FixedOffset::east_opt(3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 12, 3, 15, 0, 0).unwrap();
        for marker in [0, i64::MAX] {
            let mut daily = schedule("daily");
            daily.last_run_at = marker;
            daily.prepare_save(now).unwrap();
            assert_eq!(daily.last_run_at, now.timestamp_millis());
            assert_eq!(daily.due(now).unwrap(), None);
            let tomorrow = zone.with_ymd_and_hms(2026, 12, 4, 13, 0, 0).unwrap();
            assert_eq!(
                daily.due(tomorrow).unwrap(),
                Some(tomorrow.timestamp_millis())
            );
        }
    }

    #[test]
    fn native_arming_rejects_elapsed_one_shot_but_retains_disarmed_history() {
        let zone = FixedOffset::east_opt(3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 12, 1, 13, 0, 0).unwrap();
        let mut once = schedule("once");
        once.last_run_at = 123;
        assert!(once.prepare_save(now).is_err());
        assert_eq!(once.last_run_at, 123);

        once.armed = false;
        once.prepare_save(now).unwrap();
        assert_eq!(once.last_run_at, 123);

        once.armed = true;
        once.date = "2026-12-02".into();
        once.prepare_save(now).unwrap();
        assert_eq!(once.last_run_at, now.timestamp_millis());
        assert_eq!(once.due(now).unwrap(), None);
        let tomorrow = zone.with_ymd_and_hms(2026, 12, 2, 13, 0, 0).unwrap();
        assert_eq!(
            once.due(tomorrow).unwrap(),
            Some(tomorrow.timestamp_millis())
        );
    }

    fn job(id: &str, target: &str) -> Record {
        let mut config = schedule("daily");
        config.transfer_id = Some(target.into());
        Record {
            id: id.into(),
            config,
            revision: 1,
            outcome: "saved".into(),
            bound_session: None,
            last_execution: None,
        }
    }

    #[test]
    fn due_batch_excludes_in_flight_claimed_and_future_jobs() {
        let zone = FixedOffset::east_opt(3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 12, 3, 15, 0, 0).unwrap();
        let mut claimed = job("claimed", "transfer-b");
        claimed.outcome = "claimed".into();
        let mut future = job("future", "transfer-c");
        future.config.date = "2026-12-04".into();
        let mut disabled = job("disabled", "transfer-d");
        disabled.config.armed = false;
        let records = vec![
            job("running", "transfer-a"),
            claimed,
            future,
            disabled,
            job("ready-a", "transfer-e"),
            job("ready-b", "transfer-f"),
        ];
        let in_flight = HashSet::from(["running".to_string()]);
        let selected = select_due_jobs(records.clone(), &in_flight, now, 1);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].id, "ready-a");
        let selected = select_due_jobs(records.clone(), &in_flight, now, 8);
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[1].id, "ready-b");
        assert!(select_due_jobs(records, &in_flight, now, 0).is_empty());
    }

    #[test]
    fn failed_admission_disarms_both_retry_modes_and_preserves_marker() {
        for repeat in [false, true] {
            let db = Db::open_in_memory().unwrap();
            let mut record = job("first", "transfer-a");
            record.config.repeat_completed = repeat;
            record.config.last_run_at = 123;
            record.outcome = "claimed".into();
            assert!(write_record(&db, None, &record).unwrap());
            finish_admission(&mut record, false).unwrap();
            assert!(write_record(&db, Some(1), &record).unwrap());
            let (_, rows) = read_records(&db).unwrap();
            assert_eq!(rows[0].revision, 2);
            assert_eq!(rows[0].outcome, "failed");
            assert_eq!(rows[0].config.last_run_at, 123);
            assert!(!rows[0].config.armed);
            assert!(rows[0].config.due(Local::now()).unwrap().is_none());
        }
    }

    #[test]
    fn successful_admission_preserves_recurring_armed_state() {
        let mut record = job("first", "transfer-a");
        finish_admission(&mut record, true).unwrap();
        assert_eq!(record.outcome, "queued");
        assert!(record.config.armed);
        assert_eq!(record.revision, 2);
    }

    #[test]
    fn stale_schedule_claim_cannot_overwrite_newer_record() {
        let db = Db::open_in_memory().unwrap();
        let mut first = job("first", "transfer-a");
        assert!(write_record(&db, None, &first).unwrap());
        assert!(!write_record(&db, None, &first).unwrap());
        first.revision = 2;
        first.outcome = "claimed".into();
        assert!(write_record(&db, Some(1), &first).unwrap());
        assert!(!write_record(&db, Some(1), &first).unwrap());
        assert_eq!(read_records(&db).unwrap().1[0].outcome, "claimed");
    }

    #[test]
    fn jobs_have_independent_revisions_and_reject_duplicate_targets() {
        let db = Db::open_in_memory().unwrap();
        let mut first = job("first", "transfer-a");
        let mut second = job("second", "transfer-b");
        assert!(write_record(&db, None, &first).unwrap());
        assert!(write_record(&db, None, &second).unwrap());
        assert!(write_record(&db, None, &job("duplicate", "transfer-a")).is_err());
        first.revision = 2;
        first.outcome = "claimed".into();
        assert!(write_record(&db, Some(1), &first).unwrap());
        second.revision = 2;
        second.config.armed = false;
        assert!(write_record(&db, Some(1), &second).unwrap());
        first.revision = 3;
        first.outcome = "queued".into();
        assert!(write_record(&db, Some(2), &first).unwrap());
        let (_, records) = read_records(&db).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].outcome, "queued");
        assert!(!records[1].config.armed);
    }

    #[test]
    fn inactive_job_deletion_preserves_other_jobs_and_empty_native_marker() {
        let db = Db::open_in_memory().unwrap();
        let mut first = job("first", "transfer-a");
        let mut second = job("second", "transfer-b");
        assert!(write_record(&db, None, &first).unwrap());
        assert!(write_record(&db, None, &second).unwrap());
        assert!(delete_record(&db, "first", 1).is_err());
        first.config.armed = false;
        first.revision = 2;
        assert!(write_record(&db, Some(1), &first).unwrap());
        assert!(delete_record(&db, "first", 1).is_err());
        let remaining = delete_record(&db, "first", 2).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "second");

        second.config.armed = false;
        second.revision = 2;
        second.outcome = "claimed".into();
        assert!(write_record(&db, Some(1), &second).unwrap());
        assert!(delete_record(&db, "second", 2).is_err());
        second.revision = 3;
        second.outcome = "failed".into();
        assert!(write_record(&db, Some(2), &second).unwrap());
        assert!(delete_record(&db, "second", 3).unwrap().is_empty());
        let (raw, jobs) = read_records(&db).unwrap();
        assert!(jobs.is_empty());
        assert_eq!(raw.as_deref(), Some("[]"));
        assert!(!write_record(&db, Some(3), &second).unwrap());
    }

    #[test]
    fn persisted_claim_survives_database_reopen_and_blocks_stale_writer() {
        let directory =
            std::env::temp_dir().join(format!("ghostftp-scheduler-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("ghostftp.db");
        {
            let db = Db::open(&path).unwrap();
            let mut legacy = serde_json::to_value(job("legacy", "transfer-a")).unwrap();
            legacy.as_object_mut().unwrap().remove("id");
            db.settings_set(KEY, &legacy.to_string()).unwrap();
            let (_, records) = read_records(&db).unwrap();
            assert_eq!(records[0].id, "legacy");
            let mut record = records[0].clone();
            record.revision = 2;
            record.config.last_run_at = 1_798_000_000_000;
            record.outcome = "claimed".into();
            assert!(write_record(&db, Some(1), &record).unwrap());
            assert!(write_record(&db, None, &job("second", "transfer-b")).unwrap());
        }
        {
            let db = Db::open(&path).unwrap();
            let (_, records) = read_records(&db).unwrap();
            assert_eq!(records.len(), 2);
            let record = &records[0];
            assert_eq!(record.revision, 2);
            assert_eq!(record.outcome, "claimed");
            assert_eq!(record.config.last_run_at, 1_798_000_000_000);
            assert!(!write_record(&db, Some(1), record).unwrap());
            assert_eq!(records[1].id, "second");
            assert!(ensure_editable(&db, "legacy", 2).is_err());
            recover_interrupted_claims(&db).unwrap();
            let (_, recovered) = read_records(&db).unwrap();
            assert_eq!(recovered[0].revision, 3);
            assert_eq!(recovered[0].outcome, "interrupted");
            assert!(!recovered[0].config.armed);
            assert_eq!(recovered[0].config.last_run_at, 1_798_000_000_000);
            assert_eq!(
                recovered[0].config.transfer_id.as_deref(),
                Some("transfer-a")
            );
            assert!(recovered[0].config.due(Local::now()).unwrap().is_none());
            assert_eq!(recovered[1].revision, 1);
            assert!(recovered[1].config.armed);
            assert!(ensure_editable(&db, "legacy", 2).is_err());
            assert!(ensure_editable(&db, "legacy", 3).is_ok());
            recover_interrupted_claims(&db).unwrap();
            assert_eq!(read_records(&db).unwrap().1[0].revision, 3);
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn execution_receipts_are_distinct_and_survive_job_deletion() {
        let db = Db::open_in_memory().unwrap();
        let mut record = job("first", "transfer-a");
        assert!(write_record(&db, None, &record).unwrap());
        record.revision = 2;
        record.outcome = "claimed".into();
        record.config.last_run_at = 123;
        record_execution(&mut record, "transfer-a", 123);
        let first = record.last_execution.clone().unwrap();
        assert!(write_record(&db, Some(1), &record).unwrap());
        finish_admission(&mut record, true).unwrap();
        assert!(write_record(&db, Some(2), &record).unwrap());
        record.revision = 4;
        record.outcome = "claimed".into();
        record.config.last_run_at = 456;
        record_execution(&mut record, "transfer-a", 456);
        let second = record.last_execution.clone().unwrap();
        assert_ne!(first.id, second.id);
        assert!(write_record(&db, Some(3), &record).unwrap());
        finish_admission(&mut record, false).unwrap();
        assert!(write_record(&db, Some(4), &record).unwrap());
        assert!(delete_record(&db, "first", 5).unwrap().is_empty());
        for (receipt, outcome) in [(first, "queued"), (second, "failed")] {
            let raw = db.scheduler_record(&receipt.key()).unwrap().unwrap();
            let saved: ExecutionReceipt = serde_json::from_str(&raw).unwrap();
            assert_eq!(saved.id, receipt.id);
            assert_eq!(saved.outcome, outcome);
            assert_eq!(saved.due_at, receipt.due_at);
        }
    }

    #[test]
    fn interrupted_execution_receipt_survives_reopen_without_replay() {
        let directory =
            std::env::temp_dir().join(format!("ghostftp-execution-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("ghostftp.db");
        let receipt = {
            let db = Db::open(&path).unwrap();
            let mut record = job("first", "transfer-a");
            assert!(write_record(&db, None, &record).unwrap());
            record.revision = 2;
            record.outcome = "claimed".into();
            record.config.last_run_at = 123;
            record_execution(&mut record, "transfer-a", 123);
            assert!(write_record(&db, Some(1), &record).unwrap());
            record.last_execution.unwrap()
        };
        {
            let db = Db::open(&path).unwrap();
            recover_interrupted_claims(&db).unwrap();
            let (_, rows) = read_records(&db).unwrap();
            assert!(!rows[0].config.armed);
            assert_eq!(rows[0].last_execution.as_ref().unwrap().id, receipt.id);
            let raw = db.scheduler_record(&receipt.key()).unwrap().unwrap();
            let saved: ExecutionReceipt = serde_json::from_str(&raw).unwrap();
            assert_eq!(saved.outcome, "interrupted");
            recover_interrupted_claims(&db).unwrap();
            assert_eq!(db.scheduler_record(&receipt.key()).unwrap(), Some(raw));
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn conflicting_receipt_rolls_back_schedule_claim() {
        let db = Db::open_in_memory().unwrap();
        let mut record = job("first", "transfer-a");
        assert!(write_record(&db, None, &record).unwrap());
        let before = db.scheduler_record(KEY).unwrap();
        record.revision = 2;
        record.outcome = "claimed".into();
        record.config.last_run_at = 123;
        record_execution(&mut record, "transfer-a", 123);
        let key = record.last_execution.as_ref().unwrap().key();
        db.settings_set(&key, "conflicting receipt").unwrap();
        assert!(write_record(&db, Some(1), &record).is_err());
        assert_eq!(db.scheduler_record(KEY).unwrap(), before);
        assert_eq!(
            db.scheduler_record(&key).unwrap().as_deref(),
            Some("conflicting receipt")
        );
    }
}
