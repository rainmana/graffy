//! Drive first run through the installed binary's CLI with isolated settings.
use std::path::Path;
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_graffy");

fn isolated(program: &str, home: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("TERM", "xterm-256color")
        .env("GRAFFY_HOME", home);
    cmd
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[cfg(unix)]
fn terminal(home: &Path, args: &[&str], steps: &[&str]) -> String {
    let out = isolated("python3", home)
        .args([
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/pty_drive.py"),
            "20",
            BIN,
        ])
        .args(args)
        .arg("---")
        .args(steps)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{} {}",
        String::from_utf8_lossy(&out.stderr),
        stdout(&out)
    );
    stdout(&out)
}

#[cfg(unix)]
#[test]
fn setup_persists_only_the_model_and_doctor_uses_environment_overrides() {
    let home = tempfile::tempdir().unwrap();
    let profile = home.path().join("model-profile.json");
    terminal(
        home.path(),
        &[],
        &[
            "expect=Provider:",
            "send=unknown\r",
            "expect=Choose one",
            "send=ollama\r",
            "expect=Model ID:",
            "send=fixture:tag\r",
            "expect=graffy chat",
            "expect=ready",
            "send=/quit\r",
        ],
    );
    let saved = std::fs::read(&profile).unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!({"provider":"ollama","model":"fixture:tag"})
    );
    let doctor = isolated(BIN, home.path())
        .env("GRAFFY_MODEL_FRONTIER", "venice:override")
        .arg("doctor")
        .output()
        .unwrap();
    assert!(doctor.status.success());
    let tiers = stdout(&doctor);
    assert!(
        tiers.contains("balanced   -> ollama:fixture:tag")
            && tiers.contains("fast       -> ollama:fixture:tag")
            && tiers.contains("frontier   -> venice:override"),
        "{tiers}"
    );
    let returning = terminal(
        home.path(),
        &[],
        &["expect=graffy chat", "expect=ready", "send=/quit\r"],
    );
    assert!(!returning.contains("Provider:"));
    terminal(
        home.path(),
        &["setup"],
        &[
            "expect=Provider:",
            "send=openai\r",
            "expect=Model ID:",
            "send=q\r",
        ],
    );
    assert_eq!(std::fs::read(profile).unwrap(), saved);
}

#[cfg(unix)]
#[test]
fn demo_and_quit_leave_first_run_available() {
    let home = tempfile::tempdir().unwrap();
    terminal(home.path(), &[], &["expect=Provider:", "send=q\r"]);
    terminal(
        home.path(),
        &[],
        &[
            "expect=Provider:",
            "send=demo\r",
            "expect=OFFLINE ECHO",
            "expect=graffy chat",
            "expect=ready",
            "send=/quit\r",
        ],
    );
    assert!(!home.path().join("model-profile.json").exists());
}

#[cfg(unix)]
#[test]
fn a_hosted_key_is_prompted_privately_and_never_saved() {
    let home = tempfile::tempdir().unwrap();
    let transcript = terminal(
        home.path(),
        &["setup"],
        &[
            "expect=Provider:",
            "send=venice\r",
            "expect=Model ID:",
            "send=fixture\r",
            "expect=VENICE_API_KEY (hidden, used for this session only):",
            "secret=fixture-only-secret",
            "expect=graffy chat",
            "expect=ready",
            "send=/quit\r",
        ],
    );
    assert!(!transcript.contains("fixture-only-secret"));
    let profile: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.path().join("model-profile.json")).unwrap())
            .unwrap();
    assert_eq!(
        profile,
        serde_json::json!({"provider":"venice","model":"fixture"})
    );
}

#[test]
fn redirected_input_never_enters_setup_or_reads_a_credential() {
    let home = tempfile::tempdir().unwrap();
    let bare = isolated(BIN, home.path()).output().unwrap();
    assert_eq!(bare.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bare.stderr).contains("graffy setup"));
    assert!(!stdout(&bare).contains("Provider:"));
    let setup = isolated(BIN, home.path()).arg("setup").output().unwrap();
    assert!(!setup.status.success());
    assert!(String::from_utf8_lossy(&setup.stderr).contains("interactive terminal"));
    let profile = home.path().join("model-profile.json");
    assert!(!profile.exists());
    std::fs::write(&profile, r#"{"provider":"venice","model":"fixture"}"#).unwrap();
    let missing_key = isolated(BIN, home.path()).output().unwrap();
    assert_eq!(missing_key.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing_key.stderr).contains("VENICE_API_KEY is not set"));
    std::fs::write(profile, "bad profile").unwrap();
    let invalid = isolated(BIN, home.path()).output().unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("invalid model profile"));
    assert!(
        isolated(BIN, home.path())
            .args(["chat", "--offline"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn chat_shortcuts_and_toggling_trace_do_not_dispatch_a_turn() {
    let home = tempfile::tempdir().unwrap();
    let output = terminal(
        home.path(),
        &["chat", "--offline", "--tui"],
        &[
            "expect=graffy chat",
            "expect=RUN TRACE",
            "expect=ready",
            "send=/help\r",
            "expect=conversations.",
            "send=/session\r",
            "expect=Send",
            "send=unsent draft",
            "send=\x1bOQ",
            "send=\x1bOQ",
            "expect=RUN TRACE",
            "interrupt",
        ],
    );
    assert!(!output.contains("resume this chat:"));
    assert!(
        std::fs::read_dir(home.path().join("runs"))
            .into_iter()
            .flatten()
            .next()
            .is_none()
    );
}
