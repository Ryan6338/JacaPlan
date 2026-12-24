//! Private connection between an opted-in desktop window and its MCP adapter.

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac};
#[cfg(feature = "stdio-server")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::Sha256;
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

const VERSION: u8 = 1;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_REQUEST: u64 = 256 * 1024;
const MAX_RESPONSE: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum View {
    Gantt,
    Network,
    Backlog,
    Timeline,
    Calendar,
    Resources,
    TaskUsage,
    TeamPlanner,
    Reports,
    Procurement,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Modifiers {
    pub alt: bool,
    pub control: bool,
    pub shift: bool,
    /// Command on macOS, Control on Windows and Linux.
    pub command: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Primary,
    Secondary,
    Middle,
}

#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    /// Operate a visible widget by its ID from get_live_controls or an exact, unique label.
    Control {
        target: String,
        #[serde(default)]
        action: ControlAction,
    },
    /// Move over a control or menu without clicking it.
    Hover { x: f32, y: f32 },
    Click {
        /// Horizontal position from 0 (left) to 1 (right) in a captured window.
        x: f32,
        /// Vertical position from 0 (top) to 1 (bottom) in a captured window.
        y: f32,
        #[serde(default)]
        button: Button,
        #[serde(default)]
        modifiers: Modifiers,
    },
    Scroll {
        /// Normalized horizontal position in the window.
        x: f32,
        /// Normalized vertical position in the window.
        y: f32,
        /// Content movement in logical points. Positive is right or down.
        #[serde(default)]
        delta_x: f32,
        delta_y: f32,
        #[serde(default)]
        modifiers: Modifiers,
    },
    Key {
        /// Key name, such as Escape, Enter, Tab, ArrowDown, F2, or A.
        key: String,
        #[serde(default)]
        modifiers: Modifiers,
    },
    Text {
        /// Text to type into the focused control. Up to 8 KiB of UTF-8.
        text: String,
    },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ControlAction {
    #[default]
    Click,
    Focus,
    ContextClick,
    Hover,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ControlsQuery {
    /// Case-insensitive substring of a label, role or displayed value.
    pub search: Option<String>,
    pub offset: usize,
    /// Page size from 1 to 200, default 50.
    pub limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct PlanQuery {
    /// Task IDs to read in detail, including dependencies and assignments.
    pub task_ids: Vec<u32>,
    /// Resource IDs to read, including rates and booking totals.
    pub resource_ids: Vec<u32>,
    /// Include up to 50 assignment and overallocation rows per requested resource.
    pub resource_assignment_limit: Option<usize>,
    /// Use the resource's next_offset to continue its assignment and overallocation rows.
    pub resource_assignment_offset: usize,
    /// Include project totals. Defaults to true when no task or resource IDs are supplied.
    pub include_project: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ChangeSet {
    /// Revision returned by a live read of the plan you intend to edit.
    pub expected_revision: String,
    /// One to 100 operations in order. Later operations can refer to earlier additions by alias.
    pub operations: Vec<Value>,
}

#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ApplyPreview {
    /// ID returned by preview_live_changes in this desktop session.
    pub preview_id: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HistoryDirection {
    Undo,
    Redo,
}

#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "stdio-server", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HistoryEdit {
    pub expected_revision: String,
    pub direction: HistoryDirection,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum Request {
    State,
    Controls {
        query: ControlsQuery,
    },
    Capture,
    Tasks {
        offset: usize,
        limit: usize,
        #[serde(default)]
        search: Option<String>,
    },
    Resources {
        offset: usize,
        limit: usize,
        search: Option<String>,
    },
    Plan {
        query: PlanQuery,
    },
    PreviewChanges {
        changes: ChangeSet,
    },
    ApplyPreview {
        preview: ApplyPreview,
    },
    EditPlan {
        changes: ChangeSet,
    },
    ChangeHistory {
        edit: HistoryEdit,
    },
    ShowView {
        view: View,
    },
    SelectTask {
        task_id: u32,
    },
    Input {
        input: Input,
    },
    QueueInput {
        commands: Vec<Input>,
    },
    StopQueue {
        queue_id: u64,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Response {
    Data {
        value: Value,
    },
    Capture {
        png: String,
        width: u32,
        height: u32,
    },
    Error {
        code: String,
        message: String,
    },
}

impl Response {
    pub fn data(value: Value) -> Self {
        Self::Data { value }
    }

    pub fn capture(png: Vec<u8>, width: u32, height: u32) -> Self {
        Self::Capture {
            png: STANDARD.encode(png),
            width,
            height,
        }
    }

    pub fn error(code: &str, message: impl Into<String>) -> Self {
        Self::Error {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Connection {
    version: u8,
    port: u16,
    secret: [u8; 32],
}

/// Holds the connection open for the lifetime of the desktop window.
pub struct Listener {
    path: PathBuf,
    address: SocketAddr,
    stopping: Arc<AtomicBool>,
}

impl Listener {
    pub fn start(
        path: &Path,
        dispatch: impl Fn(Request) -> Response + Send + 'static,
    ) -> Result<Self> {
        let path = path.to_owned();
        ensure!(
            path.is_absolute(),
            "The MCP session file needs an absolute path"
        );
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = socket.local_addr()?;
        let connection = Connection {
            version: VERSION,
            port: address.port(),
            secret: random()?,
        };
        let mut file =
            tempfile::NamedTempFile::new_in(path.parent().context("Missing session directory")?)?;
        serde_json::to_writer(file.as_file_mut(), &connection)?;
        file.persist_noclobber(&path)
            .with_context(|| format!("Creating MCP session file {}", path.display()))?;

        let stopping = Arc::new(AtomicBool::new(false));
        let listener = Self {
            path,
            address,
            stopping: Arc::clone(&stopping),
        };
        thread::Builder::new()
            .name("jacaplan-mcp-desktop".into())
            .spawn(move || {
                for stream in socket.incoming() {
                    if stopping.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        let _ = serve(stream, &connection.secret, &dispatch);
                    }
                }
            })?;
        Ok(listener)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
        let _ = fs::remove_file(&self.path);
    }
}

pub fn call(path: &Path, request: Request) -> Result<Response> {
    let connection: Connection = serde_json::from_reader(
        File::open(path)
            .context("Open JacaPlan with --mcp-session and use that session file")?
            .take(1024),
    )?;
    ensure!(
        connection.version == VERSION,
        "Incompatible JacaPlan live session version"
    );
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, connection.port));
    let mut stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)
        .context("The JacaPlan desktop session is unavailable")?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let client_nonce = random()?;
    stream.write_all(&client_nonce)?;
    let server_nonce = read_nonce(&mut stream)?;
    mac(&connection.secret, b"server", &client_nonce, &server_nonce)
        .verify_slice(&read_nonce(&mut stream)?)
        .context("The JacaPlan desktop session could not be authenticated")?;
    stream.write_all(
        &mac(&connection.secret, b"client", &client_nonce, &server_nonce)
            .finalize()
            .into_bytes(),
    )?;
    write_message(&mut stream, &request, MAX_REQUEST)?;
    stream.set_read_timeout(Some(RESPONSE_TIMEOUT))?;
    read_message(stream, MAX_RESPONSE)
}

fn serve(
    mut stream: TcpStream,
    secret: &[u8; 32],
    dispatch: &impl Fn(Request) -> Response,
) -> Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let client_nonce = read_nonce(&mut stream)?;
    let server_nonce = random()?;
    stream.write_all(&server_nonce)?;
    stream.write_all(
        &mac(secret, b"server", &client_nonce, &server_nonce)
            .finalize()
            .into_bytes(),
    )?;
    mac(secret, b"client", &client_nonce, &server_nonce).verify_slice(&read_nonce(&mut stream)?)?;
    let request = read_message(&mut stream, MAX_REQUEST)?;
    let response = dispatch(request);
    write_message(&mut stream, &response, MAX_RESPONSE)
}

fn random() -> Result<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| anyhow::anyhow!("Generating MCP session secret: {error}"))?;
    Ok(bytes)
}

fn read_nonce(stream: &mut TcpStream) -> Result<[u8; 32]> {
    let mut bytes = [0; 32];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn mac(secret: &[u8; 32], role: &[u8], client: &[u8; 32], server: &[u8; 32]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts 32-byte keys");
    mac.update(b"JacaPlan desktop MCP v1");
    mac.update(role);
    mac.update(client);
    mac.update(server);
    mac
}

fn write_message(stream: &mut TcpStream, message: &impl Serialize, limit: u64) -> Result<()> {
    let bytes = serde_json::to_vec(message)?;
    ensure!(
        (bytes.len() as u64) < limit,
        "The live desktop message is too large"
    );
    stream.write_all(&bytes)?;
    stream.write_all(b"\n")?;
    Ok(())
}

fn read_message<T: DeserializeOwned>(stream: impl Read, limit: u64) -> Result<T> {
    let mut bytes = Vec::new();
    BufReader::new(stream.take(limit)).read_until(b'\n', &mut bytes)?;
    ensure!(
        bytes.last() == Some(&b'\n'),
        "Incomplete or oversized live desktop message"
    );
    Ok(serde_json::from_slice(&bytes)?)
}
