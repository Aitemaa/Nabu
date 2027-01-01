mod change;
mod duplicates;
mod look;
mod search;
mod usage;
mod walk;

pub use look::thumbnail;
use nabu_engine::{Engine, Folders};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Watch;
use crate::guard::Guard;
use crate::proposals::Proposals;

pub enum Reply {
    Done {
        data: Value,
        /// Part of a file, kept apart from what Nabu says about it.
        text: Option<String>,
        /// A JPEG.
        image: Option<Vec<u8>>,
    },
    /// The user has to approve a proposal first.
    Ask {
        id: String,
        /// Names every step or group of steps, unless that is too long for a question.
        question: Option<String>,
    },
}

impl From<Value> for Reply {
    fn from(data: Value) -> Self {
        Self::Done {
            data,
            text: None,
            image: None,
        }
    }
}

/// Runs the tools for one agent.
pub struct Agent {
    folders: Folders,
    engine: Engine,
    proposals: Proposals,
    /// Kept in the history. Starts with "agent".
    who: String,
}

impl Agent {
    pub fn from_env(who: &str) -> Result<Self, String> {
        let folders = Folders::from_env()?;
        Ok(Self {
            engine: Engine::of(&folders),
            proposals: Proposals::new(&folders),
            who: who.to_string(),
            folders,
        })
    }

    pub fn call(&self, name: &str, input: &Value, watch: Watch) -> Result<Reply, String> {
        // Read every time, so that the user's changes count at once.
        let guard = Guard::load(&self.folders)?;
        match name {
            "list" => look::list(&guard, &parse(input)?),
            "read" => look::read(&guard, &parse(input)?),
            "search" => search::search(&guard, &parse(input)?, watch),
            "disk_usage" => usage::disk_usage(&guard, &parse(input)?, watch),
            "find_duplicates" => duplicates::find(&guard, &parse(input)?, watch),
            "propose_changes" => self.propose(&guard, parse(input)?, watch),
            "check_proposal" => self.check(&parse(input)?),
            "get_selection" => look::selection(&guard, &self.folders),
            "undo" => self.undo(&guard, &parse(input)?, watch),
            _ => Err(format!("unknown tool {name}")),
        }
    }
}

fn parse<T: DeserializeOwned>(input: &Value) -> Result<T, String> {
    T::deserialize(input).map_err(|e| format!("the input is wrong: {e}"))
}
