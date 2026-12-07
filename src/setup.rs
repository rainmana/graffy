//! First-run preferences. Environment bindings remain explicit per-tier overrides.
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use graffy_core::error::ModelError;
use graffy_providers::{ProviderKind, TierBinding, bindings_from_env};
use serde::{Deserialize, Serialize};

const PROFILE: &str = "model-profile.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    provider: String,
    model: String,
}

fn valid_model(model: &str) -> bool {
    !model.is_empty() && !model.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn first_run(home: &Path) -> Result<bool> {
    let has_binding = std::env::vars_os()
        .any(|(key, _)| key.to_str().is_some_and(|k| k.starts_with("GRAFFY_MODEL_")));
    Ok(!has_binding && !home.join(PROFILE).try_exists()?)
}

pub fn effective_bindings(home: &Path) -> Result<HashMap<String, TierBinding>> {
    let mut bindings = bindings_from_env();
    let path = home.join(PROFILE);
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(bindings),
        Err(err) => return Err(err).with_context(|| format!("cannot open {}", path.display())),
    };
    let hint = || {
        format!(
            "invalid model profile at {}; run `graffy setup` to replace it",
            path.display()
        )
    };
    let profile: Profile = serde_json::from_reader(file).map_err(|_| anyhow::anyhow!(hint()))?;
    let provider = ProviderKind::parse(&profile.provider).with_context(hint)?;
    if !valid_model(&profile.model) {
        bail!("{}", hint());
    }
    for tier in ["fast", "balanced", "frontier"] {
        if std::env::var_os(format!("GRAFFY_MODEL_{}", tier.to_ascii_uppercase())).is_none() {
            bindings
                .entry(tier.to_owned())
                .or_insert_with(|| TierBinding {
                    provider,
                    model: profile.model.clone(),
                });
        }
    }
    Ok(bindings)
}

fn answer(input: &mut impl BufRead, prompt: &str) -> Result<Option<String>> {
    print!("{prompt} ");
    io::stdout().flush()?;
    let mut line = String::new();
    let read = input.read_line(&mut line)?;
    let value = line.trim();
    Ok((read != 0 && value != "q").then(|| value.to_owned()))
}

#[derive(PartialEq)]
pub enum Choice {
    Live,
    Demo,
    Quit,
}

pub fn wizard(home: &Path) -> Result<Choice> {
    println!("Welcome to Graffy. Choose a model for drafting and review.");
    println!("Providers: ollama (local), anthropic, openai, openrouter, venice");
    println!("Type demo for an offline echo chat, or q to quit setup.");
    let mut input = io::stdin().lock();
    let provider = loop {
        let Some(value) = answer(&mut input, "Provider:")? else {
            return Ok(Choice::Quit);
        };
        if value == "demo" {
            return Ok(Choice::Demo);
        }
        if let Some(provider) = ProviderKind::parse(&value) {
            break provider;
        }
        println!("Choose one of the listed providers, demo, or q.");
    };
    if provider == ProviderKind::Ollama {
        println!("Use the name of an installed model from `ollama list`.");
    } else {
        println!("Use a model ID available in your provider account.");
    }
    let model = loop {
        let Some(value) = answer(&mut input, "Model ID:")? else {
            return Ok(Choice::Quit);
        };
        if valid_model(&value) {
            break value;
        }
        println!("Enter a model ID without spaces, or q to quit.");
    };
    fs::create_dir_all(home)?;
    let path = home.join(PROFILE);
    let mut file = tempfile::NamedTempFile::new_in(home)?;
    serde_json::to_writer_pretty(
        &mut file,
        &Profile {
            provider: provider.name().into(),
            model,
        },
    )?;
    writeln!(file)?;
    file.persist(&path)
        .with_context(|| format!("cannot save {}", path.display()))?;
    println!(
        "Saved default for fast, balanced and frontier to {}. GRAFFY_MODEL_* settings override individual tiers.",
        path.display()
    );
    Ok(Choice::Live)
}

pub fn missing_key(name: &str) -> Result<String, ModelError> {
    if super::chat_has_terminal() {
        let key =
            rpassword::prompt_password(format!("{name} (hidden, used for this session only): "))
                .map_err(|err| ModelError::Provider(format!("cannot read {name}: {err}")))?;
        if !key.trim().is_empty() {
            return Ok(key);
        }
    }
    Err(ModelError::Provider(format!("{name} is not set")))
}
