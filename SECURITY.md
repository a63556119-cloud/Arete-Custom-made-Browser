# Security and privacy

Both builds are experimental. There is no signed production release or independent security audit.

## Trust boundary

- Use Engine Lab with local fixtures. Its script bridge and renderer share the application process. Resource limits do not provide process isolation. Avoid sensitive accounts and untrusted downloads.
- Desktop executes local frontend code with browser privileges. Only build from source you trust. Keep the generated application directory, executable and profile under your own account's control. Do not copy profile folders or generated archives into a repository.
- Home sends submitted search terms to the selected provider. The default is Google. Addresses and pinned links navigate directly. The native Rust engine uses separate search and network code. Treat test traces, local storage, history, URLs and logs as potentially private.
- The optional Firefox tests open local fixtures. Two ignored Rust diagnostics require external network access and are left out of normal runs.

## Reporting

For a suspected vulnerability, use GitHub private vulnerability reporting if enabled. Otherwise open an issue asking for a private contact channel without technical details. Never include real credentials, session cookies, profiles or personal browsing history.

## Desktop safeguards

Home loads scripts, styles, fonts and images locally. Its content policy blocks form posts, frames, workers and script connections. Submitting a valid search still navigates to the selected service. Home rejects common credential patterns and local paths before routing a search. This is a limited heuristic. Never paste a secret into a browser search field. The Firefox address bar operates separately.

The launcher checks selected Home code and cached frontend resources against the build. It replaces managed preferences using a temporary file and rejects redirected entries at sensitive paths. These checks catch stale or mismatched packages. They cannot authenticate the publisher or protect a compromised account.

The Windows packaging script copies a fixed set of assets and compares their hashes after copying. Review those assets and inspect staged changes before publishing. Keep keys, local profiles and diagnostics outside the repository. Ignore rules do not remove previously tracked files.
