use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    Plan, PlanError, Schedule, Session,
    backlog::{self, Status},
};

use super::{Endpoint, invalid};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Repository {
    owner: String,
    name: String,
}

impl Repository {
    pub fn parse(value: &str) -> Result<Self, PlanError> {
        let (owner, name) = value
            .trim()
            .split_once('/')
            .ok_or_else(|| invalid("Enter a GitHub repository as owner/name."))?;
        let repo = Self {
            owner: owner.to_ascii_lowercase(),
            name: name.to_ascii_lowercase(),
        };
        repo.validate()?;
        Ok(repo)
    }

    pub fn path(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    fn validate(&self) -> Result<(), PlanError> {
        let valid = |part: &str| {
            !part.is_empty()
                && part.len() <= 100
                && part != "."
                && part != ".."
                && part.bytes().all(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_.".contains(&byte)
                })
        };
        if valid(&self.owner) && valid(&self.name) {
            Ok(())
        } else {
            Err(invalid("Enter a GitHub repository as owner/name."))
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", content = "reference", rename_all = "snake_case")]
pub enum Reference {
    Issue(u32),
    PullRequest(u32),
    Commit(String),
}

impl Reference {
    pub fn url(&self, repository: &Repository) -> String {
        let path = match self {
            Self::Issue(number) => format!("issues/{number}"),
            Self::PullRequest(number) => format!("pull/{number}"),
            Self::Commit(sha) => format!("commit/{sha}"),
        };
        format!("https://github.com/{}/{path}", repository.path())
    }

    fn validate(&self) -> Result<(), PlanError> {
        match self {
            Self::Issue(number) | Self::PullRequest(number) if *number > 0 => Ok(()),
            Self::Commit(sha)
                if sha.len() == 40
                    && sha
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) =>
            {
                Ok(())
            }
            _ => Err(invalid(
                "Enter a positive issue or pull request number, or the full pinned commit SHA.",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteState {
    Open,
    Closed,
    Merged,
    Available,
}

impl RemoteState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Closed => "Closed",
            Self::Merged => "Merged",
            Self::Available => "Available",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Observation {
    pub object_id: Option<u64>,
    pub updated_at: DateTime<Utc>,
    pub state: RemoteState,
    pub title: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    Offline,
    RateLimited,
    AccessDenied,
    Missing,
    InvalidResponse,
    IdentityChanged,
}

impl Unavailable {
    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => "GitHub timed out or is offline. Retry when connected.",
            Self::RateLimited => "GitHub limited the request rate. Retry later.",
            Self::AccessDenied => "GitHub denied access. Check the repository and credentials.",
            Self::Missing => {
                "GitHub could not find the object or allow access. Check the link and retry."
            }
            Self::InvalidResponse => "GitHub returned an unexpected response. Retry the refresh.",
            Self::IdentityChanged => {
                "GitHub returned a different object for this link. Check the original reference."
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Link {
    pub reference: Reference,
    pub target: Endpoint,
    pub observation: Option<Observation>,
    pub observed_at: Option<DateTime<Utc>>,
    pub unavailable: Option<Unavailable>,
    pub propose_done: bool,
    status_baseline: Option<Status>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Connector {
    pub repository: Repository,
    links: Vec<Link>,
}

impl Connector {
    pub fn links(&self) -> &[Link] {
        &self.links
    }

    pub(super) fn preserves_observations(&self, previous: &Self) -> bool {
        self.repository != previous.repository
            || previous.links.iter().all(|old| {
                self.links
                    .iter()
                    .find(|link| link.reference == old.reference)
                    .is_none_or(|link| {
                        link.target == old.target
                            && old.observation.as_ref().is_none_or(|former| {
                                link.observation.as_ref().is_some_and(|observed| {
                                    observed.object_id == former.object_id
                                        && observed.updated_at >= former.updated_at
                                })
                            })
                    })
            })
    }
}

#[derive(Clone, Debug)]
pub enum Edit {
    Configure(Repository),
    Link {
        reference: Reference,
        target: Endpoint,
        propose_done: bool,
    },
    Unlink(Reference),
    Apply {
        preview: Box<Preview>,
        accepted_statuses: BTreeSet<Reference>,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StatusProposal {
    pub current: Status,
    pub proposed: Status,
    pub conflict: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Change {
    pub before: Link,
    pub after: Link,
    pub status: Option<StatusProposal>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preview {
    revision: u64,
    plan_name: String,
    connector: Connector,
    changes: Vec<Change>,
}

impl Preview {
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
}

pub type Results = BTreeMap<Reference, Result<Observation, Unavailable>>;

pub fn preview(
    session: &Session,
    revision: u64,
    results: Results,
    at: DateTime<Utc>,
) -> Result<Preview, PlanError> {
    if revision != session.revision() {
        return Err(invalid(
            "The plan changed during refresh. Refresh again to review current values.",
        ));
    }
    let plan = session.plan();
    let connector = plan
        .engineering
        .github
        .as_ref()
        .ok_or_else(|| invalid("Enable GitHub refresh for this project first."))?;
    let changes = connector
        .links
        .iter()
        .filter_map(|before| {
            let result = results.get(&before.reference)?;
            let mut after = before.clone();
            match result {
                Ok(observation) if !valid_observation(&before.reference, observation) => {
                    after.unavailable = Some(Unavailable::InvalidResponse)
                }
                Ok(observation)
                    if before
                        .observation
                        .as_ref()
                        .is_some_and(|old| old.object_id != observation.object_id) =>
                {
                    after.unavailable = Some(Unavailable::IdentityChanged)
                }
                Ok(observation)
                    if before
                        .observation
                        .as_ref()
                        .is_some_and(|old| old.updated_at > observation.updated_at) =>
                {
                    after.unavailable = Some(Unavailable::InvalidResponse)
                }
                Ok(observation) => {
                    if before.observation.as_ref() != Some(observation)
                        || before.unavailable.is_some()
                    {
                        after.observation = Some(observation.clone());
                        after.observed_at = Some(at);
                    }
                    after.unavailable = None;
                }
                Err(error) => after.unavailable = Some(*error),
            }
            let status = match (after.target, after.propose_done, result) {
                (Endpoint::Backlog(id), true, Ok(observation))
                    if after.unavailable.is_none()
                        && matches!(
                            observation.state,
                            RemoteState::Closed | RemoteState::Merged
                        ) =>
                {
                    plan.backlog
                        .item(id)
                        .filter(|_| {
                            !plan
                                .backlog
                                .row(id)
                                .is_some_and(|row| plan.backlog.is_summary(row))
                        })
                        .map(|item| item.details.status)
                        .filter(|status| *status != Status::Done)
                        .map(|current| StatusProposal {
                            current,
                            proposed: Status::Done,
                            conflict: before.status_baseline != Some(current),
                        })
                }
                _ => None,
            };
            (&after != before || status.is_some()).then(|| Change {
                before: before.clone(),
                after,
                status,
            })
        })
        .collect();
    Ok(Preview {
        revision,
        plan_name: plan.name.clone(),
        connector: connector.clone(),
        changes,
    })
}

pub(crate) fn edit(
    plan: &mut Plan,
    schedule: &Schedule,
    revision: u64,
    edit: Edit,
) -> Result<(), PlanError> {
    match edit {
        Edit::Configure(repository) => {
            repository.validate()?;
            if let Some(connector) = &plan.engineering.github {
                if connector.repository == repository {
                    return Ok(());
                }
                if !connector.links.is_empty() {
                    return Err(invalid(
                        "Remove the existing GitHub links before changing repositories.",
                    ));
                }
            }
            plan.engineering.github = Some(Connector {
                repository,
                links: Vec::new(),
            });
        }
        Edit::Link {
            reference,
            target,
            propose_done,
        } => {
            reference.validate()?;
            let status_baseline = match (propose_done, target) {
                (true, Endpoint::Backlog(id)) => Some(
                    plan.backlog
                        .item(id)
                        .ok_or_else(|| invalid("Choose an existing backlog item."))?
                        .details
                        .status,
                ),
                (true, _) => {
                    return Err(invalid("Only backlog items have a proposed local status."));
                }
                _ => None,
            };
            let connector = plan
                .engineering
                .github
                .as_mut()
                .ok_or_else(|| invalid("Enable GitHub refresh for this project first."))?;
            if let Some(link) = connector
                .links
                .iter_mut()
                .find(|link| link.reference == reference)
            {
                if link.target != target {
                    return Err(invalid("This GitHub object already has a local link."));
                }
                if link.propose_done != propose_done {
                    link.propose_done = propose_done;
                    link.status_baseline = status_baseline;
                }
            } else {
                connector.links.push(Link {
                    reference,
                    target,
                    observation: None,
                    observed_at: None,
                    unavailable: None,
                    propose_done,
                    status_baseline,
                });
                connector
                    .links
                    .sort_by(|a, b| a.reference.cmp(&b.reference));
            }
        }
        Edit::Unlink(reference) => {
            let connector = plan
                .engineering
                .github
                .as_mut()
                .ok_or_else(|| invalid("GitHub refresh is disabled."))?;
            connector.links.retain(|link| link.reference != reference);
        }
        Edit::Apply {
            preview,
            accepted_statuses,
        } => {
            if preview.revision != revision
                || preview.plan_name != plan.name
                || plan.engineering.github.as_ref() != Some(&preview.connector)
            {
                return Err(invalid(
                    "The plan changed after preview. Refresh again before applying.",
                ));
            }
            let mut remaining = accepted_statuses;
            let mut connector = preview.connector;
            for change in preview.changes {
                let mut after = change.after;
                if remaining.remove(&after.reference) {
                    let Some(proposal) = change.status else {
                        return Err(invalid("Review the proposed status before accepting."));
                    };
                    let Endpoint::Backlog(id) = after.target else {
                        return Err(invalid("Choose an existing backlog item."));
                    };
                    let mut details = plan
                        .backlog
                        .item(id)
                        .ok_or_else(|| invalid("The linked backlog item is missing."))?
                        .details
                        .clone();
                    if details.status != proposal.current {
                        return Err(invalid("The linked backlog status changed. Refresh again."));
                    }
                    details.status = proposal.proposed;
                    backlog::edit(plan, schedule, backlog::Edit::Update { id, details })?;
                    after.status_baseline = Some(proposal.proposed);
                }
                let link = connector
                    .links
                    .iter_mut()
                    .find(|link| link.reference == after.reference)
                    .ok_or_else(|| invalid("The GitHub link changed after preview."))?;
                *link = after;
            }
            if !remaining.is_empty() {
                return Err(invalid("Select only reviewed status changes."));
            }
            plan.engineering.github = Some(connector);
        }
    }
    Ok(())
}

pub(super) fn validate(plan: &Plan, connector: &Connector) -> Result<(), PlanError> {
    connector.repository.validate()?;
    let mut keys = BTreeSet::new();
    let mut mapped = BTreeSet::new();
    for link in &connector.links {
        link.reference.validate()?;
        let valid_target = match (&link.reference, link.target) {
            (Reference::Commit(sha), Endpoint::Artefact(id)) => plan
                .engineering
                .artefacts
                .get(&id)
                .and_then(|artefact| artefact.reference.revision.as_ref())
                .is_some_and(|revision| revision == sha),
            (
                Reference::Issue(_) | Reference::PullRequest(_),
                Endpoint::Task(_) | Endpoint::Backlog(_),
            ) => link.target.exists_in(plan),
            _ => false,
        };
        if !valid_target || !keys.insert(&link.reference) {
            return Err(invalid(
                "Link GitHub work to an existing task or backlog item. A commit link must match the artefact's pinned SHA.",
            ));
        }
        if link.propose_done != link.status_baseline.is_some()
            || (link.propose_done
                && (!matches!(link.target, Endpoint::Backlog(_)) || !mapped.insert(link.target)))
            || link.observation.is_some() != link.observed_at.is_some()
            || link
                .observation
                .as_ref()
                .is_some_and(|observation| !valid_observation(&link.reference, observation))
        {
            return Err(invalid(
                "Invalid or duplicate GitHub observation or backlog status mapping.",
            ));
        }
    }
    Ok(())
}

fn valid_observation(reference: &Reference, observation: &Observation) -> bool {
    (match reference {
        Reference::Issue(_) => {
            observation.object_id.is_some_and(|id| id > 0)
                && matches!(observation.state, RemoteState::Open | RemoteState::Closed)
        }
        Reference::PullRequest(_) => {
            observation.object_id.is_some_and(|id| id > 0)
                && matches!(
                    observation.state,
                    RemoteState::Open | RemoteState::Closed | RemoteState::Merged
                )
        }
        Reference::Commit(_) => {
            observation.object_id.is_none() && observation.state == RemoteState::Available
        }
    }) && observation.title.chars().count() <= 256
        && !observation.title.chars().any(char::is_control)
}
