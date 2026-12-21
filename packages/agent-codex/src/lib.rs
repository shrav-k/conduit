//! Codex worker and login Resource.
mod client_version;
pub mod guard;
pub mod history;
mod usage;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStderr, ChildStdin, ChildStdout},
    time::{Instant, sleep_until, timeout, timeout_at},
};

pub const CLAUDE: bool = false;
pub const WRAPPER: &str = if CLAUDE {
    "agent-claude-code"
} else {
    "agent-codex"
};
const BASE: [&str; 6] = ["HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER"];
/// The client's home variable.
pub const HOME_VARIABLE: &str = if CLAUDE {
    "CLAUDE_CONFIG_DIR"
} else {
    "CODEX_HOME"
};
/// The home's name inside the object's state directory.
pub const HOME_NAME: &str = "client-home";
/// Codex keeps its login in a file in its home.
pub const CREDENTIAL_STORE: &str = "cli_auth_credentials_store=\"file\"";
/// A stop sends TERM, then KILL after this grace (the full review's order 16).
pub const STOP_GRACE: Duration = Duration::from_secs(2);
/// How long a stop waits after KILL before it names what outlived it.
pub const KILL_WAIT: Duration = Duration::from_secs(1);
/// The note of a stop that could not read the process table.
pub const TREE_UNCONFIRMED: &str =
    "client tree: the process table could not be read, so the stop is unconfirmed";
/// How long the retire hook waits for the client's logout (D53).
pub const LOGOUT_DEADLINE: Duration = Duration::from_secs(60);
/// The retire hook's answer once the client is signed out and its home emptied.
pub const RETIRED: &str = "client signed out and the login Resource's home emptied";
/// Every turn once the retire hook has begun.
pub const RETIRED_REFUSAL: &str = "session retired; implicit restart refused";
/// How long the account hook waits, in all, for Codex's answers (ruling 82, point 1).
pub const ACCOUNT_DEADLINE: Duration = Duration::from_secs(30);
/// The account hook's text where Codex reported a ChatGPT account; the account is not in it.
pub const ACCOUNT_REPORTED: &str = "account hook (account/read): Codex reported a ChatGPT account";
/// The sign-out hook's answer once the client has signed out of the login Resource.
pub const SIGNED_OUT: &str =
    "client signed out of the login Resource; revocation at the vendor is unconfirmed";

/// The login names `codex-login.v1` states.
pub const BROWSER_LOGIN: &str = "browser";
pub const DEVICE_LOGIN: &str = "device";

/// One login `codex-login.v1` states, read from this package's own `contracts.yaml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatedLogin {
    pub name: String,
    pub kind: String,
    pub authorization: String,
    pub client_id: String,
    pub host: Option<String>,
    pub ports: Vec<u16>,
    pub path: Option<String>,
    pub carried: Option<bool>,
    pub issuer: Option<String>,
}

pub fn stated_logins() -> Vec<StatedLogin> {
    parse_stated_logins(include_str!("../contracts.yaml")).unwrap_or_default()
}

#[doc(hidden)]
pub fn parse_stated_logins(contracts: &str) -> Option<Vec<StatedLogin>> {
    let doc = contracts
        .split("\n---\n")
        .find(|doc| doc.lines().any(|line| line == "  name: codex-login.v1"))?;
    let mut lines = doc.lines().skip_while(|line| *line != "  signIn:").skip(1);
    if lines.next()? != "    modelAccount: /modelAccount" || lines.next()? != "    logins:" {
        return None;
    }

    fn quoted(value: &str) -> Option<String> {
        let value = value.strip_prefix('\'')?.strip_suffix('\'')?;
        (!value.is_empty() && !value.contains('\'')).then(|| value.to_owned())
    }

    let mut logins = Vec::new();
    while let Some(line) = lines.next() {
        if line.starts_with("  ") && !line.starts_with("   ") {
            break;
        }
        let name = line.strip_prefix("    - name: ")?;
        let kind = lines.next()?.strip_prefix("      return: ")?;
        let authorization = quoted(lines.next()?.strip_prefix("      authorization: ")?)?;
        let client_id = quoted(lines.next()?.strip_prefix("      clientId: ")?)?;
        let mut login = StatedLogin {
            name: name.to_owned(),
            kind: kind.to_owned(),
            authorization,
            client_id,
            host: None,
            ports: Vec::new(),
            path: None,
            carried: None,
            issuer: None,
        };
        match (name, kind) {
            (BROWSER_LOGIN, "redirect") => {
                let redirect = lines.next()?.strip_prefix("      redirect: {host: ")?;
                let (host, rest) = redirect.split_once(", ports: [")?;
                if host.is_empty() || host.contains([',', ' ', ':', '{', '}']) {
                    return None;
                }
                let (ports, path) = rest.split_once("], path: ")?;
                login.host = Some(host.to_owned());
                let (first, second) = ports.split_once(", ")?;
                login.ports = vec![first.parse().ok()?, second.parse().ok()?];
                login.path = Some(quoted(path.strip_suffix('}')?)?);
                login.carried = Some(
                    lines
                        .next()?
                        .strip_prefix("      carried: ")?
                        .parse()
                        .ok()?,
                );
                login.issuer = Some(quoted(lines.next()?.strip_prefix("      issuer: ")?)?);
            }
            (DEVICE_LOGIN, "device") => {}
            _ => return None,
        }
        logins.push(login);
    }
    logins
        .iter()
        .map(|login| login.name.as_str())
        .eq([BROWSER_LOGIN, DEVICE_LOGIN])
        .then_some(logins)
}

fn parse_login_url(text: &str) -> Option<reqwest::Url> {
    // URL parsing can normalize away an empty user-info field. Check the authority as written.
    if text
        .bytes()
        .any(|byte| byte == b'\\' || byte.is_ascii_control() || byte.is_ascii_whitespace())
    {
        return None;
    }
    let (_, after_scheme) = text.split_once("://")?;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(char::from(0x40)) {
        return None;
    }
    let url = reqwest::Url::parse(text).ok()?;
    let raw_path = after_scheme[authority.len()..].split('?').next()?;
    (url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && raw_path == url.path())
    .then_some(url)
}

pub fn redirect_url_matches(login: &StatedLogin, text: &str) -> bool {
    if login.kind != "redirect" {
        return false;
    }
    let (Some(url), Some(authorization)) =
        (parse_login_url(text), parse_login_url(&login.authorization))
    else {
        return false;
    };
    if url.scheme() != "https" {
        return false;
    }
    let mut params = BTreeMap::new();
    for (name, value) in url.query_pairs() {
        // The pinned CLI adds only these fixed fields to its standard browser URL.
        // A configured workspace restriction or login hint is outside this flow.
        let allowed = match name.as_ref() {
            "client_id"
            | "response_type"
            | "code_challenge_method"
            | "code_challenge"
            | "state"
            | "redirect_uri" => true,
            "scope" => {
                value
                    == "openid profile email offline_access api.connectors.read api.connectors.invoke"
            }
            "id_token_add_organizations" | "codex_cli_simplified_flow" => value == "true",
            "originator" => value == "codex_cli_rs",
            _ => false,
        };
        if !allowed || params.insert(name, value).is_some() {
            return false;
        }
    }
    let param = |name| params.get(name).map(|value| value.as_ref());
    let base64url = |byte: u8| byte.is_ascii_alphanumeric() || b"-_".contains(&byte);
    if url.origin() != authorization.origin()
        || url.path() != authorization.path()
        || authorization.query().is_some()
        || param("client_id") != Some(login.client_id.as_str())
        || param("response_type") != Some("code")
        || param("code_challenge_method") != Some("S256")
        || !param("code_challenge")
            .is_some_and(|value| value.len() == 43 && value.bytes().all(base64url))
        || !param("state").is_some_and(|value| {
            value.len() >= 22
                && value
                    .bytes()
                    .all(|byte| base64url(byte) || b".~".contains(&byte))
        })
    {
        return false;
    }
    let Some(redirect) = param("redirect_uri").and_then(parse_login_url) else {
        return false;
    };
    redirect.scheme() == "http"
        && redirect.query().is_none()
        && redirect.host_str() == login.host.as_deref()
        && redirect
            .port()
            .is_some_and(|port| login.ports.contains(&port))
        && Some(redirect.path()) == login.path.as_deref()
}

/// How long the sign-in hook waits for Codex's login to print its URL.
pub const LOGIN_URL_DEADLINE: Duration = Duration::from_secs(30);
/// How long a started login may wait for the person before the wrapper stops it.
pub const LOGIN_LIMIT: Duration = Duration::from_secs(600);
/// The message of the URL request the hook gives; the controller writes its own (IFC-049).
pub const LOGIN_MESSAGE: &str = "Open this page to sign Codex in for the login Resource.";
pub const DEVICE_REFUSAL: &str = "sign-in hook (device): LGN-004: the device login cannot start yet: its user code has no path to the controller's panel until F83's code path and order 051c's panel exist; ask for the browser login, or for none";
pub const LOGIN_UNKNOWN: &str = "sign-in hook: LGN-004: the asked-for login is not one that codex-login.v1 states; it states browser and device";
pub const RETURN_REFUSAL: &str = "sign-in hook (return): PND-013: this hook takes no return yet, and passed nothing to the login";
pub const LOGIN_WAITING: &str =
    "sign-in hook (browser): the browser login is waiting in the login Resource's home";
pub const LOGIN_ENDED: &str = "sign-in hook (browser): the browser login ended";
pub const STATE_UNKNOWN: &str =
    "sign-in hook (retry): PND-013: no login of this hook's holds that request state";

/// Codex's own login, with the login Resource's home and its file store (review item 4).
pub fn login_arguments() -> Vec<String> {
    ["login", "-c", CREDENTIAL_STORE].map(str::to_owned).into()
}

/// What a sign-in call carried: the login asked for, whether a return came, and, on a retry,
/// the hook's own requestState. The return's value is never read. Its `Debug` shows only
/// which fields are present (D-40).
#[derive(Clone, Default, PartialEq)]
pub struct SignInCall {
    pub login: Option<Value>,
    pub returned: bool,
    pub request_state: Option<String>,
}

/// The sign-in hook's answer: a URL to relay with the hook's requestState, or a text.
/// Its `Debug` shows only the variant, never the URL, its query, the state or the text.
#[derive(Clone, PartialEq, Eq)]
pub enum SignIn {
    Url { url: String, request_state: String },
    Text(String),
}

/// A private sign-in value in `Debug` output.
struct Redacted;

impl std::fmt::Debug for Redacted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

impl std::fmt::Debug for SignInCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignInCall")
            .field("login", &self.login.as_ref().map(|_| Redacted))
            .field("returned", &self.returned)
            .field(
                "request_state",
                &self.request_state.as_ref().map(|_| Redacted),
            )
            .finish()
    }
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignIn::Url { .. } => f
                .debug_struct("Url")
                .field("url", &Redacted)
                .field("request_state", &Redacted)
                .finish(),
            SignIn::Text(_) => f.debug_tuple("Text").field(&Redacted).finish(),
        }
    }
}

const POLL: Duration = Duration::from_millis(20);
const LOGIN_TRACK: Duration = Duration::from_millis(250);
const OUTPUT_SCHEMA_FILE: &str = "output-schema.json";
const OUTPUT_SCHEMA_ERROR: &str =
    "outputSchema (AGENT_OUTPUT_SCHEMA): expected the JSON text of a schema whose type is object";
const EXEC_STRING_LIMIT: usize = 131_072;
// TOML can use six bytes for one character. The argument is tighter than its environment entry.
const MAX_INSTRUCTIONS_CHARS: usize =
    (EXEC_STRING_LIMIT - "developer_instructions=\"\"".len() - 1) / 6;
const MAX_OUTPUT_SCHEMA_CHARS: usize = (EXEC_STRING_LIMIT - "AGENT_OUTPUT_SCHEMA=".len() - 1) / 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    SharedLoginAgent,
    LoginResource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Isolation {
    None,
    Container,
    Vm,
}

impl Isolation {
    fn from_env() -> Result<Self> {
        match std::env::var_os("CONDUIT_ISOLATION")
            .as_deref()
            .map(std::ffi::OsStr::to_str)
        {
            None | Some(Some("none")) => Ok(Self::None),
            Some(Some("container")) => Ok(Self::Container),
            Some(Some("vm")) => Ok(Self::Vm),
            Some(value) => bail!(
                "isolation (CONDUIT_ISOLATION): expected none, container or vm; found {}",
                value.unwrap_or("<invalid encoding>")
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub isolation: Isolation,
    pub program: PathBuf,
    /// Set only by the scripted binary. No runtime option enables synthetic evidence.
    pub scripted_limits: bool,
    pub scripted_reader: Option<guard::ScriptedReader>,
    pub client_provenance: fn(Option<i32>, &fs::File) -> Option<&'static str>,
    pub helper: PathBuf,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub url: String,
    pub identity: PathBuf,
    pub account_services: bool,
    pub model: Option<String>,
    pub timeout: Duration,
    pub directory: Option<PathBuf>,
    pub effort: Option<String>,
    pub instructions: Option<String>,
    pub output_schema: Option<String>,
    pub state_dir: Option<PathBuf>,
    pub mode: Mode,
    pub login_directory: Option<PathBuf>,
    pub configuration_error: Option<String>,
}
impl Config {
    pub fn from_env(mode: Mode) -> Result<Self> {
        let mut c = Self {
            isolation: Isolation::None,
            client_provenance: client_version::provenance,
            scripted_limits: false,
            scripted_reader: None,
            program: if CLAUDE { "claude" } else { "codex" }.into(),
            helper: std::env::current_exe()?,
            cwd: std::env::current_dir()?,
            env: BASE
                .into_iter()
                .filter_map(|k| {
                    std::env::var(k)
                        .ok()
                        .filter(|v| !v.starts_with("()"))
                        .map(|v| (k.to_owned(), v))
                })
                .collect(),
            url: String::new(),
            identity: PathBuf::new(),
            account_services: false,
            model: None,
            timeout: Duration::from_secs(180),
            directory: None,
            effort: None,
            instructions: None,
            output_schema: None,
            state_dir: None,
            mode,
            login_directory: if mode == Mode::SharedLoginAgent {
                std::env::var_os("AGENT_LOGIN_DIRECTORY").map(PathBuf::from)
            } else {
                None
            },
            configuration_error: None,
        };
        let mut validate = || -> Result<()> {
            let required = |key: &str| {
                std::env::var(key)
                    .map_err(|_| anyhow::anyhow!("{key}: missing or invalid encoding"))
            };
            let boolean = |key: &str| -> Result<bool> {
                match required(key)?.as_str() {
                    "true" => Ok(true),
                    "false" => Ok(false),
                    _ => bail!("{key}: expected true or false"),
                }
            };
            c.isolation = Isolation::from_env()?;
            if c.isolation != Isolation::Container {
                c.url = required("CONDUIT_URL")?;
                c.identity = required("CONDUIT_IDENTITY_DIR")?.into();
                c.env.insert("CONDUIT_URL".into(), c.url.clone());
                c.env.insert(
                    "CONDUIT_IDENTITY_DIR".into(),
                    c.identity.display().to_string(),
                );
            }
            if mode != Mode::LoginResource {
                c.account_services = boolean("AGENT_ACCOUNT_SERVICES")?;
                c.model = std::env::var("AGENT_MODEL").ok().filter(|s| !s.is_empty());
                c.instructions = std::env::var_os("AGENT_INSTRUCTIONS")
                    .map(|text| {
                        text.into_string().map_err(|_| {
                            anyhow::anyhow!("instructions (AGENT_INSTRUCTIONS): invalid encoding")
                        })
                    })
                    .transpose()?;
                if let Some(instructions) = &c.instructions {
                    ensure!(
                        (1..=MAX_INSTRUCTIONS_CHARS).contains(&instructions.chars().count()),
                        "instructions (AGENT_INSTRUCTIONS): expected 1 to {MAX_INSTRUCTIONS_CHARS} characters"
                    );
                }
                if let Some(schema) = std::env::var_os("AGENT_OUTPUT_SCHEMA") {
                    let schema = schema.into_string().ok().context(OUTPUT_SCHEMA_ERROR)?;
                    ensure!(
                        serde_json::from_str::<Value>(&schema)
                            .is_ok_and(|schema| schema.is_object() && schema["type"] == "object"),
                        "{OUTPUT_SCHEMA_ERROR}"
                    );
                    ensure!(
                        (1..=MAX_OUTPUT_SCHEMA_CHARS).contains(&schema.chars().count()),
                        "outputSchema (AGENT_OUTPUT_SCHEMA): expected 1 to {MAX_OUTPUT_SCHEMA_CHARS} characters"
                    );
                    c.output_schema = Some(schema);
                }
            }
            let home = home_label(mode);
            let state_dir = std::env::var_os("CONDUIT_HOME")
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from)
                .with_context(|| format!("{home}: CONDUIT_HOME is unset"))?;
            ensure!(
                state_dir.is_absolute(),
                "{home}: CONDUIT_HOME is not an absolute path"
            );
            c.state_dir = Some(state_dir);
            if mode == Mode::LoginResource {
                return Ok(());
            }
            let n = required("AGENT_TURN_DEADLINE_SECONDS")?;
            ensure!(
                !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
                "turnDeadlineSeconds (AGENT_TURN_DEADLINE_SECONDS): expected whole number from 1 to 604800"
            );
            let n: u64 = n.parse().ok().filter(|n| (1..=604800).contains(n))
                    .context("turnDeadlineSeconds (AGENT_TURN_DEADLINE_SECONDS): expected whole number from 1 to 604800")?;
            c.timeout = Duration::from_secs(n);
            if let Some(dir) = std::env::var_os("AGENT_DIRECTORY") {
                let dir = PathBuf::from(dir);
                ensure!(
                    dir.is_absolute(),
                    "directory: not an absolute path: {}",
                    dir.display()
                );
                ensure!(
                    dir.is_dir(),
                    "directory: not an existing directory: {}",
                    dir.display()
                );
                c.directory = Some(dir.canonicalize().with_context(|| {
                    format!("directory: cannot canonicalize: {}", dir.display())
                })?);
            }
            c.effort = std::env::var("AGENT_EFFORT").ok().filter(|s| !s.is_empty());
            if let Some(e) = &c.effort {
                ensure!(
                    e.bytes().all(|b| b.is_ascii_lowercase()),
                    "effort (AGENT_EFFORT): expected lowercase ASCII letters"
                );
            }
            Ok(())
        };
        if let Err(error) = validate() {
            c.configuration_error = Some(format!("invalid configuration: {error}"));
        }
        Ok(c)
    }
    pub fn set_client_program(&mut self, program: &Path) {
        self.program = self.client_directory().join(program);
    }

    fn client_directory(&self) -> &Path {
        self.directory.as_deref().unwrap_or(&self.cwd)
    }
}

const LOGIN_HOME_NAME: &str = "codex-home";
const LOGIN_FILE: &str = "auth.json";
const LOGIN_DIRECTORY_LABEL: &str = "login home (AGENT_LOGIN_DIRECTORY)";

fn home_label(mode: Mode) -> String {
    if mode == Mode::LoginResource {
        "login home (CODEX_HOME)".into()
    } else {
        format!("client home ({HOME_VARIABLE})")
    }
}

/// Resolve and check the object's own home before starting a client.
pub fn client_home(c: &Config) -> Result<PathBuf> {
    resolve_client_home(c, true)
}

fn resolve_client_home(c: &Config, create: bool) -> Result<PathBuf> {
    resolve_home(c.state_dir.as_deref(), c.mode, create)
}

fn resolve_home(state_dir: Option<&Path>, mode: Mode, create: bool) -> Result<PathBuf> {
    use std::io::ErrorKind::NotFound;

    let label = home_label(mode);
    let state_dir = state_dir.with_context(|| format!("{label}: CONDUIT_HOME is unset"))?;
    let state_dir = state_dir
        .canonicalize()
        .ok()
        .filter(|dir| dir.is_dir())
        .with_context(|| format!("{label}: CONDUIT_HOME is not an existing directory"))?;
    let home = state_dir.join(if mode == Mode::LoginResource {
        LOGIN_HOME_NAME
    } else {
        HOME_NAME
    });
    let missing = fs::symlink_metadata(&home).is_err_and(|error| error.kind() == NotFound);
    if missing && create {
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&home)
        };
        #[cfg(not(unix))]
        let created = fs::create_dir(&home);
        created.map_err(|_| anyhow::anyhow!("{label}: cannot create the home in CONDUIT_HOME"))?;
    }
    let home = if missing && !create {
        home
    } else {
        let home = home
            .canonicalize()
            .map_err(|_| anyhow::anyhow!("{label}: the home is not a directory"))?;
        ensure!(
            home.starts_with(&state_dir) && home != state_dir,
            "{label}: the home resolves outside CONDUIT_HOME"
        );
        ensure!(home.is_dir(), "{label}: the home is not a directory");
        home
    };
    if !CLAUDE {
        match fs::symlink_metadata(home.join(".env")) {
            Ok(_) => bail!(
                "{label}: the home holds a .env, which Codex would read into its environment; the wrapper refuses it, since the Agent holds no API key (ruling 83)"
            ),
            Err(error) if error.kind() == NotFound => {}
            Err(_) => bail!("{label}: cannot check the home for a .env"),
        }
        // Codex treats a non-Unicode CODEX_HOME as unset and uses its default home.
        ensure!(
            home.to_str().is_some(),
            "{label}: the canonical home path is not valid Unicode"
        );
    }
    Ok(home)
}

fn login_home(c: &Config) -> Result<PathBuf> {
    let directory = c.login_directory.as_deref().context(
        "login home (AGENT_LOGIN_DIRECTORY): the runner did not give the login Resource's directory",
    )?;
    ensure!(
        directory.is_absolute(),
        "{LOGIN_DIRECTORY_LABEL}: the directory path is not absolute"
    );
    let directory = directory
        .canonicalize()
        .ok()
        .filter(|dir| dir.is_dir())
        .with_context(|| {
            format!("{LOGIN_DIRECTORY_LABEL}: the directory is not an existing directory")
        })?;
    let login_home = directory
        .join(LOGIN_HOME_NAME)
        .canonicalize()
        .ok()
        .filter(|dir| dir.is_dir())
        .with_context(|| {
            format!("{LOGIN_DIRECTORY_LABEL}: codex-home is not an existing directory; set up or sign in the login Resource first")
        })?;
    ensure!(
        login_home.starts_with(&directory) && login_home != directory,
        "{LOGIN_DIRECTORY_LABEL}: codex-home resolves outside the login Resource's directory"
    );
    ensure!(
        login_home.to_str().is_some(),
        "{LOGIN_DIRECTORY_LABEL}: the canonical home path is not valid Unicode"
    );
    Ok(login_home)
}

fn link_login(c: &Config) -> Result<PathBuf> {
    use std::io::ErrorKind::{AlreadyExists, NotFound};

    let login_home = login_home(c)?;
    let target = login_home.join(LOGIN_FILE);
    let home = client_home(c)?;
    let link = home.join(LOGIN_FILE);
    if fs::symlink_metadata(&link).is_err_and(|error| error.kind() == NotFound) {
        match std::os::unix::fs::symlink(&target, &link) {
            Ok(()) => return Ok(home),
            Err(error) if error.kind() == AlreadyExists => {}
            Err(_) => bail!(
                "client home ({HOME_VARIABLE}): cannot link auth.json to the login Resource's file"
            ),
        }
    }
    let existing = match fs::read_link(&link) {
        Ok(existing) => existing,
        Err(_) if fs::symlink_metadata(&link).is_ok_and(|meta| !meta.file_type().is_symlink()) => {
            bail!(
                "client home ({HOME_VARIABLE}): auth.json is a file, not the login Resource's link; the wrapper replaces no login"
            );
        }
        Err(_) => bail!("client home ({HOME_VARIABLE}): cannot check auth.json"),
    };
    // Path components would hide a trailing slash or dot, which cannot resolve to the file.
    let final_component = existing
        .as_os_str()
        .as_encoded_bytes()
        .rsplit(|byte| *byte == b'/')
        .next();
    ensure!(
        final_component == Some(LOGIN_FILE.as_bytes())
            && home
                .join(existing)
                .parent()
                .and_then(|dir| dir.canonicalize().ok())
                .as_deref()
                == Some(&login_home),
        "client home ({HOME_VARIABLE}): auth.json links somewhere other than the login Resource's file"
    );
    Ok(home)
}
/// The client's own logout, run with the login Resource's home alone (order 050g).
pub fn logout_arguments() -> Vec<String> {
    if CLAUDE {
        vec!["auth".into(), "logout".into()]
    } else {
        vec!["logout".into(), "-c".into(), CREDENTIAL_STORE.into()]
    }
}

/// Codex's app-server on stdio, with the login Resource's home and its file store (ruling 82, point 1).
pub fn account_arguments() -> Vec<String> {
    ["app-server", "--stdio", "-c", CREDENTIAL_STORE]
        .map(str::to_owned)
        .into()
}

/// Codex's refresh endpoint override, set on the account check, usage-limit read and
/// guard read children, and stripped from every other child (ruling 86, point 5).
pub const REFRESH_OVERRIDE_VARIABLE: &str = "CODEX_REFRESH_TOKEN_URL_OVERRIDE";
/// An endpoint that never resolves (RFC 6761), so that the check completes no refresh.
pub const REFRESH_BLOCKED: &str = "https://refresh.invalid/oauth/token";
/// Codex's revoke endpoint override, stripped from every child's environment, the account
/// check's included, so that no template can send the stored tokens where it chooses.
pub const REVOKE_OVERRIDE_VARIABLE: &str = "CODEX_REVOKE_TOKEN_URL_OVERRIDE";

/// What the account hook reports: the account Codex gave, or none, and a text that names the
/// step and the cause and never a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountReport {
    pub account: Option<String>,
    pub text: String,
}

fn empty_home(home: &Path, mode: Mode) -> Result<()> {
    fn remove_entries(home: &Path) -> io::Result<()> {
        for entry in fs::read_dir(home)? {
            let path = entry?.path();
            if fs::symlink_metadata(&path)?.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }
    remove_entries(home).map_err(|_| anyhow::anyhow!("{}: cannot empty the home", home_label(mode)))
}

enum Reply {
    Result(Value),
    Failed(String),
    Eof,
}

async fn ask(
    input: &mut ChildStdin,
    lines: &mut Lines<BufReader<tokio::io::Take<ChildStdout>>>,
    id: u64,
    method: &str,
    params: Value,
) -> Reply {
    let request = json!({"id": id, "method": method, "params": params});
    if input
        .write_all(format!("{request}\n").as_bytes())
        .await
        .is_err()
        || input.flush().await.is_err()
    {
        return Reply::Eof;
    }
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(mut message) = serde_json::from_str::<Value>(&line) else {
            return Reply::Failed("invalid answer".into());
        };
        if message.get("method").is_some() {
            continue;
        }
        if message["id"] != json!(id) {
            return Reply::Failed("invalid answer".into());
        }
        if let Some(error) = message.get("error") {
            let cause = match error["code"].as_i64() {
                Some(code) => format!("error answer, code {code}"),
                None => "error answer".into(),
            };
            return Reply::Failed(cause);
        }
        return match message.get_mut("result") {
            Some(result) => Reply::Result(result.take()),
            None => Reply::Failed("invalid answer".into()),
        };
    }
    Reply::Eof
}

fn account_answer(result: &Value) -> Option<AccountReport> {
    let none = |cause: &str| AccountReport {
        account: None,
        text: format!("account hook (account/read): no account: {cause}"),
    };
    let account = result.as_object()?.get("account")?;
    if account.is_null() {
        return Some(none("Codex answered with none"));
    }
    let account = account.as_object()?;
    if account.get("type")?.as_str()? != "chatgpt" {
        return Some(none("the login is not a ChatGPT login"));
    }
    match account.get("email")? {
        Value::String(email) if !email.is_empty() => Some(AccountReport {
            account: Some(email.clone()),
            text: ACCOUNT_REPORTED.into(),
        }),
        Value::String(_) | Value::Null => Some(none("the ChatGPT login names no email")),
        _ => None,
    }
}

enum AppServerDeadline<'a> {
    Account(Duration),
    RateLimit(Instant, Arc<client_version::Verified>),
    // Guard sends excludeResetCreditDetails and waits for cleanup only until the read deadline.
    Guard(
        Duration,
        Option<Duration>,
        &'a client_version::Cache,
        &'a mut Option<String>,
    ),
}

#[derive(Debug)]
struct ReadTimedOut;
impl std::fmt::Display for ReadTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("guard hook (read): read timed out")
    }
}
impl std::error::Error for ReadTimedOut {}

async fn read_app_server<T>(
    c: &Config,
    home: &Path,
    tree: &ClientTree,
    mut deadline: AppServerDeadline<'_>,
    method: &str,
    params: Value,
    decode: impl FnOnce(&Value) -> Option<T>,
) -> Result<T> {
    let now = Instant::now();
    let (until, budget) = match deadline {
        AppServerDeadline::Account(budget) | AppServerDeadline::Guard(budget, ..) => {
            (now + budget, budget)
        }
        AppServerDeadline::RateLimit(until, _) => {
            let budget = until.saturating_duration_since(now);
            ensure!(!budget.is_zero(), "account hook: no time left for the read");
            (until, budget)
        }
    };
    let start_error = "account hook (start): client did not start";
    ensure!(
        c.client_directory().is_dir(),
        "{start_error}: the client directory is gone"
    );
    let mut request_budget = None;
    let client = match &deadline {
        AppServerDeadline::Account(_) => {
            client_version::check_login(c, tree, home, until, start_error).await?
        }
        AppServerDeadline::RateLimit(_, client) => {
            client.revalidate(c, until).await?;
            Arc::clone(client)
        }
        AppServerDeadline::Guard(_, request, cache, _) => {
            request_budget = *request;
            // Invalidate first. Only a confirmed reader may refill the cache.
            let previous = timeout_at(until, cache.lock())
                .await
                .map_err(|_| ReadTimedOut)?
                .take();
            // A failed version probe must still reap its launcher after the
            // deadline. Only the guard stops waiting for it.
            let (config, tree, home) = (c.clone(), tree.clone(), home.to_owned());
            let check = tokio::spawn(async move {
                client_version::check_reader(&config, &tree, home, until, previous).await
            });
            let verified = timeout_at(until, check).await.map_err(|_| ReadTimedOut)??;
            ensure!(Instant::now() < until, ReadTimedOut);
            verified?
        }
    };
    let (mut child, mut input, mut lines, pid, start) = {
        let mut state = tree.0.lock().unwrap();
        ensure!(!state.closed, "{start_error}");
        let mut command = client.command(c, home, &account_arguments())?;
        ensure!(Instant::now() < until, ReadTimedOut);
        let mut child = command
            .env(REFRESH_OVERRIDE_VARIABLE, REFRESH_BLOCKED)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| anyhow::anyhow!(start_error))?;
        let pid = child.id().context(start_error)? as i32;
        let start = process(pid).ok().flatten().map(|p| p.start);
        state.groups.insert(pid, start);
        let input = child.stdin.take().context(start_error)?;
        let lines =
            BufReader::new(child.stdout.take().context(start_error)?.take(1024 * 1024)).lines();
        (child, input, lines, pid, start)
    };

    let guard = matches!(deadline, AppServerDeadline::Guard(..));
    let verified = async {
        let confirm_by = match deadline {
            AppServerDeadline::Guard(..) => until,
            _ => client_version::check_deadline(until),
        };
        client.confirm(c, pid, confirm_by).await?;
        ensure!(
            resolve_client_home(c, false)? == home && Instant::now() < until,
            client_version::Lost
        );
        if let AppServerDeadline::Guard(_, _, cache, ref mut observed) = deadline {
            let mut cached = timeout_at(until, cache.lock())
                .await
                .map_err(|_| ReadTimedOut)?;
            ensure!(Instant::now() < until, ReadTimedOut);
            **observed = Some(client.version.clone());
            *cached = Some(client.clone());
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let tree = tree.clone();
    let cleanup = move |mut child: Child, input: ChildStdin, seen| async move {
        let _keep_alive = client;
        let stop = tree.stop_group(pid, start, seen).await;
        drop(input);
        let _ = child.kill().await;
        let _ = child.wait().await;
        stop
    };

    if let Err(error) = verified {
        let expired = guard && Instant::now() >= until;
        let _ = finish_read(
            cleanup(child, input, BTreeMap::new()),
            guard.then_some(until),
        )
        .await;
        return Err(if expired { ReadTimedOut.into() } else { error });
    }

    let mut request_timeout = false;
    let mut step = "initialize";
    let reply = timeout_at(until, async {
        match ask(
            &mut input,
            &mut lines,
            1,
            step,
            json!({
                "clientInfo": {"name": WRAPPER, "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"experimentalApi": false},
            }),
        )
        .await
        {
            Reply::Result(_) => {}
            other => return other,
        }
        if input
            .write_all(b"{\"method\":\"initialized\"}\n")
            .await
            .is_err()
            || input.flush().await.is_err()
        {
            return Reply::Eof;
        }
        step = method;
        let request = ask(&mut input, &mut lines, 2, step, params);
        match request_budget {
            None => request.await,
            Some(budget) => match timeout(budget, request).await {
                Ok(reply) => reply,
                Err(_) => {
                    request_timeout = true;
                    Reply::Eof
                }
            },
        }
    })
    .await;
    let mut seen = BTreeMap::new();
    let mut scan_failed = false;
    // Timeout polls the exchange first. A buffered reply can win that poll
    // even when the deadline has passed. Never timestamp it as a fresh read.
    let expired = || guard && Instant::now() >= until;
    let guard_timed_out = expired() || request_timeout || (guard && reply.is_err());
    let answer = match reply {
        _ if guard_timed_out => Err("read timed out".into()),
        Err(_) => Err(format!("no answer within {} seconds", budget.as_secs())),
        Ok(Reply::Eof) => {
            // Read the tree before the exit wait, so a descendant reparented by the exit is found.
            match scan_group(pid, start) {
                Some(found) => seen = found,
                None => scan_failed = true,
            }
            let cause = if matches!(deadline, AppServerDeadline::RateLimit(..)) {
                "EOF before answer".into()
            } else {
                let exit_by = Instant::now() + EXIT_WAIT;
                let exit_by = if guard { exit_by.min(until) } else { exit_by };
                match timeout_at(exit_by, child.wait()).await {
                    Ok(Ok(status)) => exit_cause(status),
                    Ok(Err(_)) => "client exit: status unknown".into(),
                    Err(_) => "EOF before answer".into(),
                }
            };
            Err(cause)
        }
        Ok(Reply::Failed(cause)) => Err(cause),
        Ok(Reply::Result(result)) => decode(&result).ok_or_else(|| "invalid answer".into()),
    };
    let guard_timed_out = guard_timed_out || (answer.is_ok() && expired());
    let cleanup = cleanup(child, input, seen);
    let stop_note = if matches!(deadline, AppServerDeadline::RateLimit(..)) {
        // Optional metadata must not extend the turn while the probe's group is stopped.
        tokio::spawn(cleanup);
        None
    } else {
        let stop = finish_read(cleanup, guard.then_some(until)).await?;
        if scan_failed {
            StopReport::UNCONFIRMED.note()
        } else {
            stop.and_then(|report| report.note())
        }
    };
    if guard_timed_out {
        return Err(ReadTimedOut.into());
    }
    match (answer, stop_note) {
        (Ok(report), None) => Ok(report),
        (Ok(_), Some(note)) => bail!("account hook (stop): {note}"),
        (Err(cause), note) => {
            let text = format!("account hook ({step}): {cause}");
            bail!(match note {
                Some(note) => append_stop_note(Some(text), &note),
                None => text,
            });
        }
    }
}

async fn finish_read(
    cleanup: impl Future<Output = StopReport> + Send + 'static,
    guard_until: Option<Instant>,
) -> Result<Option<StopReport>> {
    let Some(until) = guard_until else {
        return Ok(Some(cleanup.await));
    };
    // Bound the join, never cancel the stop. The task owns the child
    // through the stop lock, TERM and KILL grace periods and reaping.
    Ok(timeout_at(until, tokio::spawn(cleanup))
        .await
        .ok()
        .transpose()?)
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
pub fn helper_command(config: &Config) -> String {
    let cmd = format!(
        "{} --headers-helper",
        quote(&config.helper.display().to_string())
    );
    if CLAUDE {
        cmd
    } else {
        format!(
            "{cmd} --identity-dir {}",
            quote(&config.identity.display().to_string())
        )
    }
}
/// The sole credential-reading path. Errors never include the token or file contents.
pub fn header(dir: &Path) -> Result<Value> {
    let token = fs::read_to_string(dir.join("token")).context("cannot read run token")?;
    let token = token.trim();
    ensure!(
        !token.is_empty() && !token.contains(['\r', '\n']),
        "invalid run token"
    );
    Ok(json!({"Authorization": format!("Bearer {token}")}))
}
pub fn prepare(c: &Config) -> Result<()> {
    if let Some(schema) = &c.output_schema {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(c.cwd.join(OUTPUT_SCHEMA_FILE))?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file() && metadata.nlink() == 1,
            "output schema must be a regular file with exactly one link"
        );
        file.set_len(0)?;
        io::Write::write_all(&mut file, schema.as_bytes())?;
    }
    Ok(())
}
pub fn arguments(c: &Config, thread: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = [
        "exec",
        "--sandbox",
        match c.isolation {
            Isolation::Container => "danger-full-access",
            Isolation::Vm if c.directory.is_none() => "read-only",
            _ => "workspace-write",
        },
        "--color",
        "never",
    ]
    .map(str::to_owned)
    .into();
    if let Some(model) = &c.model {
        args.extend(["--model".into(), model.clone()]);
    }
    args.extend(["--cd".into(), c.client_directory().display().to_string()]);
    if thread.is_some() {
        args.push("resume".into());
    }
    args.extend(
        [
            "--ignore-user-config",
            "--strict-config",
            "--ignore-rules",
            "--skip-git-repo-check",
            "--json",
        ]
        .map(str::to_owned),
    );
    args.extend([
        if c.account_services {
            "--enable"
        } else {
            "--disable"
        }
        .into(),
        "apps".into(),
    ]);
    for feature in [
        "shell_tool",
        "unified_exec",
        "browser_use",
        "browser_use_external",
        "in_app_browser",
        "computer_use",
        "multi_agent",
        "multi_agent_v2",
        "multi_agent_v2_dynamic_tools",
        "hooks",
        "plugins",
        "view_image",
        "goals",
        "image_generation",
        "memories",
    ] {
        if c.directory.is_some() && matches!(feature, "shell_tool" | "unified_exec" | "view_image")
        {
            continue;
        }
        args.extend(["--disable".into(), feature.into()]);
    }
    if c.mode == Mode::SharedLoginAgent {
        args.extend(["--disable".into(), "use_agent_identity".into()]);
    }
    if c.isolation != Isolation::Container {
        for setting in [
            format!("mcp_servers.controller.url={}", json!(c.url)),
            format!(
                "mcp_servers.controller.http_headers_helper={}",
                json!(helper_command(c))
            ),
            "mcp_servers.controller.startup_readiness=\"connection\"".into(),
            "mcp_servers.controller.required=true".into(),
            "mcp_servers.controller.default_tools_approval_mode=\"approve\"".into(),
            format!(
                "mcp_servers.controller.tool_timeout_sec={}",
                c.timeout.as_secs()
            ),
        ] {
            args.extend(["-c".into(), setting]);
        }
        if c.isolation == Isolation::None || c.directory.is_some() {
            args.extend([
                "-c".into(),
                "sandbox_workspace_write.network_access=true".into(),
            ]);
        }
    }
    for setting in [
        "approval_policy=\"never\"".into(),
        "analytics.enabled=false".into(),
        if c.directory.is_some() && c.account_services {
            "web_search=\"live\""
        } else {
            "web_search=\"disabled\""
        }
        .into(),
        "project_doc_max_bytes=0".into(),
        "skills.include_instructions=false".into(),
    ] {
        args.extend(["-c".into(), setting]);
    }
    args.extend(["-c".into(), CREDENTIAL_STORE.into()]);
    if let Some(effort) = &c.effort {
        args.extend([
            "-c".into(),
            format!("model_reasoning_effort={}", json!(effort)),
        ]);
    }
    if let Some(instructions) = &c.instructions {
        let text = json!(instructions).to_string().replace('\u{7f}', "\\u007f");
        args.extend(["-c".into(), format!("developer_instructions={text}")]);
    }
    if c.output_schema.is_some() {
        args.extend([
            "--output-schema".into(),
            c.cwd.join(OUTPUT_SCHEMA_FILE).display().to_string(),
        ]);
    }
    if let Some(thread) = thread {
        args.push(thread.into());
    }
    args.push("-".into());
    args
}
const EXIT_WAIT: Duration = Duration::from_secs(2);
const LOGIN_LAPSE_TEXTS: &[&str] = &[
    "login",
    "log in",
    "credential",
    "refresh token",
    "refresh_token",
    "sign in again",
    "signed in to another account",
];
const ERROR_CLASSES: &[(&str, &[&str])] = &[
    ("usage-limit", &["usage limit", "usage_limit", "quota"]),
    (
        "rate-limit",
        &["rate limit", "rate_limit", "too many requests", "429"],
    ),
    (
        "authentication",
        &["authentication", "unauthorized", "401", "api key"],
    ),
    (
        "context-window",
        &[
            "context window",
            "context_window",
            "context length",
            "context_length",
            "prompt is too long",
        ],
    ),
    (
        "network",
        &[
            "network",
            "connection",
            "disconnected",
            "error sending request",
            "timed out",
            "timeout",
            "dns",
            "getaddrinfo",
            "econnreset",
            "econnrefused",
            "enotfound",
            "unreachable",
            "fetch failed",
        ],
    ),
];
/// A shared login could not be used. No client message is carried to the caller.
#[derive(Debug)]
pub struct LoginLapsed;

impl std::fmt::Display for LoginLapsed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("client failure: authentication")
    }
}

impl std::error::Error for LoginLapsed {}

fn controller_mcp_failure(text: &str) -> bool {
    let words: Vec<_> = text
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(3).any(|phrase| {
        matches!(
            phrase,
            ["controller", "mcp", "server"] | ["mcp", "server", "controller"]
        )
    }) || words.windows(4).any(|phrase| {
        matches!(
            phrase,
            ["mcp", "client", "for", "controller"]
                | ["mcp", "server", "for" | "named", "controller"]
        )
    })
}

fn client_failure(text: Option<&str>, mode: Mode) -> anyhow::Error {
    let text = text.unwrap_or_default().to_ascii_lowercase();
    let lapse = LOGIN_LAPSE_TEXTS.iter().any(|needle| text.contains(needle));
    let class = ERROR_CLASSES
        .iter()
        .find(|(class, needles)| {
            (*class == "authentication" && lapse)
                || needles.iter().any(|needle| text.contains(needle))
        })
        .map_or("other", |(class, _)| *class);
    if mode == Mode::SharedLoginAgent
        && class == "authentication"
        && lapse
        && !controller_mcp_failure(&text)
    {
        LoginLapsed.into()
    } else {
        anyhow::anyhow!("client failure: {class}")
    }
}
fn exit_cause(status: std::process::ExitStatus) -> String {
    if let Some(code) = status.code() {
        return format!("client exit: status {code}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!("client exit: signal {signal}");
        }
    }
    "client exit: status unknown".into()
}
struct Process {
    pid: i32,
    parent: i32,
    group: i32,
    start: u64,
    zombie: bool,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_stat(pid: i32, text: &str) -> Option<Process> {
    let mut fields = text.rsplit_once(')')?.1.split_ascii_whitespace();
    let zombie = matches!(fields.next()?, "Z" | "X");
    let parent = fields.next()?.parse().ok()?;
    let group = fields.next()?.parse().ok()?;
    let start = fields.nth(16)?.parse().ok()?;
    Some(Process {
        pid,
        parent,
        group,
        start,
        zombie,
    })
}

#[cfg(target_os = "linux")]
fn processes() -> io::Result<Vec<Process>> {
    let mut table = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let name = entry?.file_name();
        if let Some(name) = name.to_str()
            && name.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(pid) = name.parse()
            && let Some(p) = process(pid)?
        {
            table.push(p);
        }
    }
    // A working procfs always shows the wrapper itself; without it the table is not read.
    if !table.iter().any(|p| p.pid == std::process::id() as i32) {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(table)
}

#[cfg(target_os = "linux")]
fn process(pid: i32) -> io::Result<Option<Process>> {
    Ok(fs::read(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|line| parse_stat(pid, &String::from_utf8_lossy(&line))))
}

#[cfg(target_os = "macos")]
fn processes() -> io::Result<Vec<Process>> {
    // A null buffer asks for an estimate. Leave room for new PIDs and retry if filled.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Err(io::Error::last_os_error());
    }
    let mut capacity = count as usize * 2;
    loop {
        let bytes = i32::try_from(capacity * std::mem::size_of::<libc::pid_t>())
            .map_err(io::Error::other)?;
        let mut pids = vec![0; capacity];
        let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if count <= 0 {
            return Err(io::Error::last_os_error());
        }
        if (count as usize) < capacity {
            pids.truncate(count as usize);
            return Ok(pids
                .into_iter()
                .filter(|&pid| pid > 0)
                .filter_map(|pid| process(pid).ok().flatten())
                .collect());
        }
        capacity *= 2;
    }
}

#[cfg(target_os = "macos")]
fn process(pid: i32) -> io::Result<Option<Process>> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // Argument 1 includes zombies. Only tree and lifetime fields leave this read.
    let count = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            1,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if count != size {
        return Ok(None);
    }
    let info = unsafe { info.assume_init() };
    Ok(Some(Process {
        pid,
        parent: info.pbi_ppid as i32,
        group: info.pbi_pgid as i32,
        start: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        zombie: info.pbi_status == libc::SZOMB,
    }))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn processes() -> io::Result<Vec<Process>> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process(_: i32) -> io::Result<Option<Process>> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The client's tree, and the lock that lets one stop of it run at a time.
#[derive(Clone, Default)]
pub struct ClientTree(Arc<Mutex<TreeState>>, Arc<tokio::sync::Mutex<()>>);

#[derive(Default)]
struct TreeState {
    groups: BTreeMap<i32, Option<u64>>,
    seen: BTreeMap<i32, u64>,
    closed: bool,
}

struct TreeReading {
    pids: Vec<i32>,
    unconfirmed: bool,
}

#[derive(Default)]
struct SignalDelivery {
    direct: BTreeSet<(i32, u64)>,
    via_group: BTreeMap<(i32, u64), i32>,
}

impl SignalDelivery {
    fn signal(&mut self, p: &Process, signal: i32, via_group: bool) {
        let identity = (p.pid, p.start);
        if via_group {
            self.via_group.insert(identity, p.group);
        }
        // A process can leave a group between sampling it and signalling the group.
        if self.via_group.get(&identity) == Some(&p.group) {
            return;
        }
        self.via_group.remove(&identity);
        if !self.direct.contains(&identity)
            && process(p.pid).is_ok_and(|entry| {
                entry.is_some_and(|current| !current.zombie && current.start == p.start)
            })
            && unsafe { libc::kill(p.pid, signal) } == 0
        {
            self.direct.insert(identity);
        }
    }
}

impl TreeReading {
    fn into_report(mut self) -> StopReport {
        self.pids.sort_unstable();
        StopReport {
            survivors: self.pids,
            unconfirmed: self.unconfirmed,
        }
    }
}

impl TreeState {
    fn for_group(group: i32, start: u64, seen: BTreeMap<i32, u64>) -> Self {
        Self {
            groups: BTreeMap::from([(group, Some(start))]),
            seen,
            ..Self::default()
        }
    }

    fn find(&mut self, table: Vec<Process>) -> Vec<Process> {
        let starts: BTreeMap<_, _> = table.iter().map(|p| (p.pid, p.start)).collect();
        let live_groups: BTreeSet<_> = table
            .iter()
            .filter(|p| !p.zombie)
            .map(|p| p.group)
            .collect();
        self.groups.retain(|group, start| {
            live_groups.contains(group)
                && !matches!((start, starts.get(group)), (Some(old), Some(new)) if old != new)
        });

        let own_pid = std::process::id() as i32;
        let mut found = BTreeMap::new();
        let mut remaining: Vec<_> = table
            .iter()
            .filter(|p| !p.zombie && p.pid != own_pid)
            .collect();
        remaining.retain(|p| {
            if matches!(self.groups.get(&p.group), Some(Some(_)))
                || self.seen.get(&p.pid) == Some(&p.start)
            {
                found.insert(p.pid, p.start);
                false
            } else {
                true
            }
        });
        loop {
            let before = found.len();
            remaining.retain(|p| {
                if found.contains_key(&p.parent) {
                    found.insert(p.pid, p.start);
                    false
                } else {
                    true
                }
            });
            if found.len() == before {
                break;
            }
        }
        self.seen = found;
        table
            .into_iter()
            .filter(|p| self.seen.contains_key(&p.pid))
            .collect()
    }
}

impl ClientTree {
    /// Two stops of one tree never run at once. A stop waits for the one running; once the
    /// wrapper's TERM stop (`close`) has begun, any other stop waits for good, since TERM's
    /// stop ends in the wrapper's exit.
    pub async fn stop(&self, close: bool) -> StopReport {
        if close {
            self.0.lock().unwrap().closed = true;
        } else if self.0.lock().unwrap().closed {
            return std::future::pending().await;
        }
        let running = self.1.lock().await;
        let (superseded, empty) = {
            let state = self.0.lock().unwrap();
            (
                state.closed && !close,
                state.groups.is_empty() && state.seen.is_empty(),
            )
        };
        if superseded {
            drop(running);
            return std::future::pending().await;
        }
        if empty {
            return StopReport::default();
        }

        let mut term = SignalDelivery::default();
        match self.read_and_signal(libc::SIGTERM, true, &mut term) {
            Ok(reading) if reading.pids.is_empty() => return reading.into_report(),
            Ok(_) => {}
            Err(_) => return self.unconfirmed_stop(None).await,
        }
        let term_until = Instant::now() + STOP_GRACE;
        match self.poll(libc::SIGTERM, &mut term, term_until).await {
            Ok(reading) if reading.pids.is_empty() => return reading.into_report(),
            Ok(_) => {}
            Err(_) => return self.unconfirmed_stop(Some(term_until)).await,
        }

        let mut kill = SignalDelivery::default();
        match self.read_and_signal(libc::SIGKILL, true, &mut kill) {
            Ok(reading) if reading.pids.is_empty() => return reading.into_report(),
            Ok(_) => {}
            Err(_) => return self.unconfirmed_stop(Some(term_until)).await,
        }
        let kill_until = Instant::now() + KILL_WAIT;
        match self.poll(libc::SIGKILL, &mut kill, kill_until).await {
            Ok(reading) => reading.into_report(),
            Err(_) => {
                sleep_until(kill_until).await;
                StopReport::UNCONFIRMED
            }
        }
    }

    /// Stop one group's tree, keeping the other groups and their discovery state intact. `seen`
    /// holds identities that an earlier `scan_group` of this group found.
    pub async fn stop_group(
        &self,
        group: i32,
        start: Option<u64>,
        seen: BTreeMap<i32, u64>,
    ) -> StopReport {
        if self.0.lock().unwrap().closed {
            return std::future::pending().await;
        }
        let running = self.1.lock().await;
        if self.0.lock().unwrap().closed {
            drop(running);
            return std::future::pending().await;
        }
        let Some(start) = start else {
            return StopReport::UNCONFIRMED;
        };
        let mut state = TreeState::for_group(group, start, seen);
        let mut survivors = Vec::new();
        for (signal, grace) in [(libc::SIGTERM, STOP_GRACE), (libc::SIGKILL, KILL_WAIT)] {
            let mut delivery = SignalDelivery::default();
            let mut first = true;
            let mut until: Option<Instant> = None;
            loop {
                let Ok(table) = processes() else {
                    return StopReport::UNCONFIRMED;
                };
                let found = state.find(table);
                if found.is_empty() {
                    let mut tree = self.0.lock().unwrap();
                    if tree.groups.get(&group) == Some(&Some(start)) {
                        tree.groups.remove(&group);
                    }
                    return StopReport::default();
                }
                let group_signalled = first
                    && state.groups.contains_key(&group)
                    && signal_group(group, start, signal, false);
                for p in &found {
                    delivery.signal(p, signal, group_signalled && p.group == group);
                }
                let until = *until.get_or_insert_with(|| Instant::now() + grace);
                if Instant::now() >= until {
                    survivors = found.into_iter().map(|p| p.pid).collect();
                    break;
                }
                first = false;
                sleep_until(until.min(Instant::now() + POLL)).await;
            }
        }
        TreeReading {
            pids: survivors,
            unconfirmed: false,
        }
        .into_report()
    }

    /// Record a group that this tree may need to stop.
    pub fn record_group(&self, pid: i32) -> bool {
        let mut state = self.0.lock().unwrap();
        if state.closed {
            return false;
        }
        state
            .groups
            .insert(pid, process(pid).ok().flatten().map(|p| p.start));
        true
    }

    async fn poll(
        &self,
        signal: i32,
        delivery: &mut SignalDelivery,
        until: Instant,
    ) -> io::Result<TreeReading> {
        loop {
            sleep_until(until.min(Instant::now() + POLL)).await;
            let reading = self.read_and_signal(signal, false, delivery)?;
            if reading.pids.is_empty() || Instant::now() >= until {
                return Ok(reading);
            }
        }
    }

    fn read_and_signal(
        &self,
        signal: i32,
        signal_groups: bool,
        delivery: &mut SignalDelivery,
    ) -> io::Result<TreeReading> {
        let mut state = self.0.lock().unwrap();
        let found = state.find(processes()?);
        let mut groups_signalled = BTreeSet::new();
        if signal_groups && !found.is_empty() {
            for (&group, &start) in &state.groups {
                if let Some(start) = start
                    && signal_group(group, start, signal, false)
                {
                    groups_signalled.insert(group);
                }
            }
        }
        for p in &found {
            delivery.signal(
                p,
                signal,
                signal == libc::SIGTERM && groups_signalled.contains(&p.group),
            );
        }
        Ok(TreeReading {
            pids: found.into_iter().map(|p| p.pid).collect(),
            unconfirmed: state.groups.values().any(Option::is_none),
        })
    }

    async fn unconfirmed_stop(&self, term_until: Option<Instant>) -> StopReport {
        let term_until = match term_until {
            Some(until) => until,
            None if self.signal_confirmed_groups(libc::SIGTERM) => Instant::now() + STOP_GRACE,
            None => return StopReport::UNCONFIRMED,
        };
        sleep_until(term_until).await;
        self.signal_confirmed_groups(libc::SIGKILL);
        tokio::time::sleep(KILL_WAIT).await;
        StopReport::UNCONFIRMED
    }

    fn signal_confirmed_groups(&self, signal: i32) -> bool {
        let state = self.0.lock().unwrap();
        let mut sent = false;
        for (&group, &start) in &state.groups {
            if let Some(start) = start {
                sent |= signal_group(group, start, signal, true);
            }
        }
        sent
    }
}

/// One reading of a group's tree, seeded from that group alone, as `stop_group` reads it.
/// Returns `None` without a known start time or if the process table cannot be read.
fn scan_group(group: i32, start: Option<u64>) -> Option<BTreeMap<i32, u64>> {
    let start = start?;
    let table = processes().ok()?;
    let mut state = TreeState::for_group(group, start, BTreeMap::new());
    state.find(table);
    Some(state.seen)
}

fn signal_group(group: i32, start: u64, signal: i32, require_leader: bool) -> bool {
    group > 0
        && group != unsafe { libc::getpgrp() }
        && process(group).is_ok_and(|entry| entry.map_or(!require_leader, |p| p.start == start))
        && unsafe { libc::kill(-group, signal) } == 0
}

pub fn survivor_note(pids: &[i32]) -> Option<String> {
    if pids.is_empty() {
        return None;
    }
    let mut pids = pids.to_vec();
    pids.sort_unstable();
    let list: Vec<_> = pids.iter().map(i32::to_string).collect();
    Some(format!(
        "client tree: PIDs {} outlived the stop",
        list.join(", ")
    ))
}

/// What a stop left: the PIDs that outlived it, ascending, and whether it is unconfirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopReport {
    pub survivors: Vec<i32>,
    pub unconfirmed: bool,
}

impl StopReport {
    const UNCONFIRMED: Self = Self {
        survivors: Vec::new(),
        unconfirmed: true,
    };

    /// The ended conversation's summary, including whether its processes stopped.
    pub fn ended_conversation(&self, turns: usize, failed: bool) -> Value {
        json!({
            "turns": turns,
            "failed": failed,
            "survivors": self.survivors,
            "stopConfirmed": !self.unconfirmed && self.survivors.is_empty(),
        })
    }

    pub fn note(&self) -> Option<String> {
        let survivors = survivor_note(&self.survivors);
        if self.unconfirmed {
            Some(append_stop_note(survivors, TREE_UNCONFIRMED))
        } else {
            survivors
        }
    }
}

/// A failed turn (the full review's order 17): fixed words and numbers, never client text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedTurn {
    pub turn: usize,
    pub cause: String,
    pub client_started: bool,
    pub stop: StopReport,
    limit: Option<Value>,
    limit_note: Option<&'static str>,
    pub limits: Option<Value>,
}

impl std::fmt::Display for FailedTurn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "client turn {} failed: {}; session cannot restart implicitly",
            self.turn, self.cause
        )
    }
}

impl std::error::Error for FailedTurn {}

impl FailedTurn {
    pub fn kind(&self) -> &'static str {
        match self.cause.as_str() {
            cause if cause.starts_with("deadline: ") => "deadline",
            "cancelled" => "cancelled",
            cause if cause.starts_with("client failure: ") => "client-failure",
            cause if cause.starts_with("client exit: ") => "client-exit",
            "EOF before turn boundary" => "eof",
            "no thread" => "no-thread",
            "invalid client output" => "invalid-client-output",
            "resume changed thread" => "resume-changed-thread",
            "client did not start" => "client-did-not-start",
            cause if cause.starts_with("client home (") => "client-home",
            cause if cause.starts_with("login home (") => "login-home",
            _ => "unclassified",
        }
    }

    pub fn class(&self) -> Option<&str> {
        self.cause.strip_prefix("client failure: ")
    }

    pub fn fields(&self) -> Value {
        let mut fields = json!({"failedTurn": {
            "turn": self.turn,
            "cause": self.kind(),
            "class": self.class(),
            "limit": self.limit,
            "clientStarted": self.client_started,
            "survivors": self.stop.survivors,
            "stopConfirmed": !self.stop.unconfirmed,
        }});
        if let Some(note) = self.limit_note {
            fields["failedTurn"]["limitNote"] = json!(note);
        }
        fields
    }
}

fn append_stop_note(text: Option<String>, note: &str) -> String {
    text.map_or_else(|| note.to_owned(), |text| format!("{text}; {note}"))
}

fn client_command_at(
    c: &Config,
    program: &Path,
    home: &Path,
    args: &[String],
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.process_group(0)
        .args(args)
        .env_clear()
        .envs(&c.env)
        .env(HOME_VARIABLE, home)
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .env_remove(REFRESH_OVERRIDE_VARIABLE)
        .env_remove(REVOKE_OVERRIDE_VARIABLE)
        .current_dir(c.client_directory())
        .kill_on_drop(true);
    cmd
}

async fn logout(c: &Config, home: &Path, tree: &ClientTree, deadline: Duration) -> Result<()> {
    // Retirement can outlast the project directory. Use the same fallback
    // for the probe and logout.
    let mut config = c.clone();
    if !config.client_directory().is_dir() {
        config.directory = Some(if c.cwd.is_dir() {
            c.cwd.clone()
        } else {
            home.to_owned()
        });
    }
    let client = client_version::check_login(
        &config,
        tree,
        home,
        Instant::now() + deadline,
        "client logout did not start",
    )
    .await?;
    let mut child = {
        let mut state = tree.0.lock().unwrap();
        ensure!(!state.closed, "client logout did not start");
        let mut command = client.command(&config, home, &logout_arguments())?;
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| anyhow::anyhow!("client logout did not start"))?;
        let pid = child.id().context("client logout did not start")? as i32;
        let start = process(pid).ok().flatten().map(|p| p.start);
        state.groups.insert(pid, start);
        child
    };
    match timeout(deadline, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => bail!("client logout failed: {}", exit_cause(status)),
        Ok(Err(_)) => bail!("client logout failed: client exit: status unknown"),
        Err(_) => {
            let stop = tree.stop(false).await;
            let _ = child.kill().await;
            let _ = child.wait().await;
            let cause = format!(
                "client logout failed: no exit within {} seconds",
                deadline.as_secs()
            );
            match stop.note() {
                Some(note) => bail!("{}", append_stop_note(Some(cause), &note)),
                None => bail!("{cause}"),
            }
        }
    }
}

struct Stream {
    verified: Arc<client_version::Verified>,
    child: Child,
    input: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
}
impl Stream {
    async fn verify(
        &mut self,
        session: &Session,
        home: &Path,
        deadline: Instant,
        index: Option<u64>,
        invocation: Option<&str>,
    ) -> Result<()> {
        let pid = self.child.id().ok_or(client_version::Lost)? as i32;
        let client = &self.verified;
        client
            .confirm(
                &session.config,
                pid,
                client_version::check_deadline(deadline),
            )
            .await?;
        ensure!(link_login(&session.config)? == home, client_version::Lost);
        client.record(index,invocation,session.turns_started+1)
            .context("client: cannot record Codex version and signature before sending work (the codex.v1 client check). Restore a writable private client home and retry")?;
        Ok(())
    }

    async fn boundary_failure(&mut self, failure: Option<anyhow::Error>) -> anyhow::Error {
        let status = timeout(EXIT_WAIT, self.child.wait()).await;
        if let Some(failure) = failure {
            return failure;
        }
        anyhow::anyhow!(match status {
            Ok(Ok(status)) if !status.success() => exit_cause(status),
            Ok(Err(_)) => "client exit: status unknown".into(),
            _ => "EOF before turn boundary".into(),
        })
    }
    fn spawn(
        c: &Config,
        client: Arc<client_version::Verified>,
        args: &[String],
        tree: &ClientTree,
    ) -> Result<Self> {
        let mut state = tree.0.lock().unwrap();
        ensure!(!state.closed, "client did not start");
        let mut child = client
            .command(c, &client.home, args)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                // A rejected argument or resource exhaustion is still an
                // ordinary start failure. Fail closed on executable errors.
                if error.kind() == io::ErrorKind::InvalidInput
                    || matches!(
                        error.raw_os_error(),
                        Some(
                            libc::E2BIG | libc::EAGAIN | libc::ENOMEM | libc::EMFILE | libc::ENFILE
                        )
                    )
                {
                    anyhow::anyhow!("client did not start")
                } else {
                    client_version::Lost.into()
                }
            })?;
        {
            let pid = child.id().context("client did not start")? as i32;
            let start = process(pid).ok().flatten().map(|p| p.start);
            state.groups.insert(pid, start);
        }
        Ok(Self {
            verified: client,
            input: child.stdin.take(),
            lines: BufReader::new(child.stdout.take().context("client did not start")?).lines(),
            child,
        })
    }
}

struct Login {
    group: LoginGroup,
    request_state: String,
    outcome: Arc<Mutex<Option<Result<(), String>>>>,
}

impl Login {
    fn is_running(&self) -> bool {
        self.outcome.lock().unwrap().is_none()
    }
}

#[derive(Clone)]
struct LoginGroup {
    tree: ClientTree,
    pid: i32,
    start: Option<u64>,
    discovery: Arc<Mutex<LoginDiscovery>>,
}

#[derive(Default)]
struct LoginDiscovery {
    seen: BTreeMap<i32, u64>,
    unconfirmed: bool,
}

impl LoginGroup {
    fn discover(&self) {
        let mut discovery = self.discovery.lock().unwrap();
        // Hold the tree's lock from the reading to the publication, so that a whole-tree stop's
        // reading, which holds it too, comes before or after both.
        let mut tree = self.tree.0.lock().unwrap();
        let (Some(start), Ok(table)) = (self.start, processes()) else {
            discovery.unconfirmed = true;
            return;
        };
        let mut group = TreeState::for_group(self.pid, start, std::mem::take(&mut discovery.seen));
        group.find(table);
        discovery.seen = group.seen;
        // A whole-tree stop must also know about a login descendant that left its group.
        tree.seen.extend(&discovery.seen);
    }

    async fn while_tracking<F: Future>(&self, operation: F) -> F::Output {
        self.discover();
        let mut interval = tokio::time::interval_at(Instant::now() + LOGIN_TRACK, LOGIN_TRACK);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tokio::pin!(operation);
        loop {
            tokio::select! {
                result = &mut operation => return result,
                _ = interval.tick() => self.discover(),
            }
        }
    }

    async fn stop(&self) -> StopReport {
        let seen = self.discovery.lock().unwrap().seen.clone();
        let mut report = self.tree.stop_group(self.pid, self.start, seen).await;
        report.unconfirmed |= self.discovery.lock().unwrap().unconfirmed;
        report
    }
}

fn check_login_port(port: u16) -> Result<()> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|_| {
        anyhow::anyhow!(
            "sign-in hook (browser): LGN-004: the client cannot bind its login port {port} on this machine's loopback: it is in use or not available"
        )
    })?;
    Ok(())
}

fn sign_in_start_failure(error: anyhow::Error) -> anyhow::Error {
    if error.to_string().contains("LGN-004") {
        error
    } else {
        anyhow::anyhow!("{error} (LGN-004)")
    }
}

async fn read_login_url(
    stderr: &mut BufReader<ChildStderr>,
    login: &StatedLogin,
) -> Option<String> {
    let mut line = Vec::new();
    while stderr.read_until(b'\n', &mut line).await.ok()? != 0 {
        for piece in line.split(|byte| byte.is_ascii_whitespace()) {
            if let Ok(piece) = std::str::from_utf8(piece)
                && redirect_url_matches(login, piece)
            {
                return Some(piece.to_owned());
            }
        }
        line.clear();
    }
    None
}

async fn finish_login(
    mut child: Child,
    mut stderr: BufReader<ChildStderr>,
    group: LoginGroup,
) -> Result<(), String> {
    let status = group
        .while_tracking(async {
            let exit = timeout(LOGIN_LIMIT, child.wait());
            tokio::pin!(exit);
            let mut discard = tokio::io::sink();
            tokio::select! {
                status = &mut exit => status,
                _ = tokio::io::copy(&mut stderr, &mut discard) => exit.await,
            }
        })
        .await;
    let stop = group.stop().await;
    let _ = child.kill().await;
    let _ = child.wait().await;
    let note = stop.note();
    let cause = match status {
        Ok(Ok(status)) if status.success() && note.is_none() => return Ok(()),
        Ok(Ok(status)) => exit_cause(status),
        Ok(Err(_)) => "client exit: status unknown".into(),
        Err(_) => format!("no exit within {} seconds", LOGIN_LIMIT.as_secs()),
    };
    Err(match note {
        Some(note) => append_stop_note(Some(cause), &note),
        None => cause,
    })
}

pub struct Session {
    config: Config,
    tree: ClientTree,
    stream: Option<Stream>,
    thread: Option<String>,
    failed: Option<(usize, String)>,
    retired: bool,
    conversation: usize,
    turns_started: usize,
    login: Option<Login>,
    usage_totals: Option<usage::Totals>,
    history: Option<Arc<history::History>>,
    guard: Option<Arc<guard::Guard>>,
}
impl Session {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            tree: ClientTree::default(),
            stream: None,
            thread: None,
            failed: None,
            retired: false,
            conversation: 1,
            turns_started: 0,
            login: None,
            usage_totals: None,
            history: None,
            guard: None,
        }
    }

    pub fn enable_guard(&mut self) -> Arc<guard::Guard> {
        let guard = self
            .guard
            .get_or_insert_with(|| {
                Arc::new(guard::Guard::new(self.config.clone(), self.tree.clone()))
            })
            .clone();
        if self.retired {
            guard.retire();
        }
        guard
    }

    pub fn enable_history(&mut self) -> Arc<history::History> {
        self.history
            .get_or_insert_with(|| Arc::new(history::History::new(&self.config)))
            .clone()
    }
    pub fn tree(&self) -> ClientTree {
        self.tree.clone()
    }
    pub async fn new_conversation(&mut self) -> Result<Value> {
        if let Some(error) = &self.config.configuration_error {
            bail!("{error}");
        }
        ensure!(!self.retired, "session retired; no new conversation starts");
        ensure!(
            self.config.mode == Mode::SharedLoginAgent,
            "new conversation refused: only a worker has a conversation"
        );
        let stop = self.shutdown().await;
        let ended = stop.ended_conversation(self.turns_started, self.failed.is_some());
        self.thread = None;
        self.failed = None;
        self.turns_started = 0;
        self.usage_totals = None;
        self.conversation += 1;
        Ok(json!({"conversation": self.conversation, "ended": ended}))
    }

    fn turn_ready(&self) -> Result<()> {
        ensure!(
            self.config.mode == Mode::SharedLoginAgent,
            "turn refused: only a worker has a conversation"
        );
        if let Some(error) = &self.config.configuration_error {
            bail!("{error}");
        }
        ensure!(!self.retired, "{RETIRED_REFUSAL}");
        Ok(())
    }

    pub async fn serve_turn(
        &mut self,
        message: &str,
        invocation: Option<&str>,
        caller: Option<&str>,
        cancelled: impl Future<Output = ()>,
    ) -> Result<Value> {
        self.checked_turn(message, self.history.clone(), invocation, caller, cancelled)
            .await
    }

    pub async fn turn(&mut self, message: &str) -> Result<Value> {
        self.checked_turn(message, None, None, None, std::future::pending())
            .await
    }

    async fn checked_turn(
        &mut self,
        message: &str,
        history: Option<Arc<history::History>>,
        invocation: Option<&str>,
        caller: Option<&str>,
        cancelled: impl Future<Output = ()>,
    ) -> Result<Value> {
        self.turn_ready()?;
        let deadline = Instant::now() + self.config.timeout;
        let launch = if self.failed.is_some() {
            Ok(None)
        } else {
            match self.prepare_turn_launch() {
                Ok(Some(home)) => Ok(Some(
                    client_version::check(&self.config, &self.tree, home, deadline).await?,
                )),
                Ok(None) => Ok(None),
                Err(error) if history.is_some() && !error.is::<LoginLapsed>() => return Err(error),
                Err(error) => Err(error),
            }
        };
        let mut pending = if let Some(history) = &history {
            // A lapsed login or a refused restart also gets a history entry,
            // even though neither will launch a turn process.
            if !matches!(launch, Ok(Some(_))) {
                let home = resolve_client_home(&self.config, false)?;
                client_version::check(&self.config, &self.tree, home, deadline).await?;
            }
            Some(history.stage(message, invocation, caller)?)
        } else {
            None
        };
        let mut start = None;
        let result = tokio::select! {
            biased;
            _ = cancelled => {
                if start.is_none() {
                    start = pending.take().map(history::Pending::publish).transpose()?;
                }
                if let Some(turn) = start.as_mut() {
                    turn.confirm();
                }
                Err(self.cancel().await)
            },
            result = async {
                if let Ok(Some(client)) = &launch {
                    client.unchanged()?;
                }
                start = pending.take().map(history::Pending::publish).transpose()?;
                let launch = match launch {
                    Ok(Some(client)) => self.start_stream(client, &mut start, invocation, deadline).await?,
                    Ok(None) => Ok(None),
                    Err(error) => Err(error),
                };
                if let Some(turn) = start.as_mut() {
                    turn.confirm();
                }
                self.turn_with_launch(message, launch, deadline).await
            } => result,
        };
        if let Some(start) = start {
            start.finish(
                result
                    .as_ref()
                    .ok()
                    .and_then(|value| value["text"].as_str()),
            );
        }
        result
    }

    // The outer error is a configuration refusal. An ordinary process start
    // failure belongs to this turn and follows the failed-turn path instead.
    async fn start_stream(
        &self,
        client: Arc<client_version::Verified>,
        start: &mut Option<history::Turn<'_>>,
        invocation: Option<&str>,
        deadline: Instant,
    ) -> Result<Result<Option<Stream>>> {
        let home = client.home.clone();
        let args = arguments(&self.config, self.thread.as_deref());
        let error = match Stream::spawn(&self.config, client, &args, &self.tree) {
            Ok(mut stream) => {
                let index = start.as_ref().map(|turn| turn.index);
                match stream
                    .verify(self, &home, deadline, index, invocation)
                    .await
                {
                    Ok(()) => return Ok(Ok(Some(stream))),
                    Err(error) => {
                        // Keep stdin open and empty until the whole group stops.
                        let stop = self.tree.stop(false).await;
                        let _ = stream.child.kill().await;
                        let _ = stream.child.wait().await;
                        match stop.note() {
                            Some(note) => anyhow::anyhow!("{error}. {note}"),
                            None => error,
                        }
                    }
                }
            }
            Err(error) if error.is::<client_version::Lost>() => error,
            Err(error) => return Ok(Err(error)),
        };
        if let Some(turn) = start.take() {
            turn.rollback()?;
        }
        Err(error)
    }

    async fn turn_with_launch(
        &mut self,
        message: &str,
        launch: Result<Option<Stream>>,
        deadline: Instant,
    ) -> Result<Value> {
        if let Some((k, cause)) = &self.failed {
            bail!("session failed at turn {k}: {cause}; implicit restart refused");
        }
        let client = launch
            .as_ref()
            .ok()
            .and_then(|s| s.as_ref())
            .map(|s| s.verified.clone());
        let duration = self.config.timeout;
        let result = match tokio::time::timeout_at(deadline, self.run_turn(message, launch)).await {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!(
                "deadline: no turn boundary within {} seconds (input turnDeadlineSeconds)",
                duration.as_secs()
            )),
        };
        match result {
            Ok((mut value, totals)) => {
                if let Some(client) = &client
                    && let Ok(answer) = self.read_rate_limits(deadline, client.clone()).await
                    && let Some(limits) =
                        guard::closing_limits(&answer, &client.version, self.config.scripted_limits)
                {
                    value["_meta"][guard::LIMITS_MEMBER] = limits;
                }
                if let Some(totals) = totals {
                    let previous = self.usage_totals.replace(totals);
                    if let Some(client) = client
                        && let Some(counts) = totals.since(previous)
                        && let Some(model) = self
                            .config
                            .model
                            .as_deref()
                            .filter(|model| !model.is_empty() && model.chars().count() <= 256)
                    {
                        value["_meta"][usage::MEMBER] = json!({
                            "client": {"name": "codex", "version": client.version},
                            "models": {model: counts}
                        });
                    }
                }
                Ok(value)
            }
            Err(error) => {
                let lapsed = error.is::<LoginLapsed>();
                if lapsed && self.stream.is_none() {
                    return Err(error);
                }
                let cause = error.to_string();
                self.failed = Some((self.turns_started, cause.clone()));
                let failed = self.end_failed_turn(&cause, deadline).await;
                Err(if lapsed { error } else { failed })
            }
        }
    }
    fn turn_home(&self) -> Result<Option<PathBuf>> {
        if self.stream.is_some() {
            Ok(None)
        } else {
            link_login(&self.config).and_then(|home| match fs::metadata(home.join(LOGIN_FILE)) {
                Ok(metadata) if metadata.is_file() => Ok(Some(home)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Err(LoginLapsed.into()),
                _ => bail!("{LOGIN_DIRECTORY_LABEL}: auth.json is not accessible as a file"),
            })
        }
    }

    fn prepare_turn_launch(&self) -> Result<Option<PathBuf>> {
        let home = self.turn_home()?;
        if self.stream.is_none() && self.config.output_schema.is_some() {
            prepare(&self.config)
                .map_err(|_| anyhow::anyhow!("invalid configuration: cannot prepare run files"))?;
        }
        Ok(home)
    }

    async fn run_turn(
        &mut self,
        message: &str,
        launch: Result<Option<Stream>>,
    ) -> Result<(Value, Option<usage::Totals>)> {
        if launch
            .as_ref()
            .is_err_and(|error| error.is::<LoginLapsed>())
        {
            return Err(LoginLapsed.into());
        }
        self.turns_started += 1;
        if self.stream.is_none() {
            self.stream = Some(launch?.context("client did not start")?);
        }
        let stream = self.stream.as_mut().unwrap();
        let send = async {
            if CLAUDE {
                let input = stream.input.as_mut().context("missing stdin")?;
                input.write_all(format!("{}\n",json!({"type":"user","message":{"role":"user","content":message},"parent_tool_use_id":null,"session_id":""})).as_bytes()).await?;
                input.flush().await?;
            } else {
                let mut input = stream.input.take().context("missing stdin")?;
                input.write_all(message.as_bytes()).await?;
                input.shutdown().await?;
            }
            Ok::<_, anyhow::Error>(())
        }.await;
        if send.is_err() {
            return Err(stream.boundary_failure(None).await);
        }
        let mut text = String::new();
        let mut tools = json!({"status":"not_reported","observations":[]});
        let mut complete = false;
        let mut reported_thread = false;
        let mut at_start = true;
        let mut index = 0;
        let mut latest_error = None;
        let mut totals = None;
        loop {
            let line = match stream.lines.next_line().await {
                Ok(Some(line)) => line,
                Ok(None) if complete => break,
                _ => return Err(stream.boundary_failure(latest_error).await),
            };
            index += 1;
            // Never persist raw client streams: they may contain authentication material.
            let event: Value = serde_json::from_str(&line)
                .map_err(|_| anyhow::anyhow!("invalid client output"))?;
            if event["type"] == "thread.started" {
                let id = event["thread_id"]
                    .as_str()
                    .context("invalid client output")?;
                ensure!(
                    self.thread.as_deref().is_none_or(|old| old == id),
                    "resume changed thread"
                );
                self.thread = Some(id.into());
                reported_thread = true;
            }
            if at_start
                && ((event["type"] == "system" && event["subtype"] == "init")
                    || matches!(
                        event["type"].as_str(),
                        Some("thread.started" | "session.started" | "startup")
                    ))
            {
                if let Some(names) = event["tools"].as_array() {
                    let names: Vec<_> = names
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|s| s.starts_with("mcp__controller__"))
                        .collect();
                    // Claude repeats session initialization on later turns, even after
                    // a catalog change (experiment 009). That is historical evidence.
                    let current = self.turns_started == 1;
                    tools = json!({"status":if current {"reported"} else {"unavailable"},"observations":[{"event":index,"pointer":"/tools","names":names,"reportedNames":event["tools"],"freshness":if current {"current"} else {"session_init_unverified"}}]});
                }
            } else {
                at_start = false;
            }
            if event["type"] == "error" {
                latest_error = Some(client_failure(event["message"].as_str(), self.config.mode));
            }
            if !CLAUDE && event["type"] == "turn.failed" {
                return Err(client_failure(
                    event["error"]["message"].as_str(),
                    self.config.mode,
                ));
            }
            if CLAUDE && event["type"] == "result" && event["is_error"] == true {
                return Err(client_failure(event["result"].as_str(), self.config.mode));
            }
            if event["type"] == "item.completed" && event["item"]["type"] == "agent_message" {
                text = event["item"]["text"].as_str().unwrap_or_default().into();
            }
            if CLAUDE && event["type"] == "result" {
                text = event["result"].as_str().unwrap_or_default().into();
                break;
            }
            if !CLAUDE && event["type"] == "turn.completed" {
                complete = true;
                totals = usage::Totals::reported(&event["usage"]);
            }
        }
        if !CLAUDE {
            let status = stream.child.wait().await.map_err(|_| {
                latest_error.unwrap_or_else(|| anyhow::anyhow!("client exit: status unknown"))
            })?;
            ensure!(status.success(), "{}", exit_cause(status));
            ensure!(reported_thread, "no thread");
            self.stream = None;
        }
        let mut result = json!({"text":text,"clientTools":tools});
        if let Ok(Value::Object(structured)) = serde_json::from_str(&text) {
            result["structured"] = Value::Object(structured);
        }
        Ok((result, totals))
    }
    pub async fn cancel(&mut self) -> anyhow::Error {
        self.failed = Some((self.turns_started, "cancelled".into()));
        self.end_failed_turn("cancelled", Instant::now()).await
    }
    async fn end_failed_turn(&mut self, cause: &str, deadline: Instant) -> anyhow::Error {
        let client_started = self.stream.is_some();
        let client = self.stream.as_ref().map(|stream| stream.verified.clone());
        let stop = self.shutdown().await;
        let mut limits = None;
        let result = if let Some(client) = client
            && stop.note().is_none()
            && cause != "cancelled"
        {
            let result = self.read_rate_limits(deadline, client.clone()).await;
            if let Ok(answer) = &result {
                limits =
                    guard::closing_limits(answer, &client.version, self.config.scripted_limits);
            }
            result
        } else {
            Err(
                "Limit unknown. The worker could not confirm that the turn client stopped, so it skipped the read.",
            )
        };
        let (limit, limit_note) = if cause == "client failure: usage-limit" {
            let (window, note) = match result {
                Ok(report) => usage::limit(&report),
                Err(reason) => (usage::limit(&Value::Null).0, Some(reason)),
            };
            (Some(window), note)
        } else {
            (None, None)
        };
        anyhow::Error::new(FailedTurn {
            turn: self.turns_started,
            cause: cause.into(),
            client_started,
            stop,
            limit,
            limit_note,
            limits,
        })
    }

    async fn read_rate_limits(
        &self,
        deadline: Instant,
        client: Arc<client_version::Verified>,
    ) -> Result<Value, &'static str> {
        const EXPIRED: &str = "Limit unknown. The deadline expired before the verified Codex client could complete the read.";
        const FAILED: &str = "Limit unknown. The verified Codex client could not complete the limit read. Check the installation and retry.";
        const LOST: &str = "Limit unknown. The verified Codex payload or its managed home is unavailable. The codex.v1 client check forbids using a replacement. Check the installation and retry.";
        let now = Instant::now();
        let until = deadline.min(now + Duration::from_secs(15));
        if now >= until {
            return Err(EXPIRED);
        }
        let config = self.config.clone();
        let tree = self.tree.clone();
        // Dropping the join handle at the deadline lets an already started probe finish cleanup.
        let probe = tokio::spawn(async move {
            if Instant::now() >= until {
                return Err(EXPIRED);
            }
            let home = link_login(&config).map_err(|_| LOST)?;
            read_app_server(
                &config,
                &home,
                &tree,
                AppServerDeadline::RateLimit(until, client),
                "account/rateLimits/read",
                json!({"excludeResetCreditDetails":true}),
                |result| Some(result.clone()),
            )
            .await
            .map_err(|error| {
                if Instant::now() >= until {
                    EXPIRED
                } else if error.is::<client_version::Lost>() {
                    LOST
                } else {
                    FAILED
                }
            })
        });
        tokio::time::timeout_at(until, probe)
            .await
            .map_err(|_| EXPIRED)?
            .map_err(|_| FAILED)?
    }
    pub async fn retire(&mut self) -> Result<String> {
        self.retire_within(LOGOUT_DEADLINE).await
    }

    pub async fn setup_shared_login(&self) -> Result<Vec<String>> {
        ensure!(
            self.config.mode == Mode::SharedLoginAgent,
            "setup hook: no login Resource binding"
        );
        if let Some(error) = &self.config.configuration_error {
            bail!("{error}");
        }
        ensure!(!self.retired, "{RETIRED_REFUSAL}");
        login_home(&self.config)?;
        let home = client_home(&self.config)?;
        let client = client_version::check(
            &self.config,
            &self.tree,
            home,
            Instant::now() + Duration::from_secs(5),
        )
        .await?;
        link_login(&self.config)?;
        Ok(vec![
            "auth.json linked to the login Resource's file".into(),
            client.report(),
        ])
    }

    /// The retire hook, with the logout's deadline given; `retire` gives LOGOUT_DEADLINE.
    pub async fn retire_within(&mut self, deadline: Duration) -> Result<String> {
        if self.config.state_dir.is_none()
            && let Some(error) = &self.config.configuration_error
        {
            bail!("{error}");
        }
        self.retired = true;
        if let Some(guard) = &self.guard {
            guard.retire();
        }
        if let Some(history) = &self.history {
            history.retire();
        }
        if let Some(note) = self.shutdown().await.note() {
            bail!("{note}");
        }
        let home = client_home(&self.config)?;
        if self.config.mode == Mode::SharedLoginAgent {
            if let Some(history) = &self.history {
                history.remove()?;
            }
            empty_home(&home, self.config.mode)?;
            return Ok(if self.history.is_some() {
                "client stopped, its history removed and its home emptied; the login was left to its login Resource"
            } else {
                "client stopped and its home emptied; the login was left to its login Resource"
            }.into());
        }
        logout(&self.config, &home, &self.tree, deadline).await?;
        ensure!(
            client_home(&self.config)? == home,
            "{}: cannot empty the home",
            home_label(self.config.mode)
        );
        empty_home(&home, self.config.mode)?;
        Ok(RETIRED.into())
    }
    /// The checks the account and sign-out hooks make first, as the retire hook does.
    fn hook_ready(&self, hook: &str) -> Result<()> {
        ensure!(
            self.config.mode != Mode::SharedLoginAgent,
            "{hook}: the login Resource owns this hook"
        );
        if self.config.state_dir.is_none()
            && let Some(error) = &self.config.configuration_error
        {
            bail!("{error}");
        }
        ensure!(!self.retired, "{RETIRED_REFUSAL}");
        Ok(())
    }
    pub async fn account(&mut self) -> Result<AccountReport> {
        self.account_within(ACCOUNT_DEADLINE).await
    }
    /// The account hook, with its deadline given; `account` gives ACCOUNT_DEADLINE.
    pub async fn account_within(&mut self, deadline: Duration) -> Result<AccountReport> {
        self.hook_ready("account hook")?;
        let home = client_home(&self.config)?;
        let report = read_app_server(
            &self.config,
            &home,
            &self.tree,
            AppServerDeadline::Account(deadline),
            "account/read",
            json!({"refreshToken": false}),
            account_answer,
        )
        .await?;
        if report.account.is_some() {
            ensure!(
                fs::symlink_metadata(home.join(LOGIN_FILE)).is_ok_and(|meta| meta.is_file()),
                "login home (CODEX_HOME): the login is not kept in auth.json, so a managed setting may have chosen another store; no Agent can share it"
            );
        }
        Ok(report)
    }
    pub async fn sign_out(&mut self) -> Result<String> {
        self.sign_out_within(LOGOUT_DEADLINE).await
    }
    /// The sign-out hook, with the logout's deadline given; `sign_out` gives LOGOUT_DEADLINE.
    pub async fn sign_out_within(&mut self, deadline: Duration) -> Result<String> {
        self.hook_ready("sign-out hook")?;
        if let Some(note) = self.shutdown().await.note() {
            bail!("{note}");
        }
        let home = client_home(&self.config)?;
        logout(&self.config, &home, &self.tree, deadline).await?;
        Ok(SIGNED_OUT.into())
    }
    pub async fn sign_in(&mut self, call: SignInCall) -> Result<SignIn> {
        self.sign_in_within(call, LOGIN_URL_DEADLINE).await
    }

    pub async fn sign_in_within(&mut self, call: SignInCall, deadline: Duration) -> Result<SignIn> {
        let starts = call.request_state.is_none() && !call.returned;
        self.hook_ready("sign-in hook")
            .map_err(|e| if starts { sign_in_start_failure(e) } else { e })?;
        ensure!(!call.returned, "{RETURN_REFUSAL}");
        if let Some(request_state) = call.request_state {
            let login = self
                .login
                .as_ref()
                .filter(|login| login.request_state == request_state)
                .context(STATE_UNKNOWN)?;
            return match &*login.outcome.lock().unwrap() {
                None => Ok(SignIn::Text(LOGIN_WAITING.into())),
                Some(Ok(())) => Ok(SignIn::Text(LOGIN_ENDED.into())),
                Some(Err(cause)) => bail!("{LOGIN_ENDED}: {cause}"),
            };
        }
        self.start_sign_in(call.login, deadline)
            .await
            .map_err(sign_in_start_failure)
    }

    async fn start_sign_in(&mut self, asked: Option<Value>, deadline: Duration) -> Result<SignIn> {
        if let Some(asked) = asked {
            match asked.get("name").and_then(Value::as_str) {
                Some(BROWSER_LOGIN) => {}
                Some(DEVICE_LOGIN) => bail!("{DEVICE_REFUSAL}"),
                _ => bail!("{LOGIN_UNKNOWN}"),
            }
        }
        let c = &self.config;
        let home = client_home(c)?;
        let unread = "sign-in hook (start): the stated logins cannot be read";
        let login = stated_logins()
            .into_iter()
            .find(|login| login.name == BROWSER_LOGIN)
            .context(unread)?;
        let port = *login.ports.first().context(unread)?;
        if self.login.as_ref().is_some_and(Login::is_running) {
            let earlier = self.login.take().unwrap();
            if let Some(note) = earlier.group.stop().await.note() {
                bail!("sign-in hook (stop): {note}");
            }
        }
        let start_error = "sign-in hook (start): client did not start";
        ensure!(
            c.client_directory().is_dir(),
            "{start_error}: the client directory is gone"
        );
        check_login_port(port)?;
        let client = client_version::check_login(
            c,
            &self.tree,
            &home,
            Instant::now() + deadline,
            start_error,
        )
        .await?;
        let (mut child, mut stderr, pid, start) = {
            let mut state = self.tree.0.lock().unwrap();
            ensure!(!state.closed, "{start_error}");
            let mut child = client
                .command(c, &home, &login_arguments())?
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|_| anyhow::anyhow!(start_error))?;
            let pid = child.id().context(start_error)? as i32;
            let stderr = BufReader::new(child.stderr.take().context(start_error)?);
            let start = process(pid).ok().flatten().map(|p| p.start);
            state.groups.insert(pid, start);
            (child, stderr, pid, start)
        };

        let group = LoginGroup {
            tree: self.tree.clone(),
            pid,
            start,
            discovery: Arc::default(),
        };
        let cause = match group
            .while_tracking(timeout(deadline, read_login_url(&mut stderr, &login)))
            .await
        {
            Ok(Some(url)) => {
                let request_state = format!("agent-codex-login-{pid}-{}", start.unwrap_or(0));
                let outcome = Arc::new(Mutex::new(None));
                self.login = Some(Login {
                    group: group.clone(),
                    request_state: request_state.clone(),
                    outcome: outcome.clone(),
                });
                tokio::spawn(async move {
                    let finished = finish_login(child, stderr, group).await;
                    *outcome.lock().unwrap() = Some(finished);
                });
                return Ok(SignIn::Url { url, request_state });
            }
            Ok(None) => match group.while_tracking(timeout(EXIT_WAIT, child.wait())).await {
                Ok(Ok(status)) => format!("no login URL: {}", exit_cause(status)),
                Ok(Err(_)) => "no login URL: client exit: status unknown".into(),
                Err(_) => "no login URL: EOF before URL".into(),
            },
            Err(_) => format!("no login URL within {} seconds", deadline.as_secs()),
        };
        let stop = group.stop().await;
        let _ = child.kill().await;
        let _ = child.wait().await;
        check_login_port(port)?;
        let text = format!("sign-in hook (browser): {cause}");
        bail!(match stop.note() {
            Some(note) => append_stop_note(Some(text), &note),
            None => text,
        });
    }

    pub async fn shutdown(&mut self) -> StopReport {
        if let Some(s) = &mut self.stream {
            s.input.take();
        }
        let stop = self.tree.stop(false).await;
        if let Some(s) = &mut self.stream {
            let _ = s.child.kill().await;
            let _ = s.child.wait().await;
        }
        self.stream = None;
        stop
    }
}

#[cfg(test)]
mod tests {
    use super::{FailedTurn, SignIn, SignInCall, TreeReading, parse_stat};
    use serde_json::json;

    fn assert_redacted(shown: &str, markers: &[&str], kept: &[&str]) {
        for marker in markers {
            assert!(!shown.contains(marker), "{marker} reached Debug output");
        }
        for word in kept {
            assert!(shown.contains(word), "{word} missing from {shown}");
        }
    }

    // D-40, D-58: Debug of a sign-in call never shows its login, retry state or text.
    #[test]
    fn sign_in_call_debug_is_redacted() {
        let call = SignInCall {
            login: Some(json!({"name":"login-marker-a7"})),
            returned: true,
            request_state: Some("state-marker-b3".into()),
        };
        for shown in [format!("{call:?}"), format!("{call:#?}")] {
            assert_redacted(
                &shown,
                &["login-marker-a7", "state-marker-b3"],
                &["SignInCall", "returned", "true", "<redacted>"],
            );
        }
        let state_only = SignInCall {
            request_state: Some("state-marker-c5".into()),
            ..SignInCall::default()
        };
        for shown in [format!("{state_only:?}"), format!("{state_only:#?}")] {
            assert_redacted(&shown, &["state-marker-c5"], &["request_state"]);
        }
        let login_only = SignInCall {
            login: Some(json!("login-marker-d1")),
            ..SignInCall::default()
        };
        for shown in [format!("{login_only:?}"), format!("{login_only:#?}")] {
            assert_redacted(&shown, &["login-marker-d1"], &["login"]);
        }
        assert_eq!(
            format!("{:?}", SignInCall::default()),
            "SignInCall { login: None, returned: false, request_state: None }"
        );
    }

    // D-40, D-58: Debug of the hook's reply never shows the URL, its query, the state or text.
    #[test]
    fn sign_in_reply_debug_is_redacted() {
        let url = SignIn::Url {
            url: "https://example.invalid/authorize?state=query-marker-e9&code_challenge=query-marker-f2"
                .into(),
            request_state: "reply-state-marker-g4".into(),
        };
        for shown in [format!("{url:?}"), format!("{url:#?}")] {
            assert_redacted(
                &shown,
                &[
                    "query-marker-e9",
                    "query-marker-f2",
                    "reply-state-marker-g4",
                    "example.invalid",
                    "authorize",
                ],
                &["Url", "<redacted>"],
            );
        }
        let text = SignIn::Text("text-marker-h6".into());
        for shown in [format!("{text:?}"), format!("{text:#?}")] {
            assert_redacted(&shown, &["text-marker-h6"], &["Text"]);
        }
    }

    #[test]
    fn unconfirmed_stop_report_sorts_survivors() {
        let stop = TreeReading {
            pids: vec![43, 41, 42],
            unconfirmed: true,
        }
        .into_report();
        assert_eq!(
            stop.note().as_deref(),
            Some(
                "client tree: PIDs 41, 42, 43 outlived the stop; client tree: the process table could not be read, so the stop is unconfirmed"
            )
        );
        let failure = FailedTurn {
            turn: 1,
            cause: "cancelled".into(),
            client_started: true,
            stop,
            limit: None,
            limit_note: None,
            limits: None,
        };
        let fields = failure.fields();
        assert_eq!(fields["failedTurn"]["survivors"], json!([41, 42, 43]));
        assert_eq!(fields["failedTurn"]["stopConfirmed"], false);
    }

    #[test]
    fn stat_reads_tree_fields_after_the_last_parenthesis() {
        let live = parse_stat(
            42,
            "42 (name) with a space) R 7 33 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 987654321 23",
        )
        .unwrap();
        assert_eq!((live.pid, live.parent, live.group), (42, 7, 33));
        assert_eq!(live.start, 987654321);
        assert!(!live.zombie);
        for state in ["Z", "X"] {
            let line = format!(
                "43 (exited) {state} 7 33 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 987654322 23"
            );
            let exited = parse_stat(43, &line).unwrap();
            assert_eq!(exited.start, 987654322);
            assert!(exited.zombie);
        }
    }
}
