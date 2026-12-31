# Rummio

Rummio is a macOS app for managing cloud storage and data lakes. The desktop browser supports TOS, Amazon S3 and S3-compatible storage.

## Install

On Apple Silicon, install the [Homebrew Cask](https://github.com/ddupg/homebrew-ddupg) or download the [latest DMG](https://github.com/ddupg/rummio/releases/latest).

```sh
brew install --cask ddupg/ddupg/rummio
```

Releases use an ad hoc signature and are not notarized by Apple. [Gatekeeper](https://support.apple.com/en-us/102445) may block the first launch.

## Development

Install [rustup](https://rustup.rs/) and the Xcode Command Line Tools.

```sh
cargo run --locked
cargo test --workspace --locked
```

Install `protoc` and run `scripts/package-macos.sh` to build `target/compact/Rummio.app` with all preview formats and MCP. Add `--dmg` to create a compressed disk image.

## Release

Set the desktop crate version and `CFBundleShortVersionString` to the same X.Y.Z value, increment `CFBundleVersion`, and update `Cargo.lock`. Run `scripts/release-macos.sh` from a clean checkout or run **Release** manually in Actions to verify a candidate without publishing.

Push the matching `vX.Y.Z` tag on a tested commit from `main` to publish the DMG and SHA-256 file. The workflow then notifies the tap and waits for the Cask update. To retry, rerun the failed job or run **Update Rummio Cask** in the tap with the published tag.

The notification uses the `HOMEBREW_DDUPG_DISPATCH_TOKEN` Actions secret with Contents write and Actions read on `ddupg/homebrew-ddupg`.

## Cloud accounts

On first launch, choose **Add cloud account** (⌘N), select a service and enter your credentials. Rummio opens the first visible bucket when one is available. If bucket discovery is unavailable, use **+** next to a region to enter a bucket and optional prefix. Favorites stay with their original account. Only use endpoints you trust.

For **Volcengine TOS** and **Amazon S3**, search by region name or code. Enter an unlisted code and choose **Add** to enable it. Each region has its own editable **Endpoint**. **Use default** restores the suggested public address. Discovery can suggest additional regions without enabling them. The desktop app and storage client share [one bundled region catalog](crates/rummio-core/regions.json) with endpoint templates and optional per-region endpoint overrides.

For **S3-compatible** storage, enter the **Signing region** specified by your provider and the service’s HTTPS **Endpoint** (without a bucket or path). Rummio uses that region to sign requests to the supplied endpoint. Changing the region leaves the endpoint unchanged. Use a separate account for each endpoint and signing region pair. If the service does not support listing buckets, turn off **Discover buckets automatically** and add buckets manually.

Rummio stores account settings and access key IDs in plain text under `~/Library/Application Support/Rummio`. Secret keys and session tokens are encrypted with a key held in macOS Keychain. The desktop app and MCP helper each unlock the key on first use.

Open **Account settings** to check or copy an access key ID. For older accounts, the first check may require a Keychain unlock. Choose **Replace credentials** to enter a new key pair and, for temporary credentials, select **Use a session token**.

To import credentials saved by earlier builds, run `target/compact/Rummio.app/Contents/MacOS/rummio --import-keychain-accounts "Account name"`. The original Keychain entries are preserved.

## Preview

Cloud listings show files and folders without guessing formats from names. Choose **Preview** or **Add to Catalog…** to check the selected item and continue automatically. Use **Detect format** to check the format alone. With no selection, these actions check the current folder. Detection has a 4 MiB read budget.

Run `cargo run --locked --features parquet` for Parquet files. Each preview page shows up to 100 rows and three columns. The default browser build omits format detection and previews.

Install `protoc` and use `--features lance` for Lance datasets and files. Dataset pages stay on the same version. Physical files include deleted rows. The namespace adapter requires a trusted namespace client and table ID.

Use `--features iceberg` for Iceberg. If multiple metadata files are possible, choose **Open metadata** and select a specific `metadata.json` file. The preview uses that snapshot and reads only files under the table root. Pages scan forward from the start, up to offset 10,000. Use `--features lance,iceberg` for all formats.

## Tables

Use **+** beside **Tables** to create groups. Enter `team/training` to put a group or table named `training` under `team`. Edit an entry's path to rename or move it. Removing an entry only changes the local catalog. Lance datasets follow the latest version on reopen. Files keep their detected format and object key. Iceberg keeps the selected metadata path.

## Offline measurements

```sh
cargo test --release --locked -p rummio-storage measure_directory -- --ignored --nocapture
cargo run --release --locked -p rummio-desktop --features measure -- --measure
```

The storage test generates paginated TOS and S3 responses for 100,000 and 1,000,000 objects. It counts HTTP response body bytes and measures SDK processing without network latency. The native test draws 100,000 generated rows in pages, reports draw times and checks row lifetimes after closing the tab. Use Activity Monitor for process memory.

Each browser tab holds up to 8,192 rows. Sorting and filtering apply to the current page. **Next page** advances the listing and **Refresh** restarts it. Two background tabs can retain pages. The app does not write object contents or diagnostic logs to disk.

## Agent access

Open a cloud folder, choose **Agent access**, then **Grant & copy config**. Keep this configuration private. Each launcher runs `rummio --mcp` in a separate process and can list and inspect one folder tree over stdio. Account edits invalidate its grants. Use **Revoke** to stop access.

For previews, enable the desired formats at build time and select **Allow file previews and registered tables** when granting access. This includes future tables under the same folder. The entire table root must be in scope. Pass group names as an array and reuse the returned version when paging.

A grant allows two concurrent calls, 100 entries per page and one active cursor per session. Storage calls share a daily limit of 1,000 calls and 256 MiB per grant, with up to 4 MiB reserved per call. All agent processes share eight storage slots. Desktop browsing has its own limit.
