use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use jacaplan_core::{
    Command, TaskId,
    backlog::ItemId,
    engineering::{
        ArtefactId, Endpoint,
        github::{self, Change, Edit, Observation, Reference, Repository, Unavailable},
    },
};
use jacaplan_formats::{NativeSnapshot, open_native_session_snapshot};
use serde::{Deserialize, Serialize};

const REVIEW_LIMIT: u64 = 4 * 1024 * 1024;
const REVIEW_VERSION: u32 = 1;

#[derive(Deserialize, Serialize)]
struct ReviewFile {
    version: u32,
    project_revision: String,
    at: DateTime<Utc>,
    results: Vec<(Reference, Result<Observation, Unavailable>)>,
    changes: Vec<Change>,
}

pub(super) fn run(command: &str, args: &[&Path]) -> Result<()> {
    let Some((&source, args)) = args.split_first() else {
        bail!("Supply a native project file.");
    };
    let (mut session, revision) = open_native_session_snapshot(source)?;
    let connector = session.plan().engineering.github();
    let edit = match (command, args) {
        ("external-work", []) => {
            println!("{}", serde_json::to_string_pretty(&connector)?);
            return Ok(());
        }
        ("external-repo", [repository]) => Edit::Configure(Repository::parse(arg(repository)?)?),
        ("external-link", [key, target, flags @ ..])
            if flags.is_empty() || *flags == [Path::new("--propose-done")] =>
        {
            Edit::Link {
                reference: reference(key)?,
                target: endpoint(target)?,
                propose_done: !flags.is_empty(),
            }
        }
        ("external-unlink", [key]) => Edit::Unlink(reference(key)?),
        ("external-preview", [output]) => {
            let connector =
                connector.context("Enable external work refresh for this project first.")?;
            let credential = std::env::var("JACAPLAN_GITHUB_TOKEN").ok();
            let results = jacaplan::github_evidence::refresh(connector, credential.as_deref());
            let at = Utc::now();
            let preview = github::preview(&session, session.revision(), results.clone(), at)?;
            let review = ReviewFile {
                version: REVIEW_VERSION,
                project_revision: revision,
                at,
                results: results.into_iter().collect(),
                changes: preview.changes().to_vec(),
            };
            let json = serde_json::to_vec_pretty(&review)?;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)?
                .write_all(&json)?;
            println!("{}", serde_json::to_string_pretty(preview.changes())?);
            return Ok(());
        }
        ("external-apply", [input, accepts @ ..]) => {
            let file = File::open(input)?;
            ensure!(
                file.metadata()?.len() <= REVIEW_LIMIT,
                "The external work review exceeds the size limit."
            );
            let review: ReviewFile = serde_json::from_reader(file.take(REVIEW_LIMIT))?;
            ensure!(
                review.version == REVIEW_VERSION,
                "Unsupported external work review version {}",
                review.version
            );
            ensure!(
                review.project_revision == revision,
                "The saved project changed. Preview the external work changes again."
            );
            let preview = github::preview(
                &session,
                session.revision(),
                review.results.into_iter().collect(),
                review.at,
            )?;
            ensure!(
                preview.changes() == review.changes,
                "The reviewed changes no longer match the project. Preview again."
            );
            Edit::Apply {
                preview: Box::new(preview),
                accepted_statuses: accepts
                    .iter()
                    .map(|key| reference(key))
                    .collect::<Result<_>>()?,
            }
        }
        _ => bail!("See jacaplan-cli --help for external work command arguments."),
    };
    let before = session.revision();
    session.execute(Command::Github(edit))?;
    if session.revision() != before {
        NativeSnapshot::from_session(&session)?.save(source, Some(&revision))?;
    }
    Ok(())
}

fn arg(path: &Path) -> Result<&str> {
    path.to_str().context("Use a valid text argument.")
}

fn reference(value: &Path) -> Result<Reference> {
    let (kind, id) = arg(value)?
        .split_once(':')
        .context("Use issue:N, pull:N, or commit:SHA.")?;
    match kind {
        "issue" => Ok(Reference::Issue(id.parse()?)),
        "pull" => Ok(Reference::PullRequest(id.parse()?)),
        "commit" => Ok(Reference::Commit(id.to_ascii_lowercase())),
        _ => bail!("Use issue:N, pull:N, or commit:SHA."),
    }
}

fn endpoint(value: &Path) -> Result<Endpoint> {
    let (kind, id) = arg(value)?
        .split_once(':')
        .context("Use task:N, backlog:N, or artefact:N.")?;
    let id = id.parse()?;
    match kind {
        "task" => Ok(Endpoint::Task(TaskId(id))),
        "backlog" => Ok(Endpoint::Backlog(ItemId(id))),
        "artefact" => Ok(Endpoint::Artefact(ArtefactId(id))),
        _ => bail!("Use task:N, backlog:N, or artefact:N."),
    }
}
