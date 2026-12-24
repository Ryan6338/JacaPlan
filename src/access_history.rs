//! Remembers a project as it was at each of your last visits, so you can review
//! what changed in each period since then.

use crate::{App, menu};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Local};
use eframe::egui::{CollapsingHeader, Context, Id, Modal, ScrollArea};
use jacaplan_core::Session;
use jacaplan_formats::plan_diff::{self, Change, Identity, Kind};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Previous visits shown in the summary; one more (this visit) is kept on disk.
const VISITS: usize = 3;

/// A visit's time and its copy on disk; the copy is only read when the summary opens.
pub(super) struct Visit {
    at: SystemTime,
    path: PathBuf,
}

/// Records this visit to the project named by `key` and returns up to the
/// last three earlier visits, oldest first.
pub(super) fn record(root: &Path, key: &[u8], session: &Session) -> Vec<Visit> {
    let directory = root.join(URL_SAFE_NO_PAD.encode(Sha256::digest(key)));
    record_in(&directory, session, SystemTime::now()).unwrap_or_else(|error| {
        eprintln!("Could not record the project visit: {error}");
        Vec::new()
    })
}

fn record_in(directory: &Path, session: &Session, now: SystemTime) -> io::Result<Vec<Visit>> {
    let snapshot =
        jacaplan_formats::NativeSnapshot::from_session(session).map_err(io::Error::other)?;
    fs::create_dir_all(directory)?;
    // Keep this file in place. Removing it could let a later window lock a
    // different inode while another window still holds the original lock.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(".visits.lock"))?;
    lock.lock()?;
    let mut saved: Vec<(u64, PathBuf)> = fs::read_dir(directory)?
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let millis = path.file_stem()?.to_str()?.parse().ok()?;
            jacaplan_formats::is_native_path(&path).then_some((millis, path))
        })
        .collect();
    saved.sort();
    let now_millis = now
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    // Two opens within the same millisecond must not overwrite the copy
    // that is about to become the previous visit.
    let now_millis = saved.last().map_or(now_millis, |(last, _)| {
        now_millis.max(u128::from(*last) + 1)
    });
    let file = directory.join(format!(
        "{now_millis}.{}",
        jacaplan_formats::NATIVE_EXTENSION
    ));
    // Private: shared projects can hold data other local users should not read.
    jacaplan_formats::atomic::private(&file, snapshot.bytes())?;
    let keep_from = saved.len().saturating_sub(VISITS);
    for (_, old) in &saved[..keep_from] {
        // Pruning is best effort. A failed removal is retried on the next visit.
        let _ = fs::remove_file(old);
    }
    Ok(saved
        .drain(keep_from..)
        .filter_map(|(millis, path)| {
            Some(Visit {
                at: UNIX_EPOCH.checked_add(Duration::from_millis(millis))?,
                path,
            })
        })
        .collect())
}

struct Period {
    title: String,
    changes: Vec<Change>,
}

pub(super) struct VisitSummary(Vec<Period>);

impl VisitSummary {
    pub(super) fn new(visits: &[Visit], current: &Session) -> Self {
        let when = |at: SystemTime| {
            DateTime::<Local>::from(at)
                .format("%-d %b %Y %H:%M")
                .to_string()
        };
        // Copies another window has pruned, or this build cannot read, are left out.
        let loaded: Vec<_> = visits
            .iter()
            .filter_map(|visit| {
                Some((
                    visit.at,
                    jacaplan_formats::open_native_session(&visit.path).ok()?,
                ))
            })
            .collect();
        let ends = loaded.iter().skip(1).map(|(at, plan)| (when(*at), plan));
        let periods = loaded
            .iter()
            .zip(ends.chain([("now".to_owned(), current)]))
            .map(|((start, earlier), (end, plan))| Period {
                title: format!("{} → {end}", when(*start)),
                changes: plan_diff::compare_sessions(earlier, plan, Identity::SharedIds),
            })
            .collect::<Vec<_>>();
        Self(periods.into_iter().rev().collect())
    }
}

fn tally(changes: &[Change]) -> String {
    if changes.is_empty() {
        return "no changes".into();
    }
    if matches!(
        changes,
        [Change {
            entity: plan_diff::Entity::Project,
            ..
        }]
    ) {
        return "changes outside the compared fields".into();
    }
    [Kind::Added, Kind::Removed, Kind::Changed]
        .into_iter()
        .map(|kind| {
            (
                kind,
                changes.iter().filter(|change| change.kind == kind).count(),
            )
        })
        .filter(|(_, count)| *count > 0)
        .map(|(kind, count)| format!("{count} {}", kind.label().to_lowercase()))
        .collect::<Vec<_>>()
        .join(", ")
}

impl App {
    pub(super) fn show_visit_summary(&mut self, ctx: &Context) {
        let Some(summary) = &self.visit_summary else {
            return;
        };
        let response = Modal::new(Id::new("changes-since-last-visits")).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading("Changes since your last visits");
            ui.weak("Each period runs from one of your visits to the next. The newest is first.");
            ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for (index, period) in summary.0.iter().enumerate() {
                    let header = format!("{} · {}", period.title, tally(&period.changes));
                    CollapsingHeader::new(header)
                        .id_salt(("visit-period", index))
                        .default_open(index == 0)
                        .show(ui, |ui| {
                            for change in &period.changes {
                                ui.label(format!(
                                    "{} · {} · {}",
                                    change.kind.label(),
                                    change.entity.label(),
                                    change
                                        .after
                                        .as_ref()
                                        .or(change.before.as_ref())
                                        .map_or("—", String::as_str),
                                ));
                                if change.kind != Kind::Changed {
                                    continue;
                                }
                                for field in change
                                    .fields
                                    .iter()
                                    .filter(|field| field.before != field.after)
                                {
                                    ui.weak(format!(
                                        "    {}: {} → {}",
                                        field.field,
                                        field.before.as_deref().unwrap_or("—"),
                                        field.after.as_deref().unwrap_or("—"),
                                    ));
                                }
                            }
                        });
                }
            });
            menu::command(ui, "Close", true).clicked()
        });
        if response.inner || response.should_close() {
            self.visit_summary = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use jacaplan_core::Plan;

    fn snapshots(directory: &Path) -> Vec<PathBuf> {
        fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| jacaplan_formats::is_native_path(path))
            .collect()
    }

    #[test]
    fn simultaneous_visits_keep_distinct_snapshots_and_ordered_history() {
        use std::sync::Barrier;
        let directory = tempfile::tempdir().unwrap();
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let ready = Barrier::new(3);
        let path = directory.path();
        let at = UNIX_EPOCH + Duration::from_secs(1_000);
        let mut counts = std::thread::scope(|scope| {
            let threads: Vec<_> = ["First", "Second", "Third"]
                .into_iter()
                .map(|name| {
                    let ready = &ready;
                    scope.spawn(move || {
                        let session = Session::new(Plan::new(name, start)).unwrap();
                        ready.wait();
                        record_in(path, &session, at).unwrap().len()
                    })
                })
                .collect();
            threads
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect::<Vec<_>>()
        });
        counts.sort();
        assert_eq!(counts, [0, 1, 2]);
        let current = Session::new(Plan::new("Current", start)).unwrap();
        let previous = record_in(path, &current, at).unwrap();
        assert!(previous.windows(2).all(|pair| pair[0].at < pair[1].at));
        let mut names = previous
            .iter()
            .map(|v| jacaplan_formats::open_native(&v.path).unwrap().name)
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["First", "Second", "Third"]);
        assert_eq!(snapshots(path).len(), VISITS + 1);
    }

    #[test]
    fn rapid_reopens_preserve_the_previous_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let at = UNIX_EPOCH + Duration::from_secs(1_000);
        let mut plan = Plan::new("Before", NaiveDate::from_ymd_opt(2026, 1, 5).unwrap());
        assert!(
            record_in(directory.path(), &Session::new(plan.clone()).unwrap(), at)
                .unwrap()
                .is_empty()
        );
        plan.name = "After".into();
        let visits = record_in(directory.path(), &Session::new(plan.clone()).unwrap(), at).unwrap();
        assert_eq!(visits.len(), 1);
        assert_eq!(
            jacaplan_formats::open_native(&visits[0].path).unwrap().name,
            "Before"
        );
        assert_eq!(snapshots(directory.path()).len(), 2);
    }

    #[test]
    fn keeps_the_last_three_visits_and_returns_the_earlier_ones() {
        let directory = tempfile::tempdir().unwrap();
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let mut earlier = Vec::new();
        for visit in 0..5_u64 {
            let plan = Plan::new(format!("Visit {visit}"), start);
            let at = UNIX_EPOCH + Duration::from_secs(1_000 + visit);
            earlier =
                record_in(directory.path(), &Session::new(plan.clone()).unwrap(), at).unwrap();
        }
        let name = |visit: &Visit| jacaplan_formats::open_native(&visit.path).unwrap().name;
        let names: Vec<_> = earlier.iter().map(name).collect();
        assert_eq!(names, ["Visit 1", "Visit 2", "Visit 3"]);
        assert_eq!(snapshots(directory.path()).len(), VISITS + 1);

        let summary = VisitSummary::new(
            &earlier,
            &Session::new(Plan::new("Visit 4", start)).unwrap(),
        );
        assert_eq!(summary.0.len(), 3);
        assert!(summary.0[0].title.ends_with("→ now"));

        // Another window pruned copies this one still lists, or is about to prune.
        fs::remove_file(&earlier[0].path).unwrap();
        assert_eq!(
            VisitSummary::new(
                &earlier,
                &Session::new(Plan::new("Visit 4", start)).unwrap()
            )
            .0
            .len(),
            2
        );
        let at = UNIX_EPOCH + Duration::from_secs(2_000);
        let later = record_in(
            directory.path(),
            &Session::new(Plan::new("Visit 5", start)).unwrap(),
            at,
        )
        .unwrap();
        assert_eq!(later.len(), VISITS);
    }
}
