use crate::engine::WorkflowRef;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU64,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Schedule {
    Once {
        at_utc_ms: u64,
    },
    Interval {
        anchor_utc_ms: u64,
        every_ms: NonZeroU64,
    },
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleSpec {
    pub id: String,
    pub workflow: WorkflowRef,
    pub priority: i16,
    pub when: Schedule,
    pub enabled: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OccurrenceKey {
    pub schedule_id: String,
    pub due_utc_ms: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OccurrenceState {
    Queued,
    Running,
    ReviewRequired,
    Finished,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimedOccurrence {
    pub key: OccurrenceKey,
    pub workflow: WorkflowRef,
    pub priority: i16,
    pub state: OccurrenceState,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleRecord {
    spec: ScheduleSpec,
    next_due: u64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerSnapshot {
    version: u16,
    schedules: Vec<ScheduleRecord>,
    occurrences: Vec<ClaimedOccurrence>,
}
#[derive(Clone, Default)]
pub struct Scheduler {
    schedules: BTreeMap<String, ScheduleRecord>,
    occurrences: BTreeMap<OccurrenceKey, ClaimedOccurrence>,
}
#[derive(Debug, thiserror::Error)]
#[error("{code}")]
pub struct ScheduleError {
    pub code: &'static str,
}
impl Scheduler {
    pub fn add(&mut self, spec: ScheduleSpec) -> Result<(), ScheduleError> {
        if !crate::workflow::valid_id(&spec.id)
            || !crate::workflow::valid_id(&spec.workflow.id)
            || spec.workflow.revision_id <= 0
            || self.schedules.len() >= 128
            || self.schedules.contains_key(&spec.id)
        {
            return Err(ScheduleError {
                code: "invalid_schedule",
            });
        }
        let next_due = match spec.when {
            Schedule::Once { at_utc_ms } => at_utc_ms,
            Schedule::Interval {
                anchor_utc_ms,
                every_ms,
            } => {
                if every_ms.get() < 1000 {
                    return Err(ScheduleError {
                        code: "interval_too_short",
                    });
                }
                anchor_utc_ms
            }
        };
        self.schedules
            .insert(spec.id.clone(), ScheduleRecord { spec, next_due });
        Ok(())
    }
    pub fn remove(&mut self, id: &str) {
        self.schedules.remove(id);
    }
    /// Commit snapshot atomically before dispatch; the storage adapter enforces the unique occurrence key.
    pub fn claim_due(
        &mut self,
        now_utc_ms: u64,
        capacity: usize,
    ) -> Result<Vec<ClaimedOccurrence>, ScheduleError> {
        let mut staged = self.clone();
        let claimed = staged.claim_due_inner(now_utc_ms, capacity)?;
        *self = staged;
        Ok(claimed)
    }
    pub fn claim_due_transactional(
        &mut self,
        now_utc_ms: u64,
        capacity: usize,
        persist: impl FnOnce(&SchedulerSnapshot) -> Result<(), ScheduleError>,
    ) -> Result<Vec<ClaimedOccurrence>, ScheduleError> {
        let mut staged = self.clone();
        let claimed = staged.claim_due_inner(now_utc_ms, capacity)?;
        persist(&staged.snapshot())?;
        *self = staged;
        Ok(claimed)
    }
    fn claim_due_inner(
        &mut self,
        now_utc_ms: u64,
        capacity: usize,
    ) -> Result<Vec<ClaimedOccurrence>, ScheduleError> {
        let active = self
            .occurrences
            .values()
            .filter(|item| item.state != OccurrenceState::Finished)
            .count();
        let room = capacity.min(128).min(128usize.saturating_sub(active));
        if room == 0 {
            return Ok(vec![]);
        }
        let mut due: Vec<_> = self
            .schedules
            .values()
            .filter(|record| record.spec.enabled && record.next_due <= now_utc_ms)
            .cloned()
            .collect();
        let aged = |record: &ScheduleRecord| {
            i64::from(record.spec.priority)
                + ((now_utc_ms - record.next_due) / 60_000).min(i32::MAX as u64) as i64
        };
        due.sort_by(|a, b| {
            aged(b)
                .cmp(&aged(a))
                .then(a.next_due.cmp(&b.next_due))
                .then(a.spec.id.cmp(&b.spec.id))
        });
        let mut claimed = vec![];
        for mut record in due.into_iter().take(room) {
            let key = OccurrenceKey {
                schedule_id: record.spec.id.clone(),
                due_utc_ms: record.next_due,
            };
            if self.occurrences.contains_key(&key) {
                return Err(ScheduleError {
                    code: "duplicate_occurrence",
                });
            }
            match record.spec.when {
                Schedule::Once { .. } => record.spec.enabled = false,
                Schedule::Interval {
                    anchor_utc_ms,
                    every_ms,
                } => {
                    let ticks = now_utc_ms
                        .checked_sub(anchor_utc_ms)
                        .and_then(|elapsed| (elapsed / every_ms).checked_add(1))
                        .ok_or(ScheduleError {
                            code: "schedule_time_overflow",
                        })?;
                    record.next_due = ticks
                        .checked_mul(every_ms.get())
                        .and_then(|delta| anchor_utc_ms.checked_add(delta))
                        .ok_or(ScheduleError {
                            code: "schedule_time_overflow",
                        })?;
                }
            }
            let item = ClaimedOccurrence {
                key: key.clone(),
                workflow: record.spec.workflow.clone(),
                priority: record.spec.priority,
                state: OccurrenceState::Queued,
            };
            self.schedules.insert(record.spec.id.clone(), record);
            self.occurrences.insert(key, item.clone());
            claimed.push(item);
        }
        let finished: Vec<_> = self
            .occurrences
            .iter()
            .filter(|(_, item)| item.state == OccurrenceState::Finished)
            .map(|(key, _)| key.clone())
            .collect();
        for key in finished.iter().take(finished.len().saturating_sub(1024)) {
            self.occurrences.remove(key);
        }
        Ok(claimed)
    }
    pub fn mark_running(&mut self, key: &OccurrenceKey) -> Result<(), ScheduleError> {
        let occurrence = self.occurrences.get_mut(key).ok_or(ScheduleError {
            code: "unknown_occurrence",
        })?;
        if occurrence.state != OccurrenceState::Queued {
            return Err(ScheduleError {
                code: "occurrence_not_queued",
            });
        }
        occurrence.state = OccurrenceState::Running;
        Ok(())
    }
    pub fn finish(&mut self, key: &OccurrenceKey) -> Result<(), ScheduleError> {
        let occurrence = self.occurrences.get_mut(key).ok_or(ScheduleError {
            code: "unknown_occurrence",
        })?;
        if occurrence.state == OccurrenceState::ReviewRequired {
            return Err(ScheduleError {
                code: "review_required",
            });
        }
        occurrence.state = OccurrenceState::Finished;
        Ok(())
    }
    pub fn pending(&self) -> Vec<ClaimedOccurrence> {
        let mut items: Vec<_> = self
            .occurrences
            .values()
            .filter(|item| item.state == OccurrenceState::Queued)
            .cloned()
            .collect();
        items.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then(a.key.due_utc_ms.cmp(&b.key.due_utc_ms))
                .then(a.key.cmp(&b.key))
        });
        items
    }
    pub fn snapshot(&self) -> SchedulerSnapshot {
        SchedulerSnapshot {
            version: 1,
            schedules: self.schedules.values().cloned().collect(),
            occurrences: self.occurrences.values().cloned().collect(),
        }
    }
    pub fn restore(snapshot: SchedulerSnapshot) -> Result<Self, ScheduleError> {
        if snapshot.version != 1
            || snapshot.schedules.len() > 128
            || snapshot.occurrences.len() > 1152
        {
            return Err(ScheduleError {
                code: "invalid_scheduler_snapshot",
            });
        }
        let mut scheduler = Self::default();
        for record in snapshot.schedules {
            scheduler.add(record.spec.clone())?;
            let first = scheduler.schedules[&record.spec.id].next_due;
            if record.next_due < first {
                return Err(ScheduleError {
                    code: "invalid_schedule_cursor",
                });
            }
            if let Schedule::Interval {
                anchor_utc_ms,
                every_ms,
            } = record.spec.when
                && (record.next_due - anchor_utc_ms) % every_ms != 0
            {
                return Err(ScheduleError {
                    code: "invalid_schedule_cursor",
                });
            }
            scheduler.schedules.insert(record.spec.id.clone(), record);
        }
        let mut keys = BTreeSet::new();
        let mut active = 0;
        for mut item in snapshot.occurrences {
            if !crate::workflow::valid_id(&item.key.schedule_id)
                || !crate::workflow::valid_id(&item.workflow.id)
                || item.workflow.revision_id <= 0
                || !keys.insert(item.key.clone())
            {
                return Err(ScheduleError {
                    code: "invalid_occurrence",
                });
            }
            if item.state == OccurrenceState::Running {
                item.state = OccurrenceState::ReviewRequired;
            }
            if item.state != OccurrenceState::Finished {
                active += 1;
            }
            scheduler.occurrences.insert(item.key.clone(), item);
        }
        if active > 128 {
            return Err(ScheduleError {
                code: "queue_limit",
            });
        }
        Ok(scheduler)
    }
    pub fn resolve_review(&mut self, key: &OccurrenceKey) -> Result<(), ScheduleError> {
        let item = self.occurrences.get_mut(key).ok_or(ScheduleError {
            code: "unknown_occurrence",
        })?;
        if item.state != OccurrenceState::ReviewRequired {
            return Err(ScheduleError {
                code: "review_not_required",
            });
        }
        item.state = OccurrenceState::Finished;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn interval() -> ScheduleSpec {
        ScheduleSpec {
            id: "schedule".into(),
            workflow: WorkflowRef {
                id: "workflow".into(),
                revision_id: 1,
            },
            priority: 0,
            when: Schedule::Interval {
                anchor_utc_ms: 1000,
                every_ms: NonZeroU64::new(1000).unwrap(),
            },
            enabled: true,
        }
    }
    #[test]
    fn failed_claim_batch_does_not_partially_advance() {
        let mut scheduler = Scheduler::default();
        let mut once = interval();
        once.id = "first".into();
        once.priority = 100;
        once.when = Schedule::Once { at_utc_ms: 0 };
        scheduler.add(once).unwrap();
        scheduler.add(interval()).unwrap();
        assert!(scheduler.claim_due(u64::MAX, 2).is_err());
        assert!(scheduler.pending().is_empty());
        assert_eq!(scheduler.claim_due(0, 1).unwrap().len(), 1);
    }
    #[test]
    fn missed_intervals_coalesce_without_duplicate_restart() {
        let mut scheduler = Scheduler::default();
        scheduler.add(interval()).unwrap();
        let claimed = scheduler.claim_due(10_500, 16).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].key.due_utc_ms, 1000);
        let mut restored = Scheduler::restore(
            serde_json::from_slice(&serde_json::to_vec(&scheduler.snapshot()).unwrap()).unwrap(),
        )
        .unwrap();
        assert!(restored.claim_due(10_500, 16).unwrap().is_empty());
        assert_eq!(restored.claim_due(11_000, 16).unwrap().len(), 1);
    }
    #[test]
    fn interrupted_occurrences_require_review() {
        let mut scheduler = Scheduler::default();
        scheduler.add(interval()).unwrap();
        let key = scheduler.claim_due(1000, 1).unwrap().pop().unwrap().key;
        scheduler.mark_running(&key).unwrap();
        let restored = Scheduler::restore(scheduler.snapshot()).unwrap();
        assert_eq!(
            restored.occurrences[&key].state,
            OccurrenceState::ReviewRequired
        );
        assert!(restored.pending().is_empty());
    }
    #[test]
    fn full_queue_does_not_advance_the_schedule() {
        let mut scheduler = Scheduler::default();
        scheduler.add(interval()).unwrap();
        assert!(scheduler.claim_due(1000, 0).unwrap().is_empty());
        assert_eq!(scheduler.claim_due(1000, 1).unwrap().len(), 1);
    }
}
