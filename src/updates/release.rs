//! Public releases only. Never follow a URL from release notes or metadata.
use super::install::InstallKind;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    StatusCode, Url,
    blocking::{Client, Response},
    header::{ACCEPT, LOCATION},
    redirect::Policy,
};
use semver::Version;
use serde::Deserialize;
use std::{io::Read, time::Duration};

const MAX_METADATA: u64 = 4 * 1024 * 1024;
const MAX_PACKAGE: u64 = 512 * 1024 * 1024;

// Pin the repository at build time. An unconfigured checkout stays offline.
pub(super) fn repository() -> Option<&'static str> {
    option_env!("JACAPLAN_UPDATE_REPOSITORY").filter(|name| valid_repository(name))
}

fn valid_repository(value: &str) -> bool {
    let Some((owner, repo)) = value.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !matches!(repo, "" | "." | "..")
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize, Clone, Debug)]
pub(super) struct Asset {
    pub name: String,
    pub id: u64,
    pub size: u64,
    state: String,
}

#[derive(Clone, Debug)]
pub(super) struct Package {
    pub version: Version,
    pub binary: Asset,
    pub signature: Asset,
    pub browser_url: String,
}

#[derive(Debug)]
pub(super) struct Release {
    pub version: Version,
    pub newer: bool,
    pub notes: String,
    pub page: String,
    pub package: Option<Package>,
}

pub(super) fn filename(version: &Version, kind: InstallKind) -> String {
    use std::env::consts::{ARCH, EXE_SUFFIX, OS};
    match kind {
        InstallKind::Executable => format!("jacaplan-{version}-{OS}-{ARCH}{EXE_SUFFIX}"),
        InstallKind::Debian => format!("jacaplan-{version}-linux-{ARCH}.deb"),
        InstallKind::MacPackage => format!("jacaplan-{version}-macos-{ARCH}.pkg"),
    }
}

fn parse(
    input: impl Read,
    current: &Version,
    repository: &str,
    kind: InstallKind,
) -> Result<Option<Release>> {
    let mut bytes = Vec::new();
    input.take(MAX_METADATA + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_METADATA,
        "Release details were too large."
    );
    let latest: Latest =
        serde_json::from_slice(&bytes).context("Invalid GitHub release details.")?;
    let tag = latest.tag_name.as_str();
    ensure!(tag.len() <= 64, "Invalid release tag.");
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .context("The latest release does not have a valid version.")?;
    if latest.draft
        || latest.prerelease
        || !version.pre.is_empty()
        || version.cmp_precedence(current).is_lt()
    {
        return Ok(None);
    }
    let newer = version.cmp_precedence(current).is_gt();
    let name = filename(&version, kind);
    let unique = |name: &str| {
        let mut matches = latest.assets.iter().filter(|asset| asset.name == name);
        let asset = matches.next()?;
        (matches.next().is_none() && asset.state == "uploaded" && asset.id != 0)
            .then_some(asset.clone())
    };
    let package = unique(&name)
        .zip(unique(&format!("{name}.sig")))
        .filter(|(file, sig)| {
            newer && (1..=MAX_PACKAGE).contains(&file.size) && sig.size == 64 && file.id != sig.id
        })
        .map(|(binary, signature)| Package {
            version: version.clone(),
            // Use the pinned repository and exact platform filename, never an asset-supplied URL.
            browser_url: format!("https://github.com/{repository}/releases/download/{tag}/{name}"),
            binary,
            signature,
        });
    Ok(Some(Release {
        version,
        newer,
        notes: latest
            .body
            .unwrap_or_default()
            .chars()
            .take(32_768)
            .collect(),
        page: format!("https://github.com/{repository}/releases/tag/{tag}"),
        package,
    }))
}

fn client() -> Result<Client> {
    Client::builder()
        .user_agent("JacaPlan-Updater")
        .https_only(true)
        .connect_timeout(Duration::from_secs(6))
        .redirect(Policy::none())
        .build()
        .context("Could not start the update client.")
}

fn response(result: reqwest::Result<Response>) -> Result<Response> {
    // reqwest's error may include a signed asset URL. Keep it out of the UI and logs.
    let response = result.map_err(|_| {
        anyhow::anyhow!("Could not reach GitHub. Check your connection and try again.")
    })?;
    match response.status() {
        StatusCode::OK | StatusCode::FOUND => Ok(response),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            bail!("GitHub declined the request or reached its rate limit. Try again later.")
        }
        StatusCode::NOT_FOUND => {
            bail!("No public release was found. Check again after the first stable release.")
        }
        code => bail!("GitHub returned {code}. Try again later."),
    }
}

fn request(
    client: &Client,
    repository: &str,
    path: &str,
    accept: &str,
    timeout: Duration,
) -> Result<Response> {
    let request = client
        .get(format!(
            "https://api.github.com/repos/{repository}/releases/{path}"
        ))
        .header(ACCEPT, accept)
        .timeout(timeout);
    response(request.send())
}

pub(super) fn check(kind: InstallKind) -> Result<Option<Release>> {
    let repository = repository().context("No public update repository configured.")?;
    let response = request(
        &client()?,
        repository,
        "latest",
        "application/vnd.github+json",
        Duration::from_secs(15),
    )?;
    ensure!(
        response.status().is_success(),
        "Unexpected redirect while checking for updates."
    );
    parse(
        response,
        &Version::parse(env!("CARGO_PKG_VERSION"))?,
        repository,
        kind,
    )
}

fn trusted_redirect(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}

pub(super) fn download(asset: &Asset) -> Result<Response> {
    let client = client()?;
    let timeout = Duration::from_secs(300);
    let mut data = request(
        &client,
        repository().context("No public update repository configured.")?,
        &format!("assets/{}", asset.id),
        "application/octet-stream",
        timeout,
    )?;
    if data.status() == StatusCode::FOUND {
        let url = data
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| Url::parse(v).ok())
            .filter(trusted_redirect)
            .context("GitHub returned an unexpected download location.")?;
        // Only the validated asset host may receive the redirected request.
        data = response(client.get(url).timeout(timeout).send())?;
    }
    ensure!(
        data.status() == StatusCode::OK && data.content_length().is_none_or(|v| v == asset.size),
        "Unexpected update download response."
    );
    Ok(data)
}

#[cfg(test)]
pub(super) fn example() -> Release {
    example_for(InstallKind::Executable)
}

#[cfg(test)]
pub(super) fn example_for(kind: InstallKind) -> Release {
    let version = Version::new(1, 10, 0);
    let name = filename(&version, kind);
    let json = serde_json::json!({
        "tag_name": "v1.10.0", "draft":false, "prerelease":false,
        "body":"Updated calendar tools", "assets":[
            {"id":5,"state":"uploaded","name":name,"size":8},
            {"id":6,"state":"uploaded","name":format!("{name}.sig"),"size":64}
        ]
    });
    parse(
        json.to_string().as_bytes(),
        &Version::new(1, 9, 0),
        "example/planner",
        kind,
    )
    .unwrap()
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn update_repository_is_an_owner_and_a_name_only() {
        assert!(valid_repository("new-owner/Planner_1.0"));
        for invalid in [
            "",
            "repo",
            "/repo",
            "org/",
            "org/..",
            "org/.",
            "../repo",
            "https://github.com/org/repo",
            "org/name/more",
            "org/repo?x",
            "org/repo#tag",
            "org/%2e",
            "org/repo\n",
            "org/repo\\more",
        ] {
            assert!(!valid_repository(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn accepts_only_newer_stable_versions_and_exact_platform_assets() {
        let release = example();
        assert_eq!(release.version, Version::new(1, 10, 0));
        assert_eq!(release.package.unwrap().binary.id, 5);
        let current = Version::new(1, 9, 0);
        let info = |tag: &str, draft: bool, prerelease: bool| {
            let body = json!({
                "tag_name":tag,"draft":draft,"prerelease":prerelease,
                "html_url":"https://example.org/","assets":[
                    {"name":"jacaplan-2.0.0-unknown","state":"uploaded","id":1,"size":12}
                ]
            });
            parse(
                body.to_string().as_bytes(),
                &current,
                "new-owner/renamed",
                InstallKind::Executable,
            )
        };
        for tag in ["v1.8.5", "v2.0.0-rc.1"] {
            assert!(info(tag, false, false).unwrap().is_none());
        }
        for tag in ["v1.9.0", "1.9.0+other"] {
            let current = info(tag, false, false).unwrap().unwrap();
            assert!(!current.newer && current.package.is_none());
        }
        assert!(info("2.0.0", true, false).unwrap().is_none());
        assert!(info("2.0.0", false, true).unwrap().is_none());
        assert!(info("v2.0.0/../../x", false, false).is_err());
        let release = info("2.0.0", false, false).unwrap().unwrap();
        assert!(release.package.is_none());
        assert_eq!(
            release.page,
            "https://github.com/new-owner/renamed/releases/tag/2.0.0"
        );
    }

    #[test]
    fn packaged_installs_require_the_matching_signed_installer() {
        let version = Version::new(2, 0, 0);
        let current = Version::new(1, 9, 0);
        let kinds = [
            InstallKind::Executable,
            InstallKind::Debian,
            InstallKind::MacPackage,
        ];
        let mut assets = Vec::new();
        for (i, kind) in kinds.into_iter().enumerate() {
            let name = filename(&version, kind);
            assets.push(json!({"name": name, "id": i * 2 + 1, "size": 8, "state": "uploaded"}));
            assets.push(json!({"name": format!("{name}.sig"), "id": i * 2 + 2, "size": 64, "state": "uploaded"}));
        }
        let select = |kind, assets: &[serde_json::Value]| {
            let body = json!({"tag_name": "v2.0.0", "draft": false, "prerelease": false, "assets": assets});
            parse(
                body.to_string().as_bytes(),
                &current,
                "example/planner",
                kind,
            )
            .unwrap()
            .unwrap()
            .package
        };
        for (i, kind) in kinds.into_iter().enumerate() {
            let package = select(kind, &assets).unwrap();
            assert_eq!(package.binary.id, (i * 2 + 1) as u64);
            assert_eq!(package.version, version);
            assert_eq!(
                package.browser_url,
                format!(
                    "https://github.com/example/planner/releases/download/v2.0.0/{}",
                    filename(&version, kind)
                )
            );
            assert!(select(kind, &assets[..i * 2 + 1]).is_none());
        }
    }

    #[test]
    fn incomplete_duplicate_or_overlarge_assets_cannot_be_installed() {
        let name = filename(&Version::new(2, 0, 0), InstallKind::Executable);
        let binary = json!({"name": name, "id":1, "size":8, "state":"uploaded"});
        let signature =
            json!({"name": format!("{name}.sig"), "id":2, "size":64, "state":"uploaded"});
        let mut too_large = binary.clone();
        too_large["size"] = json!(MAX_PACKAGE + 1);
        let mut incomplete = binary.clone();
        incomplete["state"] = json!("starter");
        for assets in [
            json!([binary]),
            json!([signature, binary, binary]),
            json!([signature, too_large]),
            json!([signature, incomplete]),
        ] {
            let source =
                json!({"tag_name":"v2.0.0","draft":false,"prerelease":false,"assets":assets});
            let release = parse(
                source.to_string().as_bytes(),
                &Version::new(1, 0, 0),
                "example/planner",
                InstallKind::Executable,
            )
            .unwrap()
            .unwrap();
            assert!(release.package.is_none());
        }
        assert!(
            parse(
                std::io::repeat(0),
                &Version::new(1, 0, 0),
                "example/planner",
                InstallKind::Executable,
            )
            .is_err()
        );
    }

    #[test]
    fn downloads_only_follow_github_asset_redirects() {
        for link in [
            "https://github.com/asset",
            "http://release-assets.githubusercontent.com/file",
            "https://objects.githubusercontent.com.evil.test/",
            "https://user@objects.githubusercontent.com/file",
            "https://release-assets.githubusercontent.com:8443/file",
        ] {
            assert!(!trusted_redirect(&Url::parse(link).unwrap()));
        }
        assert!(trusted_redirect(
            &Url::parse("https://release-assets.githubusercontent.com/file?sig=example").unwrap()
        ));
    }
}
