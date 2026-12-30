# Rummio

Rummio is a macOS app for managing cloud storage and data lakes. The desktop browser supports TOS and Amazon S3. Sample accounts use offline data.

## Development

Install [rustup](https://rustup.rs/) and the Xcode Command Line Tools.

```sh
cargo run --locked
cargo test --locked
```

## Cloud accounts

Add an account and enable the regions you use. If bucket discovery is unavailable, use **+** next to a region to enter a bucket and optional prefix. Favorites stay with their original account. Only use endpoints you trust. Access keys and session tokens are stored in macOS Keychain. Account settings are stored under `~/Library/Application Support/Rummio`.
