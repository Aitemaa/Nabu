//! What AI agents can do with files: shared folders, approvals, tools and MCP.

mod dates;
mod guard;
mod mcp;
mod proposals;
mod schema;
mod selection;
mod tools;

use std::fs;
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::path::Path;

use serde_json::{Value, json};

pub use guard::{Guard, Level, Share, Shares};
pub use mcp::serve;
pub use proposals::{Proposal, Proposals, State, What};
pub use selection::Publisher;
pub use tools::{Agent, Reply, thumbnail};

/// Is told how far a tool is, and of how much when that is known. Can stop it.
pub type Watch<'a> = &'a mut dyn FnMut(f64, Option<f64>) -> ControlFlow<()>;

/// Runs one tool and prints its result, or lists every tool when `name` is `None`.
pub fn run_tool(
    name: Option<&str>,
    input: Option<&str>,
    picture: Option<&Path>,
    watch: Watch,
) -> Result<(), String> {
    let Some(name) = name else {
        return print(&schema::tools());
    };
    let text = match input {
        Some("-") => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| format!("cannot read standard input: {e}"))?;
            text
        }
        text => text.unwrap_or("{}").to_string(),
    };
    let input = serde_json::from_str(&text).map_err(|e| format!("the input is not JSON: {e}"))?;
    let agent = Agent::from_env("agent")?;
    let mut reply = match agent.call(name, &input, watch)? {
        Reply::Ask { id, .. } => agent.waiting(&id)?,
        reply => reply,
    };
    if let Some(path) = picture {
        let Reply::Done { image, .. } = &mut reply else {
            unreachable!("questions were answered above")
        };
        let jpeg = image
            .take()
            .ok_or_else(|| format!("{name} gave no picture"))?;
        fs::write(path, jpeg).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    if let Reply::Done { mut data, text, .. } = reply {
        if let Some(text) = text {
            data["text"] = json!(text);
        }
        print(&data)?;
    }
    Ok(())
}

fn print(value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let _ = writeln!(std::io::stdout(), "{text}");
    Ok(())
}
