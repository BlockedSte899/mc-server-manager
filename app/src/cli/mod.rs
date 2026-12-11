//! Client-only command entry and bounded local protocol. No settings/data access.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod server;
// Portable policy fixtures only: no Windows transport or command enablement.
#[cfg(test)]
mod windows_policy_model;

use serde::{Deserialize, Serialize};

// v3 adds mandatory pre-core ownership and acknowledged UI Show. Never forward
// a second launch to older protocols or silently start another manager.
const PROTOCOL: u32 = 3;
const VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(target_os = "linux")]
const MAX_FRAME: usize = 256 * 1024;
#[cfg(target_os = "linux")]
const MAX_REQUEST: usize = 4096;
const HELP: &str = "\
BrassMC local CLI (Linux)
Usage: brassmc [--json] list
       brassmc [--json] status [SERVER_ID]
       brassmc [--json] start|stop SERVER_ID
       brassmc [--json] restart SERVER_ID  (disabled: unsafe Stop/Kill ordering)
       brassmc --help | --version
No arguments starts the Linux authority or shows its existing window.
Commands require an already-running compatible
BrassMC instance of the current user; they never start another manager.
Linux ownership is per UID/network namespace; older nonparticipating builds,
other namespaces/users and orphaned children are not globally excluded.
IDs are exact (not display names). No all-server mutation or automatic retry.
Timeout/disconnection after submission means outcome unknown: check status.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Show {},
    List {},
    Status { id: Option<String> },
    Start { id: String },
    Stop { id: String },
    Restart { id: String },
}
impl Command {
    fn id(&self) -> Option<&str> {
        match self {
            Self::List {} | Self::Show {} => None,
            Self::Status { id } => id.as_deref(),
            Self::Start { id } | Self::Stop { id } | Self::Restart { id } => Some(id),
        }
    }
    fn validate(&self) -> Result<(), Failure> {
        if let Some(id) = self.id() {
            // Narrower than filesystem IDs: single terminal-safe literal argument.
            if id.len() > 200
                || id.chars().any(char::is_control)
                || id.starts_with('-')
                || crate::services::server::runtime::valid_id(id).is_err()
            {
                return Err(Failure::new("usage", "Invalid server ID"));
            }
        }
        Ok(())
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Availability {
    #[default]
    Starting,
    Ready,
    ShuttingDown,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    protocol: u32,
    version: String,
    instance: uuid::Uuid,
    // Decode older hellos only to report incompatible BEFORE sending anything.
    #[serde(default)]
    availability: Availability,
}
#[cfg(any(target_os = "linux", test))]
impl Hello {
    fn validate(&self) -> Result<(), Failure> {
        if self.protocol != PROTOCOL || self.version != VERSION || self.instance.is_nil() {
            return Err(Failure::new(
                "incompatible",
                "Incompatible BrassMC version/protocol; use a compatible CLI installation",
            ));
        }
        match self.availability {
            Availability::Ready => Ok(()),
            Availability::Starting => Err(Failure::new(
                "not_ready",
                "BrassMC owns the endpoint but is not ready; no command was sent. Retry later",
            )),
            Availability::ShuttingDown => Err(Failure::new(
                "shutting_down",
                "BrassMC is shutting down; no command was sent",
            )),
        }
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    protocol: u32,
    version: String,
    instance: uuid::Uuid,
    request: uuid::Uuid,
    action: Command,
}
#[cfg(any(target_os = "linux", test))]
impl Request {
    fn validate(&self, instance: uuid::Uuid) -> Result<(), Failure> {
        if self.protocol != PROTOCOL
            || self.version != VERSION
            || self.instance != instance
            || self.request.is_nil()
        {
            return Err(Failure::new(
                "incompatible",
                "Protocol/version/instance mismatch",
            ));
        }
        self.action.validate()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    id: String,
    name: String,
    core: String,
    mc_version: String,
    state: String,
    pid: Option<u32>,
    uptime_secs: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Failure {
    code: String,
    message: String,
}
impl Failure {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
    #[cfg(target_os = "linux")]
    fn io(_: std::io::Error) -> Self {
        Self::new(
            "connection_lost",
            "Local connection failed; if submitted, outcome is unknown. Check status; do not retry blindly",
        )
    }
    #[cfg(target_os = "linux")]
    fn timeout() -> Self {
        Self::new(
            "timeout",
            "Local request timed out; if submitted, outcome is unknown. Check status; do not retry blindly",
        )
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
enum Outcome {
    Shown {},
    Success { servers: Vec<Row> },
    Error { error: Failure },
}
#[cfg(target_os = "linux")]
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    protocol: u32,
    version: String,
    instance: uuid::Uuid,
    request: uuid::Uuid,
    outcome: Outcome,
}

enum Parsed {
    Help,
    Version,
    Action(Command),
}
fn parse(args: &[String]) -> Result<(bool, Parsed), Failure> {
    let json = args.iter().any(|s| s == "--json");
    if args.iter().filter(|s| s.as_str() == "--json").count() > 1 {
        return Err(Failure::new("usage", "--json may be supplied only once"));
    }
    let words = args
        .iter()
        .filter(|s| s.as_str() != "--json")
        .map(String::as_str)
        .collect::<Vec<_>>();
    let parsed = match words.as_slice() {
        ["--help"] | ["-h"] if !json => Parsed::Help,
        ["--version"] | ["-V"] if !json => Parsed::Version,
        ["list"] => Parsed::Action(Command::List {}),
        ["status"] => Parsed::Action(Command::Status { id: None }),
        ["status", id] => Parsed::Action(Command::Status {
            id: Some((*id).into()),
        }),
        ["start", id] => Parsed::Action(Command::Start { id: (*id).into() }),
        ["stop", id] => Parsed::Action(Command::Stop { id: (*id).into() }),
        ["restart", id] => Parsed::Action(Command::Restart { id: (*id).into() }),
        _ => {
            return Err(Failure::new(
                "usage",
                "Unknown command/arguments. See brassmc --help",
            ))
        }
    };
    if let Parsed::Action(action) = &parsed {
        action.validate()?;
    }
    Ok((json, parsed))
}

/// Called BEFORE `run`, Settings::load, renderer selection or worker startup.
/// None is the only GUI path. No external process, persisted settings or server IO.
pub fn entry() -> Option<i32> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.is_empty() {
        return None;
    }
    let json = args.iter().any(|s| s == "--json");
    let args = args
        .into_iter()
        .map(|s| s.into_string())
        .collect::<Result<Vec<_>, _>>();
    let parsed = args
        .map_err(|_| Failure::new("usage", "Arguments must be Unicode"))
        .and_then(|args| parse(&args));
    let result = match parsed {
        Ok((_, Parsed::Help)) => {
            println!("{HELP}");
            return Some(0);
        }
        Ok((_, Parsed::Version)) => {
            println!("BrassMC {VERSION}");
            return Some(0);
        }
        Ok((_, Parsed::Action(action))) => client(action),
        Err(error) => Err(error),
    };
    Some(print_result(json, result))
}

fn client(action: Command) -> Result<Vec<Row>, Failure> {
    #[cfg(target_os = "linux")]
    {
        linux::client(action)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = action;
        Err(Failure::new(
            "not_supported",
            "Secure BrassMC CLI IPC is not supported on this platform (Linux only)",
        ))
    }
}

fn directional_format(c: char) -> bool {
    matches!(
        c,
        '\u{061c}' | '\u{200e}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}'
    )
}

// Escape terminal controls AND bidi controls/directional formatting. This is
// not full Unicode confusable/zero-width-format sanitization.
fn terminal(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_control() || directional_format(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

// Only operates on already serialized JSON. JSON's \uXXXX syntax (NOT Rust's
// \u{XXXX}) preserves decoded string values while keeping stdout terminal-safe
// against these controls. All selected code points are in the BMP.
fn json_terminal(json: &str) -> String {
    let mut out = String::new();
    for c in json.chars() {
        if c.is_control() || directional_format(c) {
            out.push_str(&format!("\\u{:04x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}
fn print_result(json: bool, result: Result<Vec<Row>, Failure>) -> i32 {
    let exit = match &result {
        Ok(_) => 0,
        Err(e) if e.code == "usage" => 2,
        Err(_) => 1,
    };
    if json {
        let outcome = match result {
            Ok(servers) => Outcome::Success { servers },
            Err(error) => Outcome::Error { error },
        };
        // A single stable envelope on stdout; no debug/log output from CLI startup.
        match serde_json::to_string(&serde_json::json!({
            "protocol": PROTOCOL, "version": VERSION, "result": outcome
        })) {
            Ok(text) => println!("{}", json_terminal(&text)),
            Err(_) => return 1,
        }
    } else {
        match result {
            Ok(rows) if rows.is_empty() => println!("No servers."),
            Ok(rows) => {
                println!("ID\tSTATE\tPID\tUPTIME(s)\tNAME\tCORE\tMINECRAFT");
                for row in rows {
                    println!(
                        "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        terminal(&row.id),
                        terminal(&row.state),
                        row.pid.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                        row.uptime_secs
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "-".into()),
                        terminal(&row.name),
                        terminal(&row.core),
                        terminal(&row.mc_version)
                    );
                }
            }
            Err(error) => eprintln!(
                "BrassMC [{}]: {}",
                terminal(&error.code),
                terminal(&error.message)
            ),
        }
    }
    exit
}

#[cfg(target_os = "linux")]
pub(crate) use linux::Authority;

#[cfg(target_os = "linux")]
pub(crate) type ShowReply = tokio::sync::oneshot::Sender<Result<(), &'static str>>;
#[cfg(target_os = "linux")]
pub(crate) type ShowHandler =
    std::sync::Arc<dyn Fn(ShowReply) -> Result<(), &'static str> + Send + Sync>;

/// This callback is the ONLY production path to settings/CoreState on Linux.
#[cfg(target_os = "linux")]
pub(crate) fn with_authority(
    primary: impl FnOnce(Authority) -> Result<(), String>,
) -> Result<(), String> {
    linux::with_authority(primary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_parser_rejects_ambiguous_or_dangerous_arguments() {
        for words in [
            vec!["start"],
            vec!["stop", "--all"],
            vec!["restart", "../x"],
            vec!["start", "x/y"],
            vec!["status", "a\nb"],
            vec!["list", "extra"],
            vec!["list", "--json", "--json"],
            vec!["--json"],
            vec!["--json", "--help"],
            vec!["show"],
        ] {
            assert!(parse(&words.into_iter().map(str::to_string).collect::<Vec<_>>()).is_err());
        }
        for words in [
            vec!["--json", "list"],
            vec!["status", "--json"],
            vec!["restart", "alpha"],
        ] {
            assert!(parse(&words.into_iter().map(str::to_string).collect::<Vec<_>>()).is_ok());
        }
    }

    #[test]
    fn strict_protocol_rejects_unknown_duplicate_and_stale_input() {
        for bytes in [
            br#"{"command":"start","id":"alpha","extra":1}"#.as_slice(),
            br#"{"command":"list","extra":1}"#,
            br#"{"command":"show","id":"alpha"}"#,
            br#"{"command":"start","id":"alpha","id":"beta"}"#,
            br#"{"command":"kill","id":"alpha"}"#,
            br#"{"command":"list"} trailing"#,
        ] {
            assert!(serde_json::from_slice::<Command>(bytes).is_err());
        }
        let instance = uuid::Uuid::new_v4();
        let mut req = Request {
            protocol: PROTOCOL,
            version: VERSION.into(),
            instance,
            request: uuid::Uuid::new_v4(),
            action: Command::List {},
        };
        assert!(req.validate(instance).is_ok());
        assert!(req.validate(uuid::Uuid::new_v4()).is_err());
        req.protocol += 1;
        assert!(req.validate(instance).is_err());
        req.protocol = PROTOCOL;
        req.version = "incompatible".into();
        assert!(req.validate(instance).is_err());
        assert!(Hello {
            protocol: PROTOCOL,
            version: VERSION.into(),
            instance,
            availability: Availability::Ready,
        }
        .validate()
        .is_ok());
        assert!(Hello {
            protocol: PROTOCOL,
            version: VERSION.into(),
            instance: uuid::Uuid::nil(),
            availability: Availability::Ready,
        }
        .validate()
        .is_err());
    }

    #[test]
    fn terminal_output_does_not_execute_server_text() {
        let out = terminal("a\tb\n\u{1b}]52;c;evil\u{7}");
        assert!(!out.chars().any(char::is_control));
        assert!(out.contains("\\u{1b}"));
    }

    #[test]
    fn terminal_escapes_directional_controls_but_preserves_ordinary_unicode() {
        let directional = [
            '\u{061c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}', '\u{202a}', '\u{202b}',
            '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
            '\u{206a}', '\u{206b}', '\u{206c}', '\u{206d}', '\u{206e}', '\u{206f}',
        ];
        for c in directional {
            let input = format!("alpha{c}exe");
            let output = terminal(&input);
            assert!(!output.contains(c));
            assert_eq!(output, format!("alpha{}exe", c.escape_default()));
        }
        let ordinary = "Сервер 日本語 العربية café 🧱";
        assert_eq!(terminal(ordinary), ordinary);
        // JSON escaping must preserve decoded values, not turn controls into
        // literal backslash text as the human formatter intentionally does.
        let original = "Alpha\u{202e}exe literal \\u202e \u{0085}\u{2066}文字\u{2069}";
        let encoded = json_terminal(&serde_json::to_string(original).unwrap());
        assert!(!encoded
            .chars()
            .any(|c| c.is_control() || directional_format(c)));
        assert_eq!(serde_json::from_str::<String>(&encoded).unwrap(), original);
    }

    #[test]
    fn old_restart_capable_protocol_is_refused_without_a_release_version_change() {
        let instance = uuid::Uuid::new_v4();
        assert_eq!(PROTOCOL, 3);
        for protocol in [1, 2] {
            // Prior authority-less versions do not advertise readiness at all.
            let old: Hello = serde_json::from_value(serde_json::json!({
                "protocol": protocol, "version": VERSION, "instance": instance
            }))
            .unwrap();
            assert_eq!(old.validate().unwrap_err().code, "incompatible");
        }
        let request = Request {
            protocol: 1,
            version: VERSION.into(),
            instance,
            request: uuid::Uuid::new_v4(),
            action: Command::Restart { id: "alpha".into() },
        };
        assert_eq!(request.validate(instance).unwrap_err().code, "incompatible");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn production_bootstrap_factory_precedes_settings_and_only_ui_turn_marks_ready() {
        // Source wiring only. No settings/runtime/window or discovery endpoint.
        let source = include_str!("../lib.rs");
        let entry = source
            .split("pub fn run() {")
            .nth(1)
            .unwrap()
            .split("fn run_gui(")
            .next()
            .unwrap();
        assert!(entry.contains("cli::with_authority(run_gui)"));
        assert!(!entry.contains("Settings::load"));
        assert!(!entry.contains("CoreState::"));
        let gui: String = source
            .split("fn run_gui(")
            .nth(1)
            .unwrap()
            .split("fn run_other_platforms(")
            .next()
            .unwrap()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(gui.contains("authority:cli::Authority"));
        assert!(gui.find("Settings::load").unwrap() < gui.find("Runtime::new").unwrap());
        assert!(gui.find("window.show()").unwrap() < gui.find("service.ready_callback()").unwrap());
        assert!(gui.contains("slint::invoke_from_event_loop(service.ready_callback())"));
        assert!(
            gui.find("shutdown_all(state,sink)").unwrap()
                < gui.rfind("service.close().await").unwrap()
        );
        let main = include_str!("../main.rs");
        assert!(
            main.find("cli::entry()").unwrap() < main.find("mc_server_manager_lib::run()").unwrap()
        );
    }
}
