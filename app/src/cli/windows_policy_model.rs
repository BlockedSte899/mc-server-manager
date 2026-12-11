//! Synthetic Windows acceptance criteria, NOT a security descriptor evaluator.
//! No OS handles, token/ACL parser, pipe, console, startup factory or service IO.
//! "Verified" is supplied by fixtures, never evidence from a native adapter.
//!
//! Four tests (security gates, bootstrap choices, submission boundary and output
//! plan) are self-referential executable specifications of local model helpers.
//! They do NOT protect any production Windows adapter. When an adapter exists,
//! bind these cases to its real policy/IO/startup/output boundaries instead of
//! treating model assertions as production regression coverage.
//! Reused Request/Hello validators and formatters have narrower real-code
//! coverage; request_fixture does NOT test the current Linux read_frame.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Evidence {
    Unknown,
    Denied,
    Verified,
}

// Whole prospective bootstrap/connection trace, not claims available to either
// peer solely from a pipe name, PID, hello, or successful CreateFile.
const GATES: [&str; 9] = [
    "bootstrap token/user/logon scope",
    "owner queried on the same opened client handle",
    "explicit non-null protected allowlisted DACL",
    "exact client rights including READ_CONTROL without create-instance rights",
    "identification-only SQOS",
    "remote clients rejected",
    "first-instance acquisition and continuous authority ownership",
    "server-side client token validation and guaranteed revert",
    "unchanged identity/session/integrity policy at admission",
];

fn security_policy(evidence: &[Evidence; GATES.len()]) -> Result<(), &'static str> {
    for (name, state) in GATES.iter().zip(evidence) {
        if *state != Evidence::Verified {
            return Err(name);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Acquisition {
    Created,
    Exists,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bootstrap {
    Primary,
    Forwarded,
    Blocked,
}

fn bootstrap_policy(
    acquired: Acquisition,
    creation_verified: bool,
    peer_security: Result<(), &'static str>,
    hello: &Hello,
    shown: bool,
) -> Bootstrap {
    match acquired {
        // Creation evidence concerns our token, descriptor and retained owner,
        // not authentication of a client which may not have connected yet.
        Acquisition::Created if creation_verified => Bootstrap::Primary,
        Acquisition::Exists if peer_security.is_ok() && hello.validate().is_ok() && shown => {
            Bootstrap::Forwarded
        }
        Acquisition::Created | Acquisition::Exists | Acquisition::Failed => Bootstrap::Blocked,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Submission {
    // Proposed Windows-only boundary, NOT the current Linux EOF rule.
    ExactFrame,
    AwaitingUnixEof,
}

// A complete receive-buffer fixture, not a streaming parser or IO adapter.
// Does not call or test linux::read_frame, including its async IO/error paths.
// Reject bytes already observed after the frame before modeled admission.
// Future bytes cannot retroactively revoke an accepted action; a future native
// transport must discard the connection after its one response, never loop.
fn request_fixture(
    bytes: &[u8],
    boundary: Submission,
    hello: &Hello,
) -> Result<Request, &'static str> {
    if boundary != Submission::ExactFrame {
        return Err("unsupported_submission");
    }
    hello.validate().map_err(|_| "hello")?;
    let header: [u8; 4] = bytes
        .get(..4)
        .ok_or("incomplete_header")?
        .try_into()
        .map_err(|_| "incomplete_header")?;
    let size = u32::from_be_bytes(header) as usize;
    if size == 0 || size > 4096 {
        return Err("size");
    }
    if bytes.len() != 4 + size {
        return Err("incomplete_or_extra");
    }
    let req: Request = serde_json::from_slice(&bytes[4..]).map_err(|_| "json")?;
    req.validate(hello.instance).map_err(|_| "request")?;
    Ok(req)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputHandle {
    Redirected,
    Console,
    Missing,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputPlan {
    Preserve,
    AttachThenRecheck,
    Unavailable,
}

// Decide each stream separately. An attach operation must preserve/restore any
// other redirected stream; this pure model neither attaches nor writes.
fn output_policy(cli: bool, handle: OutputHandle, parent_console: bool) -> OutputPlan {
    match (cli, handle, parent_console) {
        (false, _, _) | (_, OutputHandle::Redirected | OutputHandle::Console, _) => {
            OutputPlan::Preserve
        }
        (true, OutputHandle::Missing, true) => OutputPlan::AttachThenRecheck,
        (true, OutputHandle::Missing | OutputHandle::Invalid, _) => OutputPlan::Unavailable,
    }
}

fn hello() -> Hello {
    Hello {
        protocol: PROTOCOL,
        version: VERSION.into(),
        instance: uuid::Uuid::new_v4(),
        availability: Availability::Ready,
    }
}

fn request(hello: &Hello) -> Request {
    Request {
        protocol: PROTOCOL,
        version: VERSION.into(),
        instance: hello.instance,
        request: uuid::Uuid::new_v4(),
        action: Command::List {},
    }
}

fn frame(bytes: &[u8]) -> Vec<u8> {
    let mut out = (bytes.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

#[test]
fn synthetic_security_matrix_fails_closed_for_every_missing_or_denied_gate() {
    // Self-referential executable spec; no production Windows adapter coverage.
    let pass = [Evidence::Verified; GATES.len()];
    assert_eq!(security_policy(&pass), Ok(()));
    for (index, name) in GATES.iter().enumerate() {
        for state in [Evidence::Unknown, Evidence::Denied] {
            let mut evidence = pass;
            evidence[index] = state;
            assert_eq!(security_policy(&evidence), Err(*name));
        }
    }
    // All 512 verified/unknown subsets: only the complete synthetic trace passes.
    for mask in 0..(1usize << GATES.len()) {
        let mut evidence = [Evidence::Unknown; GATES.len()];
        for (index, state) in evidence.iter_mut().enumerate() {
            if mask & (1 << index) != 0 {
                *state = Evidence::Verified;
            }
        }
        assert_eq!(
            security_policy(&evidence).is_ok(),
            mask == (1 << GATES.len()) - 1
        );
    }
}

#[test]
fn synthetic_startup_never_falls_back_to_primary_after_forwarding_failure() {
    // Self-referential executable spec; no production Windows startup coverage.
    let mut hello = hello();
    let security = security_policy(&[Evidence::Verified; GATES.len()]);
    for acquired in [
        Acquisition::Created,
        Acquisition::Exists,
        Acquisition::Failed,
    ] {
        assert_eq!(
            bootstrap_policy(acquired, false, Err("unproven"), &hello, true),
            Bootstrap::Blocked
        );
    }
    assert_eq!(
        bootstrap_policy(
            Acquisition::Created,
            true,
            Err("no peer yet"),
            &hello,
            false
        ),
        Bootstrap::Primary
    );
    assert_eq!(
        bootstrap_policy(Acquisition::Failed, true, security, &hello, true),
        Bootstrap::Blocked
    );
    for availability in [
        Availability::Starting,
        Availability::Ready,
        Availability::ShuttingDown,
    ] {
        hello.availability = availability;
        for shown in [false, true] {
            assert_eq!(
                bootstrap_policy(Acquisition::Exists, false, security, &hello, shown),
                if availability == Availability::Ready && shown {
                    Bootstrap::Forwarded
                } else {
                    Bootstrap::Blocked
                }
            );
        }
    }
    hello.availability = Availability::Ready;
    hello.protocol = 2;
    assert_eq!(
        bootstrap_policy(Acquisition::Exists, false, security, &hello, true),
        Bootstrap::Blocked
    );
}

#[test]
fn windows_candidate_submission_uses_v3_frame_not_unix_half_close() {
    // Self-referential executable spec, not a Windows or Linux transport test.
    let hello = hello();
    let mut payload = serde_json::to_vec(&request(&hello)).unwrap();
    let bytes = frame(&payload);
    assert!(request_fixture(&bytes, Submission::ExactFrame, &hello).is_ok());
    assert_eq!(
        request_fixture(&bytes, Submission::AwaitingUnixEof, &hello).unwrap_err(),
        "unsupported_submission"
    );
    for end in 0..bytes.len() {
        assert!(request_fixture(&bytes[..end], Submission::ExactFrame, &hello).is_err());
    }
    let mut doubled = bytes.clone();
    doubled.extend_from_slice(&bytes);
    assert!(request_fixture(&doubled, Submission::ExactFrame, &hello).is_err());
    let mut extra = bytes;
    extra.push(0);
    assert!(request_fixture(&extra, Submission::ExactFrame, &hello).is_err());
    payload.resize(4096, b' ');
    assert!(request_fixture(&frame(&payload), Submission::ExactFrame, &hello).is_ok());
    payload.push(b' ');
    assert!(request_fixture(&frame(&payload), Submission::ExactFrame, &hello).is_err());
}

#[test]
fn windows_candidate_rejects_frame_and_identity_errors_before_modeled_dispatch() {
    let hello = hello();
    for bytes in [
        0u32.to_be_bytes().to_vec(),
        4097u32.to_be_bytes().to_vec(),
        u32::MAX.to_be_bytes().to_vec(),
        frame(b"{}"),
        frame(b"null"),
        frame(b"{\"protocol\":3,\"protocol\":3}"),
        frame(&[0xff]),
    ] {
        assert!(request_fixture(&bytes, Submission::ExactFrame, &hello).is_err());
    }
    for field in ["protocol", "version", "instance", "request", "extra"] {
        let mut value = serde_json::to_value(request(&hello)).unwrap();
        value[field] = match field {
            "protocol" => serde_json::json!(2),
            "version" => serde_json::json!("old"),
            "instance" => serde_json::json!(uuid::Uuid::new_v4()),
            "request" => serde_json::json!(uuid::Uuid::nil()),
            _ => serde_json::json!(true),
        };
        let bytes = frame(&serde_json::to_vec(&value).unwrap());
        assert!(request_fixture(&bytes, Submission::ExactFrame, &hello).is_err());
    }
    let duplicate = serde_json::to_string(&request(&hello))
        .unwrap()
        .replace("\"protocol\":3", "\"protocol\":3,\"protocol\":3");
    assert!(request_fixture(&frame(duplicate.as_bytes()), Submission::ExactFrame, &hello).is_err());
    let mut invalid_id = request(&hello);
    invalid_id.action = Command::Start {
        id: "../other".into(),
    };
    assert!(request_fixture(
        &frame(&serde_json::to_vec(&invalid_id).unwrap()),
        Submission::ExactFrame,
        &hello
    )
    .is_err());
}

#[test]
fn candidate_checks_real_hello_validation_before_any_request() {
    let mut hello = hello();
    let bytes = frame(&serde_json::to_vec(&request(&hello)).unwrap());
    for availability in [Availability::Starting, Availability::ShuttingDown] {
        hello.availability = availability;
        assert_eq!(
            request_fixture(&bytes, Submission::ExactFrame, &hello).unwrap_err(),
            "hello"
        );
    }
    hello.availability = Availability::Ready;
    hello.instance = uuid::Uuid::nil();
    assert!(request_fixture(&bytes, Submission::ExactFrame, &hello).is_err());
}

#[test]
fn gui_subsystem_output_matrix_preserves_redirection_independently_per_stream() {
    // Self-referential executable spec; no production Windows output coverage.
    for parent_console in [false, true] {
        for handle in [OutputHandle::Redirected, OutputHandle::Console] {
            assert_eq!(
                output_policy(true, handle, parent_console),
                OutputPlan::Preserve
            );
        }
        assert_eq!(
            output_policy(true, OutputHandle::Invalid, parent_console),
            OutputPlan::Unavailable
        );
        for handle in [
            OutputHandle::Redirected,
            OutputHandle::Console,
            OutputHandle::Missing,
            OutputHandle::Invalid,
        ] {
            assert_eq!(
                output_policy(false, handle, parent_console),
                OutputPlan::Preserve
            );
        }
    }
    assert_eq!(
        output_policy(true, OutputHandle::Missing, false),
        OutputPlan::Unavailable
    );
    assert_eq!(
        output_policy(true, OutputHandle::Missing, true),
        OutputPlan::AttachThenRecheck
    );
    // Mixed case: attaching for stderr must NOT replace redirected JSON stdout.
    assert_eq!(
        output_policy(true, OutputHandle::Redirected, true),
        OutputPlan::Preserve
    );
    assert_eq!(
        output_policy(true, OutputHandle::Missing, true),
        OutputPlan::AttachThenRecheck
    );
    // A failed attachment leaves no output capability. Never report delivery.
    assert_eq!(
        output_policy(true, OutputHandle::Missing, false),
        OutputPlan::Unavailable
    );
}

#[test]
fn candidate_output_fixture_keeps_existing_json_envelope_and_human_escaping() {
    let failure = Outcome::Error {
        error: Failure::new("not_supported", "fixture\u{202e}\u{1b}"),
    };
    let text = json_terminal(
        &serde_json::to_string(&serde_json::json!({
            "protocol": PROTOCOL, "version": VERSION, "result": failure
        }))
        .unwrap(),
    );
    let decoded: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded["protocol"], 3);
    assert_eq!(decoded["result"]["error"]["code"], "not_supported");
    assert!(!text.contains('\n'));
    assert!(!text.chars().any(directional_format));
    assert!(!terminal("fixture\u{202e}\u{1b}")
        .chars()
        .any(|c| c.is_control() || directional_format(c)));
    // Serialization is NOT evidence that any inherited Windows handle works.
}

#[cfg(not(target_os = "linux"))]
#[test]
fn non_linux_production_actions_remain_fail_closed() {
    for action in [
        Command::List {},
        Command::Status { id: None },
        Command::Start { id: "alpha".into() },
        Command::Stop { id: "alpha".into() },
        Command::Restart { id: "alpha".into() },
    ] {
        assert_eq!(client(action).unwrap_err().code, "not_supported");
    }
}
