use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use jacaplan_core::server_api::{
    API_PREFIX, ENTRA_LOGIN, ENTRA_SERVER_USER_SCOPES, ENTRA_SIGN_IN_SCOPES, SignInConfig,
    SignInExchange, SignInToken, is_entra_id, sign_in_redirect,
};
use reqwest::{Method, blocking::Client, redirect::Policy};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use url::{Host, Url};

const CALLBACK_WAIT: Duration = Duration::from_secs(180);
pub(super) const SAVE_CONFLICT: &str =
    "Someone saved a newer version. Reload the project before retrying.";
pub(super) const TEAM_RESOURCE_CONFLICT: &str =
    "Another administrator saved changes to this team resource.";
pub(super) const SIGN_IN_REQUIRED: &str = "Sign in again to continue.";
pub(super) const PERMISSION_DENIED: &str = "Your project permissions do not allow this action.";
pub(super) const METHOD_UNAVAILABLE: &str = "The project server does not offer this action.";
pub(super) const PROJECT_UNAVAILABLE: &str =
    "This project or view is unavailable. Your access may have changed.";
pub(super) const CONNECTION_UNAVAILABLE: &str = "Could not reach the project server.";
pub(super) const SERVER_TEMPORARILY_UNAVAILABLE: &str =
    "The project server is temporarily unavailable.";

#[derive(Clone)]
pub(super) struct Server {
    client: Client,
    base: Url,
    token: String,
    config: Arc<SignInConfig>,
}

pub(super) struct SignIn {
    server: Server,
    listener: TcpListener,
    verifier: String,
    state: String,
    nonce: String,
    pub(super) browser_url: Url,
}

impl Server {
    #[cfg(test)]
    pub(super) fn offline_test() -> Self {
        Self::offline_test_at(std::net::SocketAddr::from(([127, 0, 0, 1], 80)))
    }

    #[cfg(test)]
    pub(super) fn offline_test_at(address: std::net::SocketAddr) -> Self {
        Self {
            client: Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .expect("test client"),
            base: Url::parse(&format!("http://{address}/")).expect("test address"),
            token: String::new(),
            config: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn with_test_token(mut self, token: String) -> Self {
        self.token = token;
        self
    }

    pub(super) fn begin(url: &str) -> Result<SignIn, String> {
        let base = parse_server_address(url)?;
        let client = Client::builder()
            .timeout(Duration::from_secs(12))
            .redirect(Policy::none())
            .build()
            .map_err(|_| "Could not start the project server connection.")?;
        let mut server = Self {
            client,
            base,
            token: String::new(),
            config: Arc::default(),
        };
        let config: SignInConfig = server.get("/auth/config")?;
        if !is_entra_id(&config.tenant_id) || !is_entra_id(&config.client_id) {
            return Err(
                "This project server does not offer the work-account sign-in required by this app."
                    .into(),
            );
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|_| "Could not open the local sign-in callback.")?;
        listener
            .set_nonblocking(true)
            .map_err(|_| "Could not start sign-in.")?;
        let port = listener
            .local_addr()
            .map_err(|_| "Could not start sign-in.")?
            .port();
        let verifier = random_url_value()?;
        let state = random_url_value()?;
        let nonce = random_url_value()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let redirect = sign_in_redirect(port);
        let authorize = format!("{ENTRA_LOGIN}/{}/oauth2/v2.0/authorize", config.tenant_id);
        let mut browser_url = Url::parse(&authorize).map_err(|_| "Could not start sign-in.")?;
        browser_url.query_pairs_mut().extend_pairs([
            ("client_id", config.client_id.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("response_type", "code"),
            (
                "scope",
                if config.server_users {
                    ENTRA_SERVER_USER_SCOPES
                } else {
                    ENTRA_SIGN_IN_SCOPES
                },
            ),
            ("state", state.as_str()),
            ("nonce", nonce.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ]);
        server.config = Arc::new(config);
        Ok(SignIn {
            server,
            listener,
            verifier,
            state,
            nonce,
            browser_url,
        })
    }

    pub(super) fn address(&self) -> &str {
        self.base.as_str().trim_end_matches('/')
    }

    pub(super) fn same_session(&self, other: &Self) -> bool {
        self.base == other.base && self.token == other.token
    }

    pub(super) fn config(&self) -> &SignInConfig {
        &self.config
    }

    #[cfg(test)]
    pub(super) fn with_revision_presence_for_test(mut self) -> Self {
        Arc::make_mut(&mut self.config).revision_presence = true;
        self
    }

    #[cfg(test)]
    pub(super) fn with_engineering_for_test(mut self) -> Self {
        Arc::make_mut(&mut self.config).engineering_relationships = true;
        self
    }

    pub(super) fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        self.request(Method::GET, path, Option::<&()>::None)?
            .json()
            .map_err(|_| "The project server returned an unexpected response.".into())
    }

    pub(super) fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T, String> {
        self.request(method, path, Some(body))?
            .json()
            .map_err(|_| "The project server returned an unexpected response.".into())
    }

    pub(super) fn download(&self, path: &str) -> Result<Vec<u8>, String> {
        self.request(Method::GET, path, Option::<&()>::None)?
            .bytes()
            .map(|body| body.to_vec())
            .map_err(|_| "The project export could not be downloaded.".into())
    }

    pub(super) fn send_empty(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<(), String> {
        self.request(method, path, Some(body)).map(|_| ())
    }

    fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> Result<reqwest::blocking::Response, String> {
        let url = self
            .base
            .join(&format!("{API_PREFIX}{path}"))
            .map_err(|_| "Invalid project server endpoint.")?;
        let mut request = self.client.request(method, url);
        if !self.token.is_empty() {
            request = request.bearer_auth(&self.token);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().map_err(|_| CONNECTION_UNAVAILABLE)?;
        if response.status().is_success() {
            return Ok(response);
        }
        let message = match response.status().as_u16() {
            401 => SIGN_IN_REQUIRED,
            403 if path == "/auth/exchange" => "Ask a server admin to add your work sign-in email.",
            403 if path.starts_with("/users") => "Only server admins can manage server users.",
            403 => PERMISSION_DENIED,
            404 => PROJECT_UNAVAILABLE,
            405 => METHOD_UNAVAILABLE,
            409 => {
                #[derive(serde::Deserialize)]
                struct FailureBody {
                    code: Option<String>,
                }
                match response
                    .json::<FailureBody>()
                    .ok()
                    .and_then(|body| body.code)
                    .as_deref()
                {
                    Some("retired_team_resource") => {
                        "This team resource is inactive and cannot be assigned to more work."
                    }
                    Some("team_resource_conflict") => TEAM_RESOURCE_CONFLICT,
                    _ => SAVE_CONFLICT,
                }
            }
            413 => {
                "The shared project is too large to save. Remove or resize comment pictures and try again."
            }
            422 => "The server could not apply these changes. Check the values and try again.",
            429 | 500..=599 => SERVER_TEMPORARILY_UNAVAILABLE,
            _ => "The project server could not complete the request.",
        };
        Err(message.into())
    }
}

impl SignIn {
    pub(super) fn complete(self) -> Result<Server, String> {
        let deadline = Instant::now() + CALLBACK_WAIT;
        while Instant::now() < deadline {
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                    let mut line = String::new();
                    let _ = BufReader::new((&stream).take(8192)).read_line(&mut line);
                    let mut words = line.split_whitespace();
                    let callback = match (words.next(), words.next()) {
                        (Some("GET"), Some(path)) if path.starts_with("/callback?") => {
                            Url::parse(&format!("http://127.0.0.1{path}")).ok()
                        }
                        _ => None,
                    };
                    let Some(callback) = callback else {
                        write_callback(
                            &mut stream,
                            "404 Not Found",
                            "This page is for JacaPlan sign-in.",
                        );
                        continue;
                    };
                    if !callback
                        .query_pairs()
                        .any(|(key, value)| key == "state" && value == self.state)
                    {
                        write_callback(
                            &mut stream,
                            "400 Bad Request",
                            "This callback did not match the JacaPlan sign-in request.",
                        );
                        continue;
                    }
                    let code = callback
                        .query_pairs()
                        .find_map(|(key, value)| (key == "code").then(|| value.into_owned()));
                    let Some(code) = code else {
                        write_callback(
                            &mut stream,
                            "400 Bad Request",
                            "Sign-in was cancelled. Return to JacaPlan.",
                        );
                        return Err("Sign-in was cancelled.".into());
                    };
                    let port = self
                        .listener
                        .local_addr()
                        .map_err(|_| "Could not finish sign-in.")?
                        .port();
                    let mut server = self.server;
                    let token: Result<SignInToken, _> = server.send(
                        Method::POST,
                        "/auth/exchange",
                        &SignInExchange {
                            code,
                            verifier: self.verifier,
                            nonce: self.nonce,
                            port,
                        },
                    );
                    match token {
                        Ok(token) => {
                            write_successful_callback(&mut stream);
                            server.token = token.session_token;
                            return Ok(server);
                        }
                        Err(error) => {
                            write_callback(
                                &mut stream,
                                "400 Bad Request",
                                "Sign-in could not be completed. Return to JacaPlan.",
                            );
                            return Err(error);
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(100));
                }
                Err(_) => return Err("Could not receive the sign-in response.".into()),
            }
        }
        Err("Sign-in timed out. Start again when you’re ready.".into())
    }
}

pub(super) fn parse_server_address(url: &str) -> Result<Url, String> {
    let base = Url::parse(url.trim()).map_err(|_| "Enter a valid server address.")?;
    let loopback = match base.host() {
        Some(Host::Ipv4(host)) => host.is_loopback(),
        Some(Host::Ipv6(host)) => host.is_loopback(),
        Some(Host::Domain(host)) => host == "localhost",
        None => false,
    };
    if !(base.scheme() == "https" || base.scheme() == "http" && loopback)
        || base.path() != "/"
        || base.query().is_some()
        || base.fragment().is_some()
        || !base.username().is_empty()
        || base.password().is_some()
    {
        return Err("Enter an HTTPS server address, or an HTTP address on this computer.".into());
    }
    Ok(base)
}

fn random_url_value() -> Result<String, String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Could not start a secure sign-in.")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn write_callback(stream: &mut impl Write, status: &str, body: &str) {
    write_callback_response(stream, status, "text/plain", body);
}

fn write_successful_callback(stream: &mut impl Write) {
    let logo = STANDARD.encode(jacaplan::icon::PNG);
    let body = include_str!("sign_in_success.html").replace("{{logo}}", &logo);
    write_callback_response(stream, "200 OK", "text/html", &body);
}

fn write_callback_response(stream: &mut impl Write, status: &str, content_type: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}; charset=utf-8\r\n\
         Cache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_callback_serves_the_self_contained_confirmation() {
        let mut response = Vec::new();
        write_successful_callback(&mut response);
        let text = std::str::from_utf8(&response).unwrap();
        let (headers, html) = text.split_once("\r\n\r\n").unwrap();

        assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(headers.contains("Content-Type: text/html; charset=utf-8"));
        assert!(headers.contains("Cache-Control: no-store"));
        assert!(headers.contains("Referrer-Policy: no-referrer"));
        assert!(headers.ends_with(&format!("Content-Length: {}", html.len())));
        assert!(html.contains("<h1>Sign-in successful</h1>"));
        assert!(html.contains("Return to the desktop app"));
        let (_, image) = html.split_once("src=\"data:image/png;base64,").unwrap();
        let (encoded, _) = image.split_once('"').unwrap();
        assert_eq!(STANDARD.decode(encoded).unwrap(), jacaplan::icon::PNG);
        assert!(!html.contains("{{logo}}"));
        assert!(headers.contains("default-src 'none'"));
    }
}
