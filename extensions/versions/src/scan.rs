//! Read a bounded set of metadata files. Never invoke Git, Cargo, npm or repository scripts.
use super::{
    Inventory, Item, Profile, Usage,
    github::{self, Source},
};
use anyhow::{Context, Result, ensure};
use semver::{Version, VersionReq};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};
use toml::{Table, Value};

const RUNE: &str = "anomalyco/rune";
const SCULTA: &str = "wrong-nebula/sculta";
const RSCODE: &str = "rokartur/rscode";

pub fn default_folder() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let preferred = home.join("Developer/repos");
    if preferred.is_dir() {
        return preferred;
    }
    ["developpment/repos", "development/repos"]
        .into_iter()
        .map(|name| home.join(name))
        .find(|p| p.is_dir())
        .unwrap_or(preferred)
}

fn read(path: &Path) -> Option<String> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    use std::io::Read;
    const MAX: u64 = 4 * 1024 * 1024;
    let file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX {
        return None;
    }
    let mut text = String::new();
    file.take(MAX + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX).then_some(text)
}

fn directories(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.')
            || name.chars().any(char::is_control)
            || matches!(
                name.as_ref(),
                "target"
                    | "node_modules"
                    | "vendor"
                    | "dist"
                    | "build"
                    | "artifacts"
                    | "fixtures"
                    | "tests"
                    | "examples"
                    | "prototypes"
            )
        {
            continue;
        }
        if entry.file_type()?.is_dir() {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

fn origin(git: &Path) -> Option<String> {
    let config = read(&git.join("config"))?;
    let mut origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            origin = line.eq_ignore_ascii_case("[remote \"origin\"]");
        } else if origin
            && let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
        {
            return github::slug(value.trim().trim_matches('"'));
        }
    }
    None
}

fn head(git: &Path) -> Option<String> {
    let head = read(&git.join("HEAD"))?;
    let head = head.trim();
    if crate::valid_revision(head) {
        return Some(head.to_ascii_lowercase());
    }
    let reference = head.strip_prefix("ref: refs/heads/")?;
    if git.join("refs").is_symlink() {
        return None;
    }
    let mut path = git.join("refs/heads");
    for part in reference.split('/') {
        if part.is_empty() || part.starts_with('.') || path.is_symlink() {
            return None;
        }
        path.push(part);
    }
    let sha = read(&path).or_else(|| {
        let packed = read(&git.join("packed-refs"))?;
        packed.lines().find_map(|line| {
            let (sha, name) = line.split_once(' ')?;
            (name == format!("refs/heads/{reference}")).then(|| sha.to_owned())
        })
    })?;
    crate::valid_revision(sha.trim()).then(|| sha.trim().to_ascii_lowercase())
}

// Projects without a package version can still be checked when HEAD is tagged.
fn tag_at_head(git: &Path, revision: &str) -> Option<String> {
    if revision.is_empty() {
        return None;
    }
    let mut tags = vec![];
    let refs = git.join("refs/tags");
    if !git.join("refs").is_symlink()
        && !refs.is_symlink()
        && let Ok(files) = fs::read_dir(refs)
    {
        for file in files.flatten() {
            if let Some(name) = file.file_name().to_str()
                && github::stable(name).is_some()
                && read(&file.path()).is_some_and(|v| v.trim() == revision)
            {
                tags.push(name.to_owned());
            }
        }
    }
    if let Some(packed) = read(&git.join("packed-refs")) {
        let mut lines = packed.lines().peekable();
        while let Some(line) = lines.next() {
            if let Some((sha, tag)) = line.split_once(" refs/tags/")
                && (sha == revision
                    || lines.peek().and_then(|v| v.strip_prefix('^')) == Some(revision))
                && github::stable(tag).is_some()
            {
                tags.push(tag.to_owned());
            }
        }
    }
    tags.into_iter().max_by_key(|tag| github::stable(tag))
}

fn path_revision(root: &Path, dir: &Path, path: &str) -> Option<String> {
    let package = dir.join(path).canonicalize().ok()?;
    for parent in package
        .ancestors()
        .take_while(|p| p.starts_with(root) && *p != root)
    {
        let git = parent.join(".git");
        if git.is_dir() && !git.is_symlink() {
            return head(&git);
        }
    }
    None
}

impl Inventory {
    fn insert(&mut self, id: &str, name: &str, usage: Usage) {
        self.items
            .entry(id.to_owned())
            .or_insert_with(|| Item {
                name: name.into(),
                uses: Default::default(),
            })
            .uses
            .insert(usage);
    }

    fn project(
        &mut self,
        slug: &str,
        project: &str,
        detail: &str,
        version: String,
        revision: String,
    ) {
        let name = match slug {
            SCULTA => "Sculta",
            RSCODE => "RSCode",
            RUNE => "Rune",
            _ => project,
        };
        let id = if slug == RUNE {
            "rune".to_owned()
        } else {
            format!("project:{slug}")
        };
        self.insert(
            &id,
            name,
            Usage {
                source: Source {
                    slug: slug.into(),
                    commits: slug == RUNE,
                },
                project: project.into(),
                detail: detail.into(),
                version,
                revision,
            },
        );
    }

    fn warn(&mut self, path: &Path) {
        self.warnings
            .push(format!("Could not read {}", path.display()));
    }
}

#[derive(Default, Deserialize)]
struct Lock {
    #[serde(default)]
    package: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    source: Option<String>,
}

impl Lock {
    fn version(&self, name: &str, req: &str) -> String {
        if let Some(exact) = req.strip_prefix('=')
            && Version::parse(exact).is_ok()
        {
            return exact.to_owned();
        }
        let Ok(req) = VersionReq::parse(req) else {
            return String::new();
        };
        let mut matches = self.package.iter().filter(|p| {
            p.name == name
                && p.source
                    .as_deref()
                    .is_some_and(|s| s.starts_with("registry+"))
                && Version::parse(&p.version).is_ok_and(|v| req.matches(&v))
        });
        match (matches.next(), matches.next()) {
            (Some(p), None) => p.version.clone(),
            _ => format!("requirement {req}"),
        }
    }

    fn revision(&self, name: &str, slug: &str, pin: &str) -> String {
        let mut matches = self
            .package
            .iter()
            .filter(|p| p.name == name)
            .filter_map(|p| {
                let (url, sha) = p
                    .source
                    .as_deref()?
                    .strip_prefix("git+")?
                    .rsplit_once('#')?;
                let repo = url.split('?').next()?;
                (github::slug(repo).as_deref() == Some(slug)
                    && crate::valid_revision(sha)
                    && (!github::revision(pin) || sha.starts_with(pin)))
                .then_some(sha)
            });
        match (matches.next(), matches.next()) {
            (Some(sha), None) => sha.to_owned(),
            _ if github::revision(pin) => pin.to_owned(),
            _ => String::new(),
        }
    }
}

struct Repository<'a> {
    profile: &'a Profile,
    root: &'a Path,
    path: &'a Path,
    name: &'a str,
    slug: Option<String>,
    toolchain: Option<String>,
    version: String,
    inventory: &'a mut Inventory,
}

impl Repository<'_> {
    fn usage(&self, file: &Path, slug: &str, version: String) -> Usage {
        Usage {
            source: Source {
                slug: slug.into(),
                commits: false,
            },
            project: self.name.into(),
            detail: file
                .strip_prefix(self.path)
                .unwrap_or(file)
                .display()
                .to_string(),
            version,
            revision: String::new(),
        }
    }

    fn rust(&mut self, dir: &Path) {
        for name in ["rust-toolchain.toml", "rust-toolchain"] {
            let path = dir.join(name);
            let Some(contents) = read(&path) else {
                continue;
            };
            let channel = if name == "rust-toolchain" && !contents.trim().starts_with('[') {
                Some(contents.trim().to_owned())
            } else {
                contents
                    .parse::<Table>()
                    .ok()
                    .and_then(|v| Some(v.get("toolchain")?.get("channel")?.as_str()?.to_owned()))
            };
            if let Some(channel) = channel {
                if dir == self.path {
                    self.toolchain = Some(channel.clone());
                }
                let usage = self.usage(&path, "rust-lang/rust", channel);
                self.inventory.insert("rust", "Rust", usage);
            } else {
                self.inventory.warn(&path);
            }
            break;
        }
    }

    fn dependencies(&mut self, path: &Path, table: &Table, lock: &Lock) {
        for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
            let Some(deps) = table.get(key).and_then(Value::as_table) else {
                continue;
            };
            for (alias, spec) in deps {
                if spec.get("workspace").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                let field = |key| spec.get(key).and_then(Value::as_str);
                let name = field("package").unwrap_or(alias);
                let known = self.profile.dependency(name);
                let git = field("git").and_then(github::slug);
                let local = field("path");
                if let Some(slug) = git.as_deref() {
                    let mut usage = self.usage(path, slug, String::new());
                    usage.source.commits = true;
                    usage.revision = lock.revision(name, slug, field("rev").unwrap_or_default());
                    if let Some((ref id, title, upstream)) = known
                        && slug == upstream
                    {
                        self.inventory.insert(id, title, usage);
                    } else {
                        self.inventory.insert(&format!("git:{slug}"), name, usage);
                    }
                } else if let Some((ref id, title, slug)) = known
                    && field("git").is_none()
                {
                    if let Some(local) = local {
                        if self.slug.as_deref() == Some(slug) {
                            continue;
                        }
                        let mut usage = self.usage(path, slug, String::new());
                        usage.source.commits = true;
                        usage.revision = path_revision(self.root, path.parent().unwrap(), local)
                            .unwrap_or_default();
                        self.inventory.insert(id, title, usage);
                    } else if id != "rune"
                        && let Some(req) = spec.as_str().or_else(|| field("version"))
                    {
                        let usage = self.usage(path, slug, lock.version(name, req));
                        self.inventory.insert(id, title, usage);
                    }
                }
            }
        }
    }

    fn cargo(&mut self, path: &Path, data: Table, lock: &Lock) {
        let workspace = data.get("workspace").and_then(Value::as_table);
        let package = data.get("package").or_else(|| workspace?.get("package"));
        if self.path == path.parent().unwrap()
            && let Some(version) = package
                .and_then(|p| p.get("version"))
                .and_then(Value::as_str)
        {
            self.version = version.into();
        }
        if self.toolchain.is_none()
            && let Some(msrv) = package
                .and_then(|p| p.get("rust-version"))
                .and_then(Value::as_str)
        {
            let usage = self.usage(path, "rust-lang/rust", format!("minimum {msrv}"));
            self.inventory.insert("rust", "Rust", usage);
        }
        self.dependencies(path, &data, lock);
        if let Some(workspace) = workspace {
            self.dependencies(path, workspace, lock);
        }
        if let Some(targets) = data.get("target").and_then(Value::as_table) {
            for target in targets.values().filter_map(Value::as_table) {
                self.dependencies(path, target, lock);
            }
        }
    }

    fn npm(&mut self, path: &Path, package: serde_json::Value) {
        if self.path == path.parent().unwrap()
            && self.version.is_empty()
            && let Some(version) = package["version"].as_str()
        {
            self.version = version.into();
        }
        for key in ["dependencies", "devDependencies"] {
            if let Some(version) = package[key]["@miden-sdk/miden-sdk"].as_str() {
                let usage = self.usage(path, "0xmiden/web-sdk", version.into());
                self.inventory.insert("miden", "Miden", usage);
            }
        }
    }

    fn walk(&mut self, dir: &Path, depth: usize, inherited: &Lock) {
        if depth > 0 && dir.join(".git").exists() {
            return;
        }
        self.rust(dir);
        let manifest = dir.join("Cargo.toml");
        let lockfile = dir.join("Cargo.lock");
        let lock = read(&lockfile).map(|data| {
            toml::from_str::<Lock>(&data).unwrap_or_else(|_| {
                self.inventory.warn(&lockfile);
                Lock::default()
            })
        });
        let lock = lock.as_ref().unwrap_or(inherited);
        if manifest.is_file() {
            if let Some(data) = read(&manifest).and_then(|v| v.parse::<Table>().ok()) {
                self.cargo(&manifest, data, lock);
            } else {
                self.inventory.warn(&manifest);
            }
        }
        let package = dir.join("package.json");
        if package.is_file() {
            if let Some(data) = read(&package).and_then(|v| serde_json::from_str(&v).ok()) {
                self.npm(&package, data);
            } else {
                self.inventory.warn(&package);
            }
        }
        if depth < 2 {
            match directories(dir) {
                Ok(children) => {
                    for child in children {
                        self.walk(&child, depth + 1, lock);
                    }
                }
                Err(_) => self.inventory.warn(dir),
            }
        } else if depth == 2 && dir.join("ui").symlink_metadata().is_ok_and(|m| m.is_dir()) {
            self.walk(&dir.join("ui"), depth + 1, lock);
        }
    }
}

fn repositories(root: &Path, profile: &Profile) -> Result<Inventory> {
    profile.validate()?;
    let root = root.canonicalize().with_context(|| {
        format!(
            "Cannot open {}. Choose a repositories folder.",
            root.display()
        )
    })?;
    let mut inventory = Inventory::default();
    let folders = directories(&root).with_context(|| format!("Cannot list {}", root.display()))?;
    ensure!(
        folders.len() <= 512,
        "Choose a folder with at most 512 projects."
    );
    for path in &folders {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let git = path.join(".git");
        let has_git = git.symlink_metadata().is_ok_and(|m| m.is_dir());
        if !has_git
            && ![
                "Cargo.toml",
                "rust-toolchain.toml",
                "rust-toolchain",
                "package.json",
                "go.mod",
                "apps",
                "crates",
            ]
            .iter()
            .any(|file| path.join(file).exists())
        {
            continue;
        }
        inventory.repositories += 1;
        let slug = has_git.then(|| origin(&git)).flatten().or_else(|| {
            match name.to_ascii_lowercase().as_str() {
                "sculta" | "sculpta" | "sculta-3d" => Some(SCULTA.into()),
                "rscode" => Some(RSCODE.into()),
                _ => None,
            }
        });
        let mut repo = Repository {
            profile,
            root: &root,
            path,
            name,
            slug,
            toolchain: None,
            version: String::new(),
            inventory: &mut inventory,
        };
        repo.walk(path, 0, &Lock::default());
        if let Some(slug) = repo.slug {
            let revision = if has_git {
                head(&git).unwrap_or_default()
            } else {
                String::new()
            };
            if repo.version.is_empty() {
                repo.version = tag_at_head(&git, &revision).unwrap_or_default();
            }
            repo.inventory
                .project(&slug, name, "Local checkout", repo.version, revision);
        }
    }
    Ok(inventory)
}

fn installed(inventory: &mut Inventory, npx: &Path, cask: &Path) {
    for dir in directories(npx).unwrap_or_default() {
        let path = dir.join("node_modules/sculta-3d/package.json");
        if let Some(package) =
            read(&path).and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
            && package["name"] == "sculta-3d"
            && let Some(version) = package["version"].as_str()
        {
            inventory.project(
                SCULTA,
                "sculta-3d",
                "npx cache",
                version.into(),
                String::new(),
            );
        }
    }
    for dir in directories(cask).unwrap_or_default() {
        if let Some(version) = dir.file_name().and_then(|s| s.to_str())
            && dir.join("RSCode.app").is_dir()
        {
            inventory.project(
                RSCODE,
                "RSCode",
                "Homebrew cask",
                version.into(),
                String::new(),
            );
        }
    }
}

pub fn scan(root: &Path, profile: &Profile) -> Result<Inventory> {
    let mut inventory = repositories(root, profile)?;
    if root == default_folder()
        && let Some(home) = std::env::var_os("HOME")
    {
        installed(
            &mut inventory,
            &PathBuf::from(home).join(".npm/_npx"),
            Path::new("/opt/homebrew/Caskroom/rscode"),
        );
    }
    Ok(inventory)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn write(base: &Path, file: &str, data: &str) {
        let path = base.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    #[test]
    fn resolves_workspace_members_pins_and_local_rune_without_running_tools() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let sha = "abcde12345".repeat(4);
        write(
            root,
            "rune/.git/config",
            "[remote \"origin\"]\nurl = https://github.com/anomalyco/rune.git",
        );
        write(root, "rune/.git/HEAD", "ref: refs/heads/dev\n");
        write(
            root,
            "rune/.git/packed-refs",
            &format!("{sha} refs/heads/dev\n"),
        );
        fs::create_dir_all(root.join("rune/crates/rune")).unwrap();
        write(
            root,
            "app/.git/config",
            "[remote \"origin\"]\nurl = git@github.com:Owner/app.git",
        );
        write(
            root,
            "app/rust-toolchain.toml",
            "[toolchain]\nchannel = '1.100.1'",
        );
        write(
            root,
            "app/Cargo.toml",
            "[workspace.package]\nversion = '0.2.0'\n[workspace.dependencies]\ndb = {package = 'turso', version = '0.8'}",
        );
        write(
            root,
            "app/Cargo.lock",
            "[[package]]\nname='turso'\nversion='0.8.4'\nsource='registry+index'",
        );
        write(
            root,
            "app/crates/ui/Cargo.toml",
            "[dependencies]\ndb.workspace = true\nrune = {path = '../../../rune/crates/rune'}",
        );
        write(
            root,
            "app/target/junk/Cargo.toml",
            "[dependencies]\nturso='=0.1.0'",
        );
        write(
            root,
            "app/tests/old/Cargo.toml",
            "[dependencies]\nturso='=0.1.0'",
        );
        write(
            root,
            "second/Cargo.toml",
            "[dependencies]\nrune = {git='https://github.com/anomalyco/rune',rev='1234567'}\nturso='=0.8.3'",
        );
        let inv = repositories(root, &Profile::default()).unwrap();
        assert_eq!(inv.repositories, 3);
        assert!(inv.warnings.is_empty());
        assert_eq!(
            inv.items["project:owner/app"].uses.first().unwrap().version,
            "0.2.0"
        );
        assert_eq!(inv.items["rust"].uses.first().unwrap().version, "1.100.1");
        assert_eq!(
            inv.items["turso"]
                .uses
                .iter()
                .map(|u| u.version.as_str())
                .collect::<Vec<_>>(),
            ["0.8.4", "0.8.3"]
        );
        assert!(
            inv.items["rune"]
                .uses
                .iter()
                .any(|u| u.project == "app" && u.revision == sha)
        );
        assert!(
            inv.items["rune"]
                .uses
                .iter()
                .any(|u| u.project == "second" && u.revision == "1234567")
        );
    }

    #[test]
    fn projects_without_version_metadata_use_the_tag_on_head() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let sha = "0123456789".repeat(4);
        write(
            root,
            "go/.git/config",
            "[remote \"origin\"]\nurl = git@github.com:Owner/go.git",
        );
        write(root, "go/.git/HEAD", &sha);
        write(root, "go/.git/refs/tags/v1.9.9", &sha);
        write(
            root,
            "go/.git/packed-refs",
            &format!(
                "{} refs/tags/v1.10.0\n^{sha}\n{} refs/tags/v2.0.0\n",
                "a".repeat(40),
                "b".repeat(40)
            ),
        );
        let inv = repositories(root, &Profile::default()).unwrap();
        let usage = inv.items["project:owner/go"].uses.first().unwrap();
        assert_eq!(usage.version, "v1.10.0");
        assert_eq!(usage.revision, sha);
    }

    #[test]
    fn independent_miden_versions_and_installed_tools() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "Example/apps/demo/Cargo.toml",
            "[dependencies]\nmiden-client = '=0.19.2'\nmiden-protocol = '=0.19.0'\nmiden-tx = '=0.19.0'",
        );
        write(
            root,
            "Example/apps/demo/ui/package.json",
            r#"{"dependencies":{"@miden-sdk/miden-sdk":"0.19.2"}}"#,
        );
        write(root, "broken/Cargo.toml", "[package");
        write(
            root,
            "npx/hash/node_modules/sculta-3d/package.json",
            r#"{"name":"sculta-3d","version":"0.4.7"}"#,
        );
        fs::create_dir_all(root.join("cask/1.151.0.3/RSCode.app")).unwrap();
        let mut inv = repositories(root, &Profile::default()).unwrap();
        installed(&mut inv, &root.join("npx"), &root.join("cask"));
        assert_eq!(inv.warnings.len(), 1);
        assert_eq!(inv.items["miden"].uses.len(), 3);
        assert!(
            inv.items["miden"]
                .uses
                .iter()
                .any(|u| u.source.slug == "0xmiden/protocol" && u.version == "0.19.0")
        );
        assert_eq!(
            inv.items["project:wrong-nebula/sculta"]
                .uses
                .first()
                .unwrap()
                .version,
            "0.4.7"
        );
        assert_eq!(
            inv.items["project:rokartur/rscode"]
                .uses
                .first()
                .unwrap()
                .version,
            "1.151.0.3"
        );
    }

    #[test]
    fn only_installed_configuration_enables_extra_packages() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "sample/Cargo.toml",
            "[dependencies]\nexample='=1.2.3'",
        );
        let mut profile = Profile::default();
        assert!(repositories(dir.path(), &profile).unwrap().items.is_empty());
        profile
            .cargo
            .insert("demo/example".into(), vec!["example".into()]);
        let inv = repositories(dir.path(), &profile).unwrap();
        let usage = inv.items["cargo:demo/example"].uses.first().unwrap();
        assert_eq!(usage.source.slug, "demo/example");
        assert_eq!(usage.version, "1.2.3");
    }
}
