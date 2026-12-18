//! Only Configuration crosses into the synced tree. Stage files and recovery
//! records stay in the machine-local workspace until publication.
mod directory;

use crate::ai::Settings;
use anyhow::{Context, Result, ensure};
use directory::Directory;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs::File;
use std::path::{Component, Path, PathBuf};

const POINTER: &str = "root.json";
const SETTINGS: &str = "preferences.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pointer {
    root: PathBuf,
    prefix: PathBuf,
    // Pin each ancestor, including the mount and Configuration itself.
    parents: Vec<(u64, u64)>,
    workspace: Vec<(u64, u64)>,
}

pub struct Destination {
    pub root: PathBuf,
    pub prefix: PathBuf,
    pub runs: PathBuf,
    configuration: Directory,
    workspace: Directory,
}

fn local_path() -> Result<PathBuf> {
    env::var_os("XBOOK_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".xbook")))
        .context("Set XBOOK_CONFIG_DIR to a private, machine-local directory")
}

fn validate(root: &Path, prefix: &Path, local: &Path) -> Result<()> {
    ensure!(
        root.is_absolute()
            && root.file_name().is_some_and(|s| s == "XBook")
            && prefix
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            && !prefix.as_os_str().is_empty()
            && root.ends_with(prefix),
        "Expected an absolute XBook directory ending in the vault-relative prefix"
    );
    let vault = root.ancestors().nth(prefix.components().count()).unwrap();
    ensure!(
        !local.starts_with(vault) && !root.starts_with(local.join("runs")),
        "Keep machine-local storage outside the vault"
    );
    Ok(())
}

pub fn setup(root: &Path, prefix: &Path) -> Result<()> {
    let path = local_path()?;
    validate(root, prefix, &path)?;
    let book = Directory::open(root)?;
    book.writable()?;
    let local = if env::var_os("XBOOK_CONFIG_DIR").is_some() {
        Directory::open(&path)?
    } else {
        Directory::open(path.parent().context("Missing home directory")?)?.child(".xbook")?
    };
    let vault_depth = book.parents.len() - prefix.components().count();
    ensure!(
        !local.parents.starts_with(&book.parents[..vault_depth]),
        "Local storage resolves inside the vault"
    );
    local.writable()?;
    ensure!(
        !local.contains(POINTER)?,
        "Already configured. Use check-root"
    );
    let configuration = book.child("Configuration")?;
    configuration.writable()?;
    if configuration.contains(SETTINGS)? {
        Settings::read(configuration.editable(SETTINGS)?)?;
    } else {
        configuration.write(SETTINGS, &Settings::default(), false)?;
    }
    let workspace = local.child("runs")?;
    workspace.writable()?;
    configuration.recheck()?;
    local.write(
        POINTER,
        &Pointer {
            root: root.into(),
            prefix: prefix.into(),
            parents: configuration.parents,
            workspace: workspace.parents,
        },
        false,
    )
}

impl Destination {
    pub fn resolve(flag: Option<&Path>) -> Result<Self> {
        let local = local_path()?;
        let machine = Directory::open(&local)
            .with_context(|| format!("Run setup first. Local directory {}", local.display()))?;
        let saved: Pointer =
            serde_json::from_reader(machine.reader(POINTER).with_context(|| {
                format!(
                    "Run setup first. Missing or unsafe pointer in {}",
                    local.display()
                )
            })?)?;
        let root = flag
            .map(PathBuf::from)
            .or_else(|| env::var_os("XBOOK_ROOT").map(PathBuf::from))
            .unwrap_or_else(|| saved.root.clone());
        let access = || -> Result<Self> {
            ensure!(
                root == saved.root,
                "Override does not match the configured XBook"
            );
            validate(&root, &saved.prefix, &local)?;
            let configuration = Directory::verified(&root.join("Configuration"), &saved.parents)?;
            let runs = local.join("runs");
            let workspace = Directory::verified(&runs, &saved.workspace)?;
            workspace.writable()?;
            Ok(Self {
                root: root.clone(),
                prefix: saved.prefix,
                runs,
                configuration,
                workspace,
            })
        };
        access().with_context(|| {
            format!(
                "Suspended at {}. Local checkpoints retained in {}",
                root.display(),
                local.join("runs").display()
            )
        })
    }

    pub fn preferences(&self) -> Result<Settings> {
        let load = || {
            self.workspace.recheck()?;
            self.configuration.recheck()?;
            Directory::open(&self.root)?.writable()?;
            Settings::read(self.configuration.editable(SETTINGS)?)
        };
        load().with_context(|| format!(
            "Suspended at {}. Check Configuration/{} and mount availability. Local checkpoints retained in {}",
            self.root.display(), SETTINGS, self.runs.display()))
    }

    pub fn save(&self, settings: &Settings) -> Result<()> {
        self.configuration
            .write(SETTINGS, settings, true)
            .with_context(|| format!("Cannot save preferences at {}", self.root.display()))
    }

    pub fn check(&self) -> Result<()> {
        self.preferences().map(|_| ())
    }
}

pub fn input(path: &Path) -> Result<File> {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        env::current_dir()?.join(path)
    };
    let parent = path.parent().context("Expected an input file")?;
    Directory::open(parent)?.reader(path.file_name().context("Expected an input file")?)
}
