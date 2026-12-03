// Ghost FTP by Brendigo
use crate::{db::Db, transfer::TransferStatus, AppState};
use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

pub(crate) const KEY: &str = "nativeTransferScheduleV1";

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
    config: Schedule,
    revision: u64,
    outcome: String,
    #[serde(default)]
    bound_session: Option<String>,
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

fn read_record(db: &Db) -> Result<Option<(String, Record)>> {
    db.scheduler_record(KEY)?
        .map(|raw| {
            let record: Record = serde_json::from_str(&raw)?;
            record.config.calendar()?;
            Ok((raw, record))
        })
        .transpose()
}

fn write_record(db: &Db, prior: Option<&str>, record: &Record) -> Result<bool> {
    db.scheduler_compare_and_set(KEY, prior, &serde_json::to_string(record)?)
}

fn next_revision(revision: u64) -> Result<u64> {
    revision
        .checked_add(1)
        .context("schedule revision exhausted")
}

#[tauri::command]
pub async fn transfer_schedule_get(state: State<'_, AppState>) -> Result<Option<Record>, String> {
    read_record(&state.db)
        .map(|value| value.map(|(_, record)| record))
        .map_err(|_| "Could not read the native transfer schedule".into())
}

#[tauri::command]
pub async fn transfer_schedule_save(
    config: Schedule,
    expected_revision: Option<u64>,
    state: State<'_, AppState>,
) -> Result<Record, String> {
    config.calendar().map_err(|e| e.to_string())?;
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
        } else if !matches!(
            target.status,
            TransferStatus::Error | TransferStatus::Canceled
        ) {
            return Err("Only failed or canceled transfers can be scheduled for retry".into());
        }
    }
    let prior = read_record(&state.db).map_err(|_| "Could not read the saved schedule")?;
    if prior.as_ref().map(|(_, record)| record.revision) != expected_revision {
        return Err("The schedule changed; reload it before saving".into());
    }
    let record = Record {
        config,
        revision: next_revision(expected_revision.unwrap_or(0)).map_err(|e| e.to_string())?,
        outcome: "saved".into(),
        bound_session,
    };
    if !write_record(
        &state.db,
        prior.as_ref().map(|(raw, _)| raw.as_str()),
        &record,
    )
    .map_err(|_| "Could not persist the native transfer schedule")?
    {
        return Err("The schedule changed; reload it before saving".into());
    }
    Ok(record)
}

async fn tick(app: &AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    let Some((raw, mut record)) = read_record(&state.db)? else {
        return Ok(());
    };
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
    record.revision = next_revision(record.revision)?;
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
    if !write_record(&state.db, Some(&raw), &record)? || !retryable {
        return Ok(());
    }
    let claimed = serde_json::to_string(&record)?;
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
    } else {
        crate::commands::transfer_retry(id, app.clone(), app.state::<AppState>()).await
    };
    if result.is_err() && record.config.repeat_completed {
        record.config.armed = false;
    }
    record.revision = next_revision(record.revision)?;
    record.outcome = if result.is_ok() { "queued" } else { "failed" }.into();
    // Noviji korisnički unos ne smije biti prepisan starim dovršetkom.
    let _ = write_record(&state.db, Some(&claimed), &record)?;
    Ok(())
}

pub async fn run(app: AppHandle) {
    let mut timer = tokio::time::interval(std::time::Duration::from_secs(10));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        timer.tick().await;
        if tick(&app).await.is_err() {
            tracing::warn!("Native transfer schedule could not be processed");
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
    fn stale_schedule_claim_cannot_overwrite_newer_record() {
        let db = Db::open_in_memory().unwrap();
        let mut first = Record {
            config: schedule("daily"),
            revision: 1,
            outcome: "saved".into(),
            bound_session: None,
        };
        assert!(write_record(&db, None, &first).unwrap());
        assert!(!write_record(&db, None, &first).unwrap());
        let (raw, _) = read_record(&db).unwrap().unwrap();
        first.revision = 2;
        first.outcome = "claimed".into();
        assert!(write_record(&db, Some(&raw), &first).unwrap());
        assert!(!write_record(&db, Some(&raw), &first).unwrap());
        assert_eq!(read_record(&db).unwrap().unwrap().1.outcome, "claimed");
    }

    #[test]
    fn persisted_claim_survives_database_reopen_and_blocks_stale_writer() {
        let directory =
            std::env::temp_dir().join(format!("ghostftp-scheduler-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("ghostftp.db");
        let prior;
        {
            let db = Db::open(&path).unwrap();
            let mut record = Record {
                config: schedule("daily"),
                revision: 1,
                outcome: "saved".into(),
                bound_session: None,
            };
            assert!(write_record(&db, None, &record).unwrap());
            prior = read_record(&db).unwrap().unwrap().0;
            record.revision = 2;
            record.config.last_run_at = 1_798_000_000_000;
            record.outcome = "claimed".into();
            assert!(write_record(&db, Some(&prior), &record).unwrap());
        }
        {
            let db = Db::open(&path).unwrap();
            let (_, record) = read_record(&db).unwrap().unwrap();
            assert_eq!(record.revision, 2);
            assert_eq!(record.outcome, "claimed");
            assert_eq!(record.config.last_run_at, 1_798_000_000_000);
            assert!(!write_record(&db, Some(&prior), &record).unwrap());
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
