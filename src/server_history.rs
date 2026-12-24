use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind},
    path::PathBuf,
};

use crate::server_client::parse_server_address;

pub(super) struct ServerHistory(PathBuf);

impl ServerHistory {
    pub(super) fn local() -> Option<Self> {
        Some(Self(crate::local_data::directory()?))
    }

    pub(super) fn load(&self) -> io::Result<Vec<String>> {
        let contents = match fs::read_to_string(self.path()) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        Ok(contents
            .lines()
            .filter_map(|line| parse_server_address(line).ok())
            .map(|url| url.as_str().trim_end_matches('/').to_owned())
            .collect())
    }

    pub(super) fn remember(&self, address: &str) -> io::Result<Vec<String>> {
        fs::create_dir_all(&self.0)?;
        // Serialize updates from separate JacaPlan windows while replacing the history file.
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.join("shared-project-servers.lock"))?;
        lock.lock()?;
        let mut addresses = self.load()?;
        if addresses.first().is_none_or(|saved| saved != address) {
            addresses.retain(|saved| saved != address);
            addresses.insert(0, address.to_owned());
            jacaplan_formats::atomic::private(&self.path(), addresses.join("\n").as_bytes())?;
        }
        Ok(addresses)
    }

    fn path(&self) -> PathBuf {
        self.0.join("shared-project-servers.txt")
    }
}

#[cfg(test)]
mod tests {
    use super::ServerHistory;

    #[test]
    fn reopening_remembers_distinct_addresses_in_last_used_order() {
        let directory = tempfile::tempdir().unwrap();
        let first_window = ServerHistory(directory.path().into());
        let second_window = ServerHistory(directory.path().into());
        assert!(first_window.load().unwrap().is_empty());
        assert!(second_window.load().unwrap().is_empty());

        let first = "https://projects.example.com";
        let second = "http://localhost:9000";
        first_window.remember(first).unwrap();
        second_window.remember(second).unwrap();
        assert_eq!(first_window.load().unwrap(), [second, first]);

        first_window.remember(first).unwrap();
        assert_eq!(second_window.load().unwrap(), [first, second]);
    }
}
