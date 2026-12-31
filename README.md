# Rummio

Rummio is a macOS app for managing cloud storage and data lakes. The desktop browser supports TOS and Amazon S3. Sample accounts use offline data.

## Development

Install [rustup](https://rustup.rs/) and the Xcode Command Line Tools.

```sh
cargo run --locked
cargo test --workspace --locked
```

## Cloud accounts

Add an account and enable the regions you use. If bucket discovery is unavailable, use **+** next to a region to enter a bucket and optional prefix. Favorites stay with their original account. Only use endpoints you trust. Access keys and session tokens are stored in macOS Keychain. Account settings are stored under `~/Library/Application Support/Rummio`.

## Preview

Run `cargo run --locked --features parquet`. Select a Parquet object, open **Preview** and choose up to three columns. Each page shows up to 100 rows. The browser build omits Arrow and Parquet by default.

Install `protoc` and use `--features lance` to also preview Lance. Select a `.lance/` folder for a versioned dataset or a `.lance` file for raw rows. Physical files include deleted rows. Dataset pages stay on the same version. The namespace adapter requires a trusted namespace client and table ID.

Use `--features iceberg` for an explicit `metadata.json` in a table root or its `metadata/` directory. The preview uses that file's snapshot and reads only files under the table root. Pages scan forward from the start, up to offset 10,000. Select both lake formats with `--features lance,iceberg`.

Select a cloud file or folder and choose **Detect format** in the inspector to check its contents, even without a matching extension. With nothing selected, this checks the current folder. Detection uses a 4 MiB read budget and never runs during listing. If Iceberg metadata is ambiguous, choose **Open metadata** and select a specific file.

## Tables

Choose **Add to Catalog…** on a Lance dataset or Iceberg metadata file. For standalone Parquet or Lance files, choose **Detect format** first. Use **+** beside **Tables** to create groups. Enter `team/training` to put a group or table named `training` under `team`. Edit an entry's path to rename or move it. Removing an entry only changes the local catalog. Lance datasets follow the latest version on reopen. Files keep their detected format and object key. Iceberg keeps the selected metadata path.

## Offline measurements

```sh
cargo test --release --locked -p rummio-storage measure_directory -- --ignored --nocapture
cargo run --release --locked -p rummio-desktop --features measure -- --measure
```

The storage test generates paginated TOS and S3 responses for 100,000 and 1,000,000 objects. It counts HTTP response body bytes and measures SDK processing without network latency. The native test draws 100,000 generated rows in pages, reports draw times and checks row lifetimes after closing the tab. Use Activity Monitor for process memory.

Each browser tab holds up to 8,192 rows. Sorting and filtering apply to the current page. **Next page** advances the listing and **Refresh** restarts it. Two background tabs can retain pages. The app does not write object contents or diagnostic logs to disk.

## Agent access

Build both binaries with `cargo build --workspace --locked`. Open a cloud folder, choose **Agent access**, then **Grant & copy config**. Keep this configuration private. Each launcher can list and inspect one folder tree over stdio. Account edits invalidate its grants. Use **Revoke** to stop access.

For previews, build both binaries with `cargo build --locked --workspace --features lance,iceberg` and select **Allow file previews and registered tables** when granting access. This includes future tables under the same folder. The entire table root must be in scope. Pass group names as an array and reuse the returned version when paging.

A grant allows two concurrent calls, 100 entries per page and one active cursor per session. Storage calls share a daily limit of 1,000 calls and 256 MiB per grant, with up to 4 MiB reserved per call. All agent processes share eight storage slots. Desktop browsing has its own limit.
