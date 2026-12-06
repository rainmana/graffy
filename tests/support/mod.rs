use std::process::Command;

/// Integration tests supply their own context policy, even when the person
/// running the suite has configured custom tiers in their shell.
pub fn command(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env_remove("GRAFFY_CONTEXT_MAX_BYTES");
    for (key, _) in std::env::vars_os() {
        if key
            .to_str()
            .is_some_and(|k| k.starts_with("GRAFFY_CONTEXT_MAX_BYTES_"))
        {
            command.env_remove(key);
        }
    }
    command
}
