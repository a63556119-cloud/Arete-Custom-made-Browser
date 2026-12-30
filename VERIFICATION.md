# Build 11 verification

This run used the supplied Build 10 working tree. There was no Git metadata to verify the requested revision. No phase reports were present. The installed desktop runtime was represented by Playwright Firefox 153.0 for Linux x64. All browser checks used disposable profiles on local files or loopback pages.

| Check | Observed result |
| --- | --- |
| Rust workspace, all targets, locked | 223 passed, two existing live probes ignored (live_search and public_document). External test profile settings disabled optimization and debug info. |
| Launcher, locked | 15 passed, including brand substitution with unchanged notices, error placeholders and unchanged source archive. |
| Node and Playwright Home | 10 passed. Included local search routing, pin storage and simulated 125%, 150% and 200% scale. |
| Formatting and lint | Workspace and launcher rustfmt passed. Launcher Clippy passed with warnings denied. |
| Marionette | Startup and Ctrl+T journeys passed. Back and Forward restored results, article and Home, including Alt shortcuts. |
| Marionette window checks | The neutral article title included Arete. Duplicate controls were hidden or absent. All 15 sections opened. About opened about:license. Alt+F, Ctrl+H, Ctrl+B, opening a saved bookmark, empty Downloads, Ctrl+F, zoom increase and reset passed. Print command was present. |
| Local media and tabs | Reload, generated WebM playback, bookmarking, closing a tab and restoring it passed. |
| Playwright history | Passed the existing test. Both commit waits timed out. Independent pageshow receipts verified cached restoration, URL, title, visibility and usable controls within the deadline. No cache preference changed. |
| Windows package | Cross-compiled the unsigned launcher for x86_64-pc-windows-gnu. Verified all 27 ZIP entries against the build inputs. The normal Windows packaging script uses MSVC. |

During development the first download popup failed to appear. The replacement uses a recent-transfer panel with a separate manager command. An initial launcher test incorrectly compared transformed records to the fixture's original labels. The new identity test checks the transformed records and the original preservation assertions still run.

## Not verified

Windows startup, self-test, PowerShell packaging, native DPI, multiple monitors, taskbar grouping, dialog styling, private-window behavior, real file transfers, print output, site permissions, certificate failures, updates, crash recovery and handoff to the Windows default browser require the [Windows checklist](tools/windows-verification.csv). All 75 checks are NOT RUN. Live search, streaming, DRM, long sessions, other locales and other runtime versions were not tested. The [surface review](design-review/firefox-surfaces.md) records residual native UI.

[Reproduce on Linux](docs/testing.md) · [Windows setup](desktop/README.md)

SHA-256 of Arete-Web-11.zip

```text
9f7a0bec39edc9b27161e749df62701858c784d94d9dc8e3a9d164fe8dc22090
```
