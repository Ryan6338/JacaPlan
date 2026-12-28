// A local-only build cannot construct a project server connection.
use jacaplan_core::server_api::SignInConfig;
pub(crate) const CONNECTION_UNAVAILABLE: &str = "Shared projects require JacaPlan desktop.";
pub(crate) const METHOD_UNAVAILABLE: &str = "Action unavailable.";
pub(crate) const PROJECT_UNAVAILABLE: &str = "Project unavailable.";
pub(crate) const SAVE_CONFLICT: &str = "This project has changed.";
pub(crate) const SERVER_TEMPORARILY_UNAVAILABLE: &str = "Server unavailable.";
pub(crate) const SIGN_IN_REQUIRED: &str = "Sign in required.";
#[derive(Clone)]
pub(crate) struct Server(std::convert::Infallible);
impl Server {
    pub(crate) fn config(&self) -> &SignInConfig {
        match self.0 {}
    }
    pub(crate) fn get<T>(&self, _: &str) -> Result<T, String> {
        match self.0 {}
    }
    pub(crate) fn send<T>(
        &self,
        _: http::Method,
        _: &str,
        _: &impl serde::Serialize,
    ) -> Result<T, String> {
        match self.0 {}
    }
    pub(crate) fn send_empty(
        &self,
        _: http::Method,
        _: &str,
        _: &impl serde::Serialize,
    ) -> Result<(), String> {
        match self.0 {}
    }
}
