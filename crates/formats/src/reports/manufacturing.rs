use std::fmt::Write as _;

use jacaplan_core::{
    Plan,
    engineering::{
        builds::BuildId,
        gates::{DecisionResult, GateDecision},
        manufacturing::{Finding, Manifest},
    },
    project_records::AcceptedException,
};

use super::{row, spreadsheet_text};

pub(super) fn csv(plan: &Plan) -> String {
    let mut out = String::new();
    row(
        &mut out,
        [
            "Handover",
            "Index",
            "Configuration ID",
            "Configuration revision",
            "Build ID",
            "Item",
            "Owner or approver",
            "Date",
            "Status",
            "Evidence and revisions",
            "Rationale or scope",
        ],
    );
    let graph = &plan.engineering;
    for &id in graph.handovers().keys() {
        let Some(index) = graph.manufacturing_index(plan, id) else {
            continue;
        };
        let mut write_index = |scope: &str,
                               title: &str,
                               manifest: &Manifest,
                               build: Option<BuildId>,
                               findings: &[Finding],
                               review: Option<&GateDecision>| {
            let configuration = manifest.id.0.to_string();
            let build = build.map(|id| id.0.to_string()).unwrap_or_default();
            let mut write =
                |item: &str, person: &str, date: &str, status: &str, links: &str, notes: &str| {
                    row(
                        &mut out,
                        [
                            title,
                            scope,
                            &configuration,
                            &manifest.revision,
                            &build,
                            item,
                            person,
                            date,
                            status,
                            links,
                            notes,
                        ]
                        .map(spreadsheet_text),
                    );
                };
            if let Some(review) = review {
                let (status, follow_up) = match &review.result {
                    DecisionResult::Proceed => ("Approved", None),
                    DecisionResult::ProceedWithExceptions { .. } => {
                        ("Approved with exceptions", None)
                    }
                    DecisionResult::Hold { follow_up } => ("On hold", Some(follow_up)),
                    DecisionResult::Rework { follow_up } => ("Rework", Some(follow_up)),
                };
                let mut notes = review.rationale.clone();
                if let Some(follow_up) = follow_up {
                    let tasks = task_ids(&follow_up.tasks);
                    let _ = write!(notes, "\n{}\nTasks {tasks}", follow_up.description);
                }
                write(
                    "Review decision",
                    &review.decided_by,
                    &review.recorded.to_rfc3339(),
                    status,
                    "",
                    &notes,
                );
            } else {
                let status = if index.requires_review {
                    "Review required"
                } else {
                    "Current approval"
                };
                write("Current handover", "", "", status, "", "");
            }
            if let Some(release) = &manifest.release {
                let date = release.released.to_string();
                write(
                    &manifest.title,
                    &release.released_by,
                    &date,
                    "Configuration released",
                    "",
                    "",
                );
                for (name, entry) in &release.entries {
                    let (status, source) = match &entry.source {
                        Some(source) => {
                            let status = if manifest.unavailable.contains(name) {
                                "Evidence unavailable"
                            } else {
                                "Pinned reference · access unverified"
                            };
                            (
                                status,
                                format!(
                                    "{} · {} · {}",
                                    source.title,
                                    source
                                        .reference
                                        .revision
                                        .as_deref()
                                        .unwrap_or("Revision missing"),
                                    source.reference.url
                                ),
                            )
                        }
                        None => ("Evidence missing", String::new()),
                    };
                    write(name, "", &date, status, &source, "");
                    if let Some(exception) = release.exceptions.get(name) {
                        write(
                            name,
                            &exception.approved_by,
                            &date,
                            "Configuration exception",
                            "",
                            &exception_notes(exception),
                        );
                    }
                }
            } else {
                write(&manifest.title, "", "", "Configuration unreleased", "", "");
            }
            for finding in findings {
                let mut links = String::new();
                for source in &finding.basis.artefacts {
                    let status = if finding.unavailable_sources.contains(&source.id) {
                        "Evidence unavailable"
                    } else {
                        "Access unverified"
                    };
                    let _ = writeln!(
                        links,
                        "{} · {} · {status} · {}",
                        source.title,
                        source.revision.as_deref().unwrap_or("Revision missing"),
                        source.url
                    );
                }
                if let Some(verification) = finding.basis.verification {
                    let identify = |id: Option<u32>| {
                        id.map_or_else(|| "unrecorded".into(), |id| id.to_string())
                    };
                    let _ = writeln!(
                        links,
                        "Requirement revision {} · verification result {} · applicability review {}",
                        verification.scope.requirement.0,
                        identify(verification.result.map(|id| id.0)),
                        identify(verification.review.map(|id| id.0))
                    );
                }
                for source in &finding.verification_evidence {
                    let status = if source
                        .observation
                        .is_some_and(|observation| !observation.available)
                    {
                        "Unavailable"
                    } else {
                        "Access unverified"
                    };
                    let _ = writeln!(links, "{} · {status} · {}", source.label, source.url);
                }
                let mut notes = finding.reason.clone();
                if let Some(assessment) = &finding.assessment {
                    let _ = write!(
                        notes,
                        "\nAssessment by {} on {} · {}",
                        assessment.reviewer, assessment.recorded, assessment.rationale
                    );
                }
                let date = finding
                    .assessment
                    .as_ref()
                    .map(|assessment| assessment.recorded.to_string())
                    .unwrap_or_default();
                write(
                    &finding.title,
                    &finding.owner,
                    &date,
                    finding.state.label(),
                    links.trim_end(),
                    &notes,
                );
                if let Some(review) = review
                    && let DecisionResult::ProceedWithExceptions { exceptions } = &review.result
                    && let Some(exception) = exceptions.get(&finding.id)
                {
                    write(
                        &finding.title,
                        &exception.approved_by,
                        &review.recorded.to_rfc3339(),
                        "Accepted handover exception",
                        "",
                        &exception_notes(exception),
                    );
                }
            }
        };
        write_index(
            "Current",
            &index.title,
            &index.current,
            index.build,
            &index.findings,
            None,
        );
        for (number, review) in index.history.iter().enumerate() {
            write_index(
                &format!("Review {}", number + 1),
                &review.decision.reviewed.title,
                &review.configuration,
                review.build,
                &review.findings,
                Some(&review.decision),
            );
        }
    }
    out
}

fn task_ids(tasks: &std::collections::BTreeSet<jacaplan_core::TaskId>) -> String {
    tasks
        .iter()
        .map(|task| task.0.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn exception_notes(exception: &AcceptedException) -> String {
    format!(
        "{}\nTasks {}",
        exception.description,
        task_ids(&exception.tasks)
    )
}
