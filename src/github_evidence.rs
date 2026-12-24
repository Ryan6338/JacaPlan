use std::{collections::BTreeMap, io::Read, time::Duration};

use chrono::{DateTime, Utc};
use jacaplan_core::engineering::github::{
    Connector, Observation, Reference, RemoteState, Results, Unavailable,
};
use reqwest::{
    blocking::{Client, Response},
    header,
    redirect::Policy,
};
use serde::Deserialize;

const API_ROOT: &str = "https://api.github.com";
const PAGE_LIMIT: usize = 10;
const RESPONSE_LIMIT: u64 = 2 * 1024 * 1024;

pub fn refresh(connector: &Connector, credential: Option<&str>) -> Results {
    let client = Client::builder()
        .user_agent("JacaPlan")
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .build();
    match client {
        Ok(client) => refresh_from(&client, API_ROOT, connector, credential),
        Err(_) => connector
            .links()
            .iter()
            .map(|link| (link.reference.clone(), Err(Unavailable::Offline)))
            .collect(),
    }
}

fn refresh_from(
    client: &Client,
    root: &str,
    connector: &Connector,
    credential: Option<&str>,
) -> Results {
    let api = Api {
        client,
        repository: format!("{root}/repos/{}", connector.repository.path()),
        credential,
    };
    let mut results = Results::new();
    let issues: Vec<_> = connector
        .links()
        .iter()
        .filter(|link| matches!(link.reference, Reference::Issue(_)))
        .collect();
    let mut stop = None;
    if issues.len() > 1
        && let Some(since) = issues
            .iter()
            .filter_map(|link| {
                link.observation
                    .as_ref()
                    .map(|observation| observation.updated_at)
            })
            .min()
    {
        match api.changed_issues(since) {
            Ok(changed) => {
                for link in issues {
                    if let Reference::Issue(number) = link.reference
                        && let Some(issue) = changed.get(&number)
                    {
                        results.insert(link.reference.clone(), issue.observation());
                    }
                }
            }
            Err(error @ (Unavailable::RateLimited | Unavailable::Offline)) => stop = Some(error),
            Err(_) => {}
        }
    }
    for link in connector.links() {
        if results.contains_key(&link.reference) {
            continue;
        }
        let result = stop.map_or_else(|| api.observe(&link.reference), Err);
        if let Err(error @ (Unavailable::RateLimited | Unavailable::Offline)) = result {
            stop = Some(error);
        }
        results.insert(link.reference.clone(), result);
    }
    results
}

struct Api<'a> {
    client: &'a Client,
    repository: String,
    credential: Option<&'a str>,
}

impl Api<'_> {
    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Response, Unavailable> {
        let mut request = self
            .client
            .get(format!("{}{path}", self.repository))
            .query(query)
            .header(header::ACCEPT, "application/vnd.github+json");
        if let Some(credential) = self.credential.filter(|credential| !credential.is_empty()) {
            request = request.bearer_auth(credential);
        }
        let response = request.send().map_err(|_| Unavailable::Offline)?;
        match response.status().as_u16() {
            200 => Ok(response),
            401 => Err(Unavailable::AccessDenied),
            403 if response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|remaining| remaining == "0")
                || response.headers().contains_key(header::RETRY_AFTER) =>
            {
                Err(Unavailable::RateLimited)
            }
            403 => Err(Unavailable::AccessDenied),
            404 | 410 | 451 => Err(Unavailable::Missing),
            429 => Err(Unavailable::RateLimited),
            500..=599 => Err(Unavailable::Offline),
            _ => Err(Unavailable::InvalidResponse),
        }
    }

    fn changed_issues(&self, since: DateTime<Utc>) -> Result<BTreeMap<u32, Issue>, Unavailable> {
        let mut issues = BTreeMap::<u32, Issue>::new();
        let since = since.to_rfc3339();
        for page in 1..=PAGE_LIMIT {
            let page = page.to_string();
            let response = self.get(
                "/issues",
                &[
                    ("state", "all"),
                    ("since", &since),
                    ("sort", "updated"),
                    ("direction", "desc"),
                    ("per_page", "100"),
                    ("page", &page),
                ],
            )?;
            let next = response
                .headers()
                .get(header::LINK)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.split(',').any(|link| link.contains("rel=\"next\"")));
            for issue in read::<Vec<Issue>>(response)? {
                if issue.pull_request.is_none()
                    && issues
                        .get(&issue.number)
                        .is_none_or(|old| old.updated_at < issue.updated_at)
                {
                    issues.insert(issue.number, issue);
                }
            }
            if !next {
                break;
            }
        }
        Ok(issues)
    }

    fn observe(&self, reference: &Reference) -> Result<Observation, Unavailable> {
        match reference {
            Reference::Issue(number) => {
                let issue = read::<Issue>(self.get(&format!("/issues/{number}"), &[])?)?;
                if issue.number != *number || issue.pull_request.is_some() {
                    return Err(Unavailable::InvalidResponse);
                }
                issue.observation()
            }
            Reference::PullRequest(number) => {
                let pull = read::<Pull>(self.get(&format!("/pulls/{number}"), &[])?)?;
                if pull.issue.number != *number {
                    return Err(Unavailable::InvalidResponse);
                }
                let mut observation = pull.issue.observation()?;
                if pull.merged {
                    observation.state = RemoteState::Merged;
                }
                Ok(observation)
            }
            Reference::Commit(sha) => {
                let result = read::<Commit>(self.get(&format!("/commits/{sha}"), &[])?)?;
                if result.sha != *sha {
                    return Err(Unavailable::IdentityChanged);
                }
                Ok(Observation {
                    object_id: None,
                    state: RemoteState::Available,
                    updated_at: result.commit.committer.date,
                    title: short_title(result.commit.message.lines().next().unwrap_or_default()),
                })
            }
        }
    }
}

#[derive(Deserialize)]
struct Issue {
    id: u64,
    number: u32,
    updated_at: DateTime<Utc>,
    state: String,
    title: String,
    pull_request: Option<serde::de::IgnoredAny>,
}

impl Issue {
    fn observation(&self) -> Result<Observation, Unavailable> {
        let state = match self.state.as_str() {
            "open" => RemoteState::Open,
            "closed" => RemoteState::Closed,
            _ => return Err(Unavailable::InvalidResponse),
        };
        Ok(Observation {
            object_id: Some(self.id),
            updated_at: self.updated_at,
            title: short_title(&self.title),
            state,
        })
    }
}

#[derive(Deserialize)]
struct Pull {
    #[serde(flatten)]
    issue: Issue,
    merged: bool,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
    commit: CommitDetails,
}

#[derive(Deserialize)]
struct CommitDetails {
    message: String,
    committer: CommitDate,
}

#[derive(Deserialize)]
struct CommitDate {
    date: DateTime<Utc>,
}

fn read<T: serde::de::DeserializeOwned>(response: Response) -> Result<T, Unavailable> {
    serde_json::from_reader(response.take(RESPONSE_LIMIT)).map_err(|_| Unavailable::InvalidResponse)
}

fn short_title(title: &str) -> String {
    title
        .chars()
        .filter(|character| !character.is_control())
        .take(256)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    use jacaplan_core::{
        Command, Plan, Session, WorkDuration,
        backlog::{Details, Edit as BacklogEdit, Status},
        engineering::{
            Artefact, Edit as EngineeringEdit, Endpoint, ExternalReference,
            github::{self, Edit, Repository},
        },
    };
    use serde_json::json;

    use super::*;

    #[test]
    fn paginated_refresh_reviews_local_conflicts_and_preserves_unavailable_and_pinned_evidence() {
        let observed = "2026-06-08T09:00:00Z".parse().unwrap();
        let new_date = "2026-06-09T09:00:00Z";
        let mut session = Session::new(Plan::new(
            "Thermal design",
            chrono::NaiveDate::from_ymd_opt(2026, 6, 8).unwrap(),
        ))
        .unwrap();
        let schedule_task = session
            .execute(Command::Add {
                after: None,
                name: "Plan design review".into(),
                duration: WorkDuration::DAY,
                predecessors: Vec::new(),
            })
            .unwrap()
            .unwrap();
        let finish = session.schedule().rows[0].finish;
        let repo = Repository::parse("hardware-team/thermal").unwrap();
        session
            .execute(Command::Github(Edit::Configure(repo)))
            .unwrap();
        session
            .execute(Command::Backlog(BacklogEdit::Add {
                details: Details {
                    title: "Investigate thermal offset".into(),
                    ..Default::default()
                },
                block: None,
            }))
            .unwrap();
        let item = session.plan().backlog.items()[0].id;
        let issue = Reference::Issue(1);
        let missing = Reference::Issue(2);
        let pull = Reference::PullRequest(3);
        let sha = "1234567890abcdef1234567890abcdef12345678";
        let commit = Reference::Commit(sha.into());
        session
            .execute(Command::Engineering(EngineeringEdit::SaveArtefact {
                id: None,
                artefact: Artefact {
                    title: "Controller firmware".into(),
                    archived: false,
                    reference: ExternalReference {
                        source: "Firmware repository".into(),
                        object: "controller".into(),
                        url: "https://example.invalid/controller".into(),
                        revision: Some(sha.into()),
                        observation: None,
                    },
                },
            }))
            .unwrap();
        let artefact = *session
            .plan()
            .engineering
            .artefacts()
            .keys()
            .next()
            .unwrap();
        for (reference, target, propose_done) in [
            (issue.clone(), Endpoint::Backlog(item), true),
            (missing.clone(), Endpoint::Task(schedule_task), false),
            (pull.clone(), Endpoint::Task(schedule_task), false),
            (commit.clone(), Endpoint::Artefact(artefact), false),
        ] {
            let link = Command::Github(Edit::Link {
                reference,
                target,
                propose_done,
            });
            session.execute(link.clone()).unwrap();
            session.execute(link).unwrap();
        }
        let cached = |id| Observation {
            object_id: Some(id),
            updated_at: observed,
            state: RemoteState::Open,
            title: "Initial report".into(),
        };
        let initial = [
            (issue.clone(), Ok(cached(11))),
            (missing.clone(), Ok(cached(22))),
        ]
        .into();
        let preview = github::preview(&session, session.revision(), initial, observed).unwrap();
        session
            .execute(Command::Github(Edit::Apply {
                preview: Box::new(preview),
                accepted_statuses: BTreeSet::new(),
            }))
            .unwrap();
        let mut local = session.plan().backlog.item(item).unwrap().details.clone();
        local.status = Status::Blocked;
        session
            .execute(Command::Backlog(BacklogEdit::Update {
                id: item,
                details: local,
            }))
            .unwrap();

        let first_page = json!([{ "id": 11, "number": 1, "title": "Older title", "state": "open", "updated_at": observed }]);
        let second_page = json!([{ "id": 11, "number": 1, "title": "Reviewed report", "state": "closed", "updated_at": new_date }]);
        let pull_data = json!({ "id": 33, "number": 3, "title": "Merge fixture update", "state": "closed", "merged": true, "updated_at": new_date });
        let commit_data = json!({ "sha": sha, "commit": { "message": "Pinned controller firmware", "committer": { "date": new_date } } });
        let mocked = vec![
            (
                "/issues?",
                "page=1".into(),
                "200 OK",
                "Link: <https://irrelevant.invalid/page>; rel=\"next\"\r\n",
                first_page,
            ),
            ("/issues?", "page=2".into(), "200 OK", "", second_page),
            ("/issues/2", String::new(), "404 Not Found", "", json!({})),
            ("/pulls/3", String::new(), "200 OK", "", pull_data),
            ("/commits/", sha.into(), "200 OK", "", commit_data),
        ];
        let (root, server) = serve(mocked);
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let connector = session.plan().engineering.github().unwrap();
        assert_eq!(connector.links().len(), 4);
        let result = refresh_from(&client, &root, connector, None);
        server.join().unwrap();
        assert_eq!(result[&issue].as_ref().unwrap().title, "Reviewed report");
        assert_eq!(result[&pull].as_ref().unwrap().state, RemoteState::Merged);
        assert_eq!(result[&missing], Err(Unavailable::Missing));
        let review = |session: &Session| {
            github::preview(
                session,
                session.revision(),
                result.clone(),
                new_date.parse().unwrap(),
            )
            .unwrap()
        };
        let preview = review(&session);
        let change = preview
            .changes()
            .iter()
            .find(|change| change.after.reference == issue)
            .unwrap();
        assert!(change.status.unwrap().conflict);
        assert_eq!(change.status.unwrap().current, Status::Blocked);
        session
            .execute(Command::Backlog(BacklogEdit::Add {
                details: Details {
                    title: "Check current fixture".into(),
                    ..Default::default()
                },
                block: None,
            }))
            .unwrap();
        let apply = |preview, accepted_statuses| {
            Command::Github(Edit::Apply {
                preview: Box::new(preview),
                accepted_statuses,
            })
        };
        assert!(session.execute(apply(preview, BTreeSet::new())).is_err());
        session
            .execute(apply(review(&session), BTreeSet::new()))
            .unwrap();
        assert_eq!(
            session.plan().backlog.item(item).unwrap().details.status,
            Status::Blocked
        );
        session
            .execute(apply(review(&session), [issue.clone()].into()))
            .unwrap();
        assert!(review(&session).changes().is_empty());
        assert_eq!(
            session.plan().backlog.item(item).unwrap().details.status,
            Status::Done
        );
        assert_eq!(session.schedule().rows[0].finish, finish);
        assert_eq!(
            session.plan().engineering.artefacts()[&artefact]
                .reference
                .revision
                .as_deref(),
            Some(sha)
        );
        let connector = session.plan().engineering.github().unwrap();
        let cached = connector
            .links()
            .iter()
            .find(|link| link.reference == missing)
            .unwrap();
        assert_eq!(
            cached.observation.as_ref().unwrap().state,
            RemoteState::Open
        );
        assert_eq!(cached.unavailable, Some(Unavailable::Missing));
        let (limited, server) = serve(vec![(
            "/issues?",
            "page=1".into(),
            "429 Too Many Requests",
            "Retry-After: 60\r\n",
            json!({}),
        )]);
        let result = refresh_from(&client, &limited, connector, None);
        server.join().unwrap();
        assert!(
            result
                .values()
                .all(|result| *result == Err(Unavailable::RateLimited))
        );
        let preview = github::preview(
            &session,
            session.revision(),
            result,
            new_date.parse().unwrap(),
        )
        .unwrap();
        session.execute(apply(preview, BTreeSet::new())).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("external-work.jplan");
        jacaplan_formats::save_native(&path, session.plan()).unwrap();
        let reopened = jacaplan_formats::open_native(&path).unwrap();
        assert_eq!(reopened, *session.plan());
        let link = reopened
            .engineering
            .github()
            .unwrap()
            .links()
            .iter()
            .find(|link| link.reference == issue)
            .unwrap();
        assert_eq!(link.observed_at, Some(new_date.parse().unwrap()));
        assert_eq!(
            link.observation.as_ref().unwrap().state,
            RemoteState::Closed
        );
        assert_eq!(link.unavailable, Some(Unavailable::RateLimited));
    }

    fn serve(
        routes: Vec<(
            &'static str,
            String,
            &'static str,
            &'static str,
            serde_json::Value,
        )>,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            for (path, filter, status, headers, body) in routes {
                let (mut socket, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut socket);
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                assert!(request.starts_with("GET /repos/hardware-team/thermal"));
                assert!(
                    request.contains(path) && request.contains(&filter),
                    "{request}"
                );
                for line in reader.lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
                }
                let body = body.to_string();
                write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len()).unwrap();
            }
        });
        (root, server)
    }
}
