# Rummio

Rummio is a macOS app for managing cloud storage and data lakes. The desktop browser supports TOS and Amazon S3. Sample accounts use offline data.

## Development

Install [rustup](https://rustup.rs/) and the Xcode Command Line Tools.

```sh
cargo run --locked
cargo test --locked
```

## Cloud accounts

Add an account, select regions and use **+** next to a region to open a bucket by name and optional prefix. Only use endpoints you trust. Access keys and session tokens are stored in macOS Keychain. Account settings are stored under `~/Library/Application Support/Rummio`.
