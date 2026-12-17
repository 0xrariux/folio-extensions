# Versions

Choose **Versions** from the Folio sidebar after enabling the extension.
Review detected projects and dependencies. **Track** and **Ignore** save your
decisions. **Check GitHub** rereads the local metadata and requests public
releases, tags or commits for the tracked sources. **Changes by project** groups
the results into prompts you can review and copy.

The [installable package](module.json) defines the order of suggested items
and the mapping from Cargo package names to GitHub repositories. The
`configuration.cargo` keys are lowercase GitHub owner/repository names. Each
Cargo package may appear once. Additional upstreams have their own tracking
decision under `cargo:owner/repository`. The Miden components share a tracking
decision while keeping separate version histories.

The [Rust engine](src) runs inside Folio. It reads local project metadata and,
for the default projects folder, looks for the Sculta npm cache and the RSCode
Homebrew cask. It does not execute project code, edit dependencies, download
binaries, submit prompts or publish issues. The Folio host handles the interface,
storage, permission review and notebook backups.

## Access

- **Storage** saves the selected folder and review decisions in the notebook.
- **Repositories** reads manifests, toolchains, lockfiles and Git metadata.
- **Local tools** reads version metadata for Sculta and RSCode.
- **GitHub** requests public version information for followed sources.

The package uses the `versions` runtime, API 1 and data version 1. A previous
Versions 1.0 installation can keep its watchlist when updated.
