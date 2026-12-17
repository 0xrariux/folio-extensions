# Folio Extensions

The public extension catalog and native extension sources for [Folio](https://github.com/0xrariux/folio).

| Extension | What it does | Package |
| --- | --- | --- |
| [Versions](extensions/versions) | Review local projects and dependencies, compare versions against GitHub and copy update prompts grouped by project. | [Definition](extensions/versions/module.json) |

## Install from Folio

Use a Folio build with online Library support. Open **Library → Discover** and
select **Refresh** to request the [public catalog](https://raw.githubusercontent.com/0xrariux/folio-extensions/main/catalog.json).
Choose **Install**, review the requested access and confirm. In **Installed**,
enable the extension. You can update, disable, uninstall or reinstall each
extension independently. Updates require review and start disabled.

Each entry in the catalog contains the complete installable JSON definition,
including any configuration. Folio stores the reviewed package in your notebook.
Browsing the catalog never installs or changes an extension.

## Maintain the catalog

1. Place an extension definition at `extensions/<name>/module.json`. Give it a
   unique reverse-domain ID. Use a runtime supported by Folio.
2. Increase the SemVer version for any change to a published package. Keep the
   ID and data version stable when updating an existing extension.
3. Rebuild and check the catalog, then run the tests.

```sh
python3 tools/catalog.py
python3 tools/catalog.py --check
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
```

Commit the package and generated catalog together. The catalog on `main`
is the discovery endpoint. A compatible package can be installed from the
catalog without a Folio rebuild. Native Rust changes require an updated
Folio build pinned to the reviewed Git revision. Catalog entries cannot load
arbitrary binaries or scripts.

[MIT license](LICENSE)
