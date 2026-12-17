//! Versions runtime for Folio. The host owns the interface, module grants and persistence.
pub mod github;
mod profile;
pub mod scan;

use github::{Kind, Remote, Source, Status};
pub use profile::Profile;
use std::collections::{BTreeMap, BTreeSet};

pub const DEFINITION: &str = include_str!("../module.json");

pub fn valid_revision(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

#[derive(Default, Debug)]
pub struct Inventory {
    pub items: BTreeMap<String, Item>,
    pub repositories: usize,
    pub warnings: Vec<String>,
}
#[derive(Debug)]
pub struct Item {
    pub name: String,
    pub uses: BTreeSet<Usage>,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Usage {
    pub source: Source,
    pub project: String,
    pub detail: String,
    pub version: String,
    pub revision: String,
}

impl Usage {
    pub fn local(&self, remote: Option<&Remote>) -> &str {
        if self.source.commits
            || remote.is_some_and(|r| r.kind == Kind::Commit)
            || self.version.is_empty()
        {
            &self.revision
        } else {
            &self.version
        }
    }

    pub fn status(&self, remote: &Remote) -> Status {
        github::compare(self.local(Some(remote)), remote)
    }

    fn instruction(&self, name: &str, remote: &Remote, project: bool) -> String {
        let local = self.local(Some(remote));
        let target = &remote.value;
        let url = remote.url(&self.source);
        let task = if project || self.detail == "Local checkout" {
            format!(
                "Check how {name} is installed or built and update it from {local} to {target}. Preserve local changes and settings."
            )
        } else {
            format!(
                "Update the {name} dependency in this repository from {local} to {target}. Check compatibility, update the relevant pins and lockfiles together, and adapt affected code."
            )
        };
        let caution = if remote.kind == Kind::Commit {
            " Compare the two commits first. If the local commit is ahead or has diverged, stop and explain the differences."
        } else {
            ""
        };
        let notes = match name {
            "Rust" => {
                " Check the toolchain and CI, keeping the minimum supported Rust version separate."
            }
            "Turso DB Local" => {
                " Verify existing databases, encryption and backup restoration before changing storage compatibility."
            }
            "Rune" => {
                " Keep related crates, vendor patches and any revision files aligned. Test the UI."
            }
            "Miden" => {
                " Check compatibility across SDK, protocol and VM versions before updating any package."
            }
            _ => "",
        };
        format!(
            "{} · {}\n{task}{caution}{notes}\n{url}",
            self.project, self.detail
        )
    }
}

#[derive(Clone, Copy)]
pub struct Change<'a> {
    pub name: &'a str,
    pub usage: &'a Usage,
    pub remote: &'a Remote,
    pub project: bool,
}

pub fn prompt<'a>(changes: impl Iterator<Item = Change<'a>>) -> String {
    let tasks = changes
        .map(|change| {
            change
                .usage
                .instruction(change.name, change.remote, change.project)
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    format!(
        "{tasks}\n\nReview the upstream changes first. Follow the repository instructions. Verify the resulting versions, run the relevant checks and summarize changes and risks. Do not push or publish."
    )
}
