use std::{collections::BTreeMap, fs, net::SocketAddr, path::PathBuf};

use jacaplan_core::TaskId;

use crate::server_client::Server;

pub(super) const PROJECT_NAME: &str = "Robotics desktop verification";
pub(super) const TASK_NAME: &str = "Bench verification";

pub(super) struct LiveFixture {
    directory: PathBuf,
    pub(super) admin: Server,
    pub(super) project: String,
    pub(super) task: TaskId,
    pub(super) member_id: i64,
}

impl LiveFixture {
    pub(super) fn load() -> Self {
        let directory = PathBuf::from(std::env::var_os("JACAPLAN_TEST_FIXTURE_DIRECTORY").expect(
            "Set JACAPLAN_TEST_FIXTURE_DIRECTORY to the disposable server fixture directory",
        ));
        let session =
            fs::read_to_string(directory.join("session.txt")).expect("Fixture session file");
        let values: BTreeMap<_, _> = session
            .lines()
            .filter_map(|line| line.split_once('='))
            .collect();
        let address: SocketAddr = values["address"]
            .strip_prefix("http://")
            .unwrap()
            .parse()
            .unwrap();
        assert!(address.ip().is_loopback());
        assert_eq!(values["project_name"], PROJECT_NAME);
        assert_eq!(values["task_name"], TASK_NAME);
        Self {
            directory,
            admin: Server::offline_test_at(address)
                .with_test_token(values["admin_token"].to_owned()),
            project: values["project_id"].to_owned(),
            task: TaskId(values["task_id"].parse().unwrap()),
            member_id: values["member_id"].parse().unwrap(),
        }
    }
}

impl Drop for LiveFixture {
    fn drop(&mut self) {
        let _ = fs::write(self.directory.join("done"), []);
    }
}
