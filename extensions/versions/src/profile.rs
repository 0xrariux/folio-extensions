use crate::{DEFINITION, github};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// A reviewed, data-only package. The engine owns file access and networking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub suggestions: Vec<String>,
    pub cargo: BTreeMap<String, Vec<String>>,
}

impl Default for Profile {
    fn default() -> Self {
        #[derive(Deserialize)]
        struct Definition {
            configuration: Profile,
        }
        serde_json::from_str::<Definition>(DEFINITION)
            .expect("valid bundled Versions definition")
            .configuration
    }
}

impl Profile {
    pub fn validate(&self) -> Result<()> {
        let mut seen = HashSet::new();
        ensure!(
            self.suggestions.len() <= 64
                && self.suggestions.iter().all(|id| {
                    (1..=220).contains(&id.len())
                        && id
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_.:/".contains(&c))
                        && seen.insert(id)
                }),
            "Invalid or duplicate suggestion"
        );
        ensure!(self.cargo.len() <= 128, "Too many GitHub sources");
        let mut packages = HashSet::new();
        for (slug, names) in &self.cargo {
            ensure!(
                github::valid_slug(slug) && slug == &slug.to_ascii_lowercase(),
                "Expected a lowercase GitHub owner/repository"
            );
            ensure!(
                !names.is_empty()
                    && names.iter().all(|name| {
                        (1..=128).contains(&name.len())
                            && name
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
                            && packages.insert(name)
                    }),
                "Invalid or duplicate Cargo package"
            );
        }
        ensure!(packages.len() <= 512, "Too many Cargo packages");
        Ok(())
    }

    /// Keep a distinct decision for each new upstream. Only the known Miden
    /// components share a decision, each with its own separate version.
    pub(crate) fn dependency<'a>(&'a self, name: &'a str) -> Option<(String, &'a str, &'a str)> {
        let upstream = self
            .cargo
            .iter()
            .find(|(_, names)| names.iter().any(|n| n == name))?
            .0
            .as_str();
        let (id, label) = match upstream {
            "tursodatabase/turso" => ("turso".to_owned(), "Turso DB Local"),
            "anomalyco/rune" => ("rune".to_owned(), "Rune"),
            "0xmiden/rust-sdk" | "0xmiden/protocol" | "0xmiden/miden-vm" | "0xmiden/crypto"
            | "0xmiden/node" => ("miden".to_owned(), "Miden"),
            _ => (format!("cargo:{upstream}"), name),
        };
        Some((id, label, upstream))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_ambiguous_mappings_and_non_github_destinations() {
        let mut p = Profile::default();
        p.validate().unwrap();
        p.cargo.insert("fork/rune".into(), vec!["rune".into()]);
        assert!(p.validate().is_err());
        let mut p = Profile::default();
        p.cargo
            .insert("https://example.com".into(), vec!["example".into()]);
        assert!(p.validate().is_err());
    }
}
