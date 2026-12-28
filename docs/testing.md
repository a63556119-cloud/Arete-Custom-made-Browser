# Local verification

Use the pinned Rust toolchain with rustfmt, Node.js with npm, and Python 3. The Linux browser checks use Playwright Firefox, its system dependencies and FFmpeg for a generated WebM clip.

```sh
rustup component add rustfmt
cargo fmt --all -- --check
cargo test --workspace --all-targets --locked
cargo test --manifest-path desktop/Source/Cargo.toml --locked
cargo test --locked -p arete-network --features network-debug
npm ci
npx playwright install firefox
npm test
npm run compare
```

Run the following from the source root in a trusted Linux test environment. The harness has browser-level automation access. Use only a fresh disposable directory.

```sh
set -eu
ff=$(node -p "require('playwright').firefox.executablePath()")
data=$(mktemp -d)
cargo run --locked --manifest-path desktop/Source/Cargo.toml -- "$(dirname "$ff")" "$PWD/desktop" "$data"
python3 tools/history.py "$ff" "$data"
python3 tools/history.py "$ff" "$data" --new-tab --daily --interface
node tools/history-playwright.cjs "$data"
```

