//! Public GitHub metadata only. Never fetch an arbitrary URL from a checkout.
use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    sync::Weak,
    time::Duration,
};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Source {
    pub slug: String,
    pub commits: bool,
}

pub fn slug(url: &str) -> Option<String> {
    let path = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
        "git+https://github.com/",
    ]
    .iter()
    .find_map(|prefix| url.strip_prefix(prefix))?
    .trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    valid_slug(path).then(|| path.to_ascii_lowercase())
}

pub(crate) fn valid_slug(path: &str) -> bool {
    path.split_once('/').is_some_and(|(owner, repo)| {
        [owner, repo].iter().all(|s| {
            (1..=100).contains(&s.len())
                && !matches!(*s, "." | "..")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Release,
    Tag,
    Commit,
}

#[derive(Debug)]
pub struct Remote {
    pub kind: Kind,
    pub value: String,
}

pub type Results = BTreeMap<Source, Result<Remote, String>>;

impl Remote {
    pub fn url(&self, source: &Source) -> String {
        let path = match self.kind {
            Kind::Release => "releases/tag",
            Kind::Tag => "tree",
            Kind::Commit => "commit",
        };
        format!("https://github.com/{}/{path}/{}", source.slug, self.value)
    }
}

// RSCode uses four numeric components. Keep the packaging revision significant.
fn number(value: &str) -> Option<(Version, u64)> {
    let value = value.strip_prefix('v').unwrap_or(value);
    let (version, build) = if let Ok(v) = Version::parse(value) {
        (v, 0)
    } else {
        let (base, revision) = value.rsplit_once('.')?;
        (Version::parse(base).ok()?, revision.parse().ok()?)
    };
    (version.build.is_empty() && value.len() <= 80).then_some((version, build))
}

pub(super) fn stable(value: &str) -> Option<(Version, u64)> {
    number(value).filter(|(version, _)| version.pre.is_empty())
}

pub fn revision(value: &str) -> bool {
    (7..=40).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_hexdigit())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Current,
    Update,
    Ahead,
    Different,
    Unknown,
}

impl Status {
    pub fn actionable(self) -> bool {
        matches!(self, Self::Update | Self::Different)
    }
}

pub fn compare(local: &str, remote: &Remote) -> Status {
    use std::cmp::Ordering::*;
    if remote.kind == Kind::Commit {
        if !revision(local) {
            return Status::Unknown;
        }
        // An unequal SHA says nothing about ancestry or local-only changes.
        return if remote.value.starts_with(&local.to_ascii_lowercase()) {
            Status::Current
        } else {
            Status::Different
        };
    }
    match number(local)
        .zip(number(&remote.value))
        .map(|(a, b)| a.cmp(&b))
    {
        Some(Less) => Status::Update,
        Some(Equal) => Status::Current,
        Some(Greater) => Status::Ahead,
        None => Status::Unknown,
    }
}

fn resolve(source: &Source, mut get: impl FnMut(&str) -> Result<Option<Value>>) -> Result<Remote> {
    if !source.commits {
        if let Some(release) = get("releases/latest")? {
            let tag = release["tag_name"]
                .as_str()
                .context("Missing release tag")?;
            if release["draft"] != true && release["prerelease"] != true && stable(tag).is_some() {
                return Ok(Remote {
                    kind: Kind::Release,
                    value: tag.to_owned(),
                });
            }
        }
        let tags = get("tags?per_page=100")?.context("GitHub repository unavailable")?;
        let tags = tags.as_array().context("Invalid GitHub tags")?;
        if let Some((_, tag)) = tags
            .iter()
            .filter_map(|t| t["name"].as_str())
            .filter_map(|tag| Some((stable(tag)?, tag)))
            .max_by(|a, b| a.0.cmp(&b.0))
        {
            return Ok(Remote {
                kind: Kind::Tag,
                value: tag.to_owned(),
            });
        }
    }
    let head = get("commits?per_page=1")?.context("GitHub repository unavailable")?;
    let sha = head[0]["sha"]
        .as_str()
        .filter(|v| crate::valid_revision(v))
        .context("Missing default branch commit")?;
    Ok(Remote {
        kind: Kind::Commit,
        value: sha.to_ascii_lowercase(),
    })
}

pub fn check(sources: BTreeSet<Source>, active: Weak<()>) -> Result<Results> {
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .user_agent(concat!("Folio-Versions/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let mut results = Results::new();
    let mut limited = false;
    for source in sources {
        if active.upgrade().is_none() {
            break;
        }
        let result = resolve(&source, |path| {
            ensure!(active.upgrade().is_some(), "Module closed");
            ensure!(valid_slug(&source.slug), "Invalid repository");
            ensure!(!limited, "GitHub rate limit reached. Try again later.");
            let response = client
                .get(format!(
                    "https://api.github.com/repos/{}/{path}",
                    source.slug
                ))
                .send()
                .map_err(|_| anyhow::anyhow!("Cannot reach GitHub. Try again later."))?;
            match response.status().as_u16() {
                200 => {}
                404 => return Ok(None),
                429 => {
                    limited = true;
                    bail!("GitHub rate limit reached. Try again later.");
                }
                403 => {
                    limited = response
                        .headers()
                        .get("x-ratelimit-remaining")
                        .is_some_and(|v| v == "0");
                    bail!("GitHub refused access or rate limited this check.");
                }
                status => bail!("GitHub returned HTTP {status}"),
            }
            const LIMIT: u64 = 2 * 1024 * 1024;
            let mut bytes = vec![];
            response.take(LIMIT + 1).read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 <= LIMIT, "GitHub response too large");
            Ok(Some(serde_json::from_slice(&bytes)?))
        });
        results.insert(source, result.map_err(|e| e.to_string()));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[ignore = "manual GitHub API smoke test using only public upstreams"]
    fn public_upstreams() {
        let sources = [
            "rust-lang/rust",
            "anomalyco/rune",
            "tursodatabase/turso",
            "0xmiden/protocol",
            "0xmiden/rust-sdk",
            "0xmiden/web-sdk",
            "wrong-nebula/sculta",
            "rokartur/rscode",
        ]
        .into_iter()
        .map(|slug| Source {
            slug: slug.into(),
            commits: slug == "anomalyco/rune",
        })
        .collect();
        let active = std::sync::Arc::new(());
        let results = check(sources, std::sync::Arc::downgrade(&active)).unwrap();
        for (source, result) in &results {
            println!("{} {result:?}", source.slug);
        }
        assert_eq!(results.len(), 8);
        assert!(results.values().all(Result::is_ok));
    }

    #[test]
    fn only_plain_github_repositories_are_accepted() {
        for url in [
            "https://github.com/u/P.git",
            "git@github.com:U/p",
            "ssh://git@github.com/u/p/",
        ] {
            assert_eq!(slug(url).as_deref(), Some("u/p"));
        }
        for url in [
            "https://github.com/u/../token",
            "https://github.com/u/..",
            "https://github.com/owner/r?key=x",
            "https://token@github.com/u/p",
            "file:///tmp/x",
            "https://github.com.example/u/p",
        ] {
            assert_eq!(slug(url), None);
        }
    }

    #[test]
    fn stable_releases_four_part_builds_and_sorted_tags() {
        let source = Source {
            slug: "u/p".into(),
            commits: false,
        };
        let latest = resolve(&source, |path| {
            assert_eq!(path, "releases/latest");
            Ok(Some(json!({"tag_name":"v1.151.0.10"})))
        })
        .unwrap();
        assert_eq!(compare("1.151.0.9", &latest), Status::Update);
        assert_eq!(compare("1.151.0.10", &latest), Status::Current);
        assert_eq!(compare("1.152.0", &latest), Status::Ahead);
        let tag = resolve(&source, |path| Ok(match path {
            "releases/latest" => None,
            "tags?per_page=100" => Some(json!([{"name":"v1.9.4"},{"name":"v1.10.0"},{"name":"v2.0.0-rc.1"},{"name":"other-4.0.0"}])),
            _ => panic!(),
        })).unwrap();
        assert_eq!(tag.value, "v1.10.0");
        assert_eq!(tag.kind, Kind::Tag);
        assert_eq!(compare("1.9.9", &tag), Status::Update);
        assert_eq!(compare("stable", &tag), Status::Unknown);
        assert_eq!(compare("1.10.0-rc.1", &tag), Status::Update);
        assert!(resolve(&source, |_| bail!("offline")).is_err());
    }

    #[test]
    fn unversioned_sources_use_default_branch_without_guessing_ancestry() {
        for commits in [false, true] {
            let source = Source {
                slug: "anomalyco/rune".into(),
                commits,
            };
            let remote = resolve(&source, |path| {
                Ok(match path {
                    "releases/latest" if !commits => None,
                    "tags?per_page=100" if !commits => Some(json!([])),
                    "commits?per_page=1" => Some(json!([{"sha":"abcde12345".repeat(4)}])),
                    _ => panic!(),
                })
            })
            .unwrap();
            assert_eq!(compare("abcde12345", &remote), Status::Current);
            assert_eq!(compare("aaaaaaa", &remote), Status::Different);
            assert_eq!(compare("0.1.0", &remote), Status::Unknown);
        }
    }
}
