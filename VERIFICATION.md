# Arete Web · Verification

**28 December 2026** · desktop-09 · Linux x64 · Firefox 153.0 via Playwright 1.62.1 · Rust 1.100.1

This run used disposable browser profiles, local files and loopback pages. No live search provider or streaming service was tested. The Windows executable was checked as a file, not run on Linux.

## Evidence

| Check | Result |
| --- | --- |
| Release integrity | All 26 files in Arete-Web-Original.zip matched the working build and Home assets byte for byte. The packaged executable contained the current window JS, CSS and preferences. |
| Rust workspace | 221 passed, 0 failed. Two existing live probes were ignored by the suite. The completed run used external test profile overrides for zero optimization and debug info. |
| Native network diagnostics | 22 passed with the optional network-debug feature. This run overlaps the workspace tests. |
| Desktop launcher | 10 passed, 0 failed. Workspace and launcher format checks passed. |
| Home and routing | 8 passed, including pin persistence, wallpaper selection, simulated scaling and an intercepted search submission. |
| History | Startup and Ctrl+T journeys restored Home, results and article in both directions. Alt+Left and Alt+Right passed. |
| Window interface | Menu, all 15 Settings headings and content panels, three reversible appearance switches, Return, Alt+Left, drawer tab count and Escape passed. The article stayed selected. Individual runtime settings were not exhaustively exercised. |
| Local media and tabs | Reload, generated WebM playback, bookmark persistence, close and reopen passed. |
| Experimental layout | 132 rectangles matched Firefox within 0.02 CSS pixels. One 12-box fixture at 11 widths from 360 to 1920 pixels. |

The two ignored native probes were `live_search` and `public_document`. The Playwright history harness still reports a commit timeout during cached restores. It verified the restored page separately through persisted page-show events and content checks. The independent Marionette journeys passed.

The scenic tests used simulated scales of 125%, 150% and 200% and included 640 × 360 and 360 × 280 content viewports. A separate menu check used 1366 × 768, 1024 × 768, 800 × 600 and 640 × 420 windows. A requested 420 × 360 window measured 638 × 360. The zoom controls matched 110%, 100%, 90% and reset to 100%.

## What to address next

1. **Windows and live sites.** Run the [owner checklist](tools/windows-verification.csv) on Windows x64. Verify display scaling, monitor changes, private windows, second launches, missing Firefox, external handoff, search, reading, YouTube seeking, sound and fullscreen. Local decoding cannot establish live playback or DRM support.
2. **Narrow windows.** The Settings category strip measured 2,247 pixels wide in 610 pixels at 640 × 420. It scrolls horizontally. A compact category picker would make offscreen sections easier to discover.
3. **Long sessions.** The 50-tab experiment did not complete. Repeat it with memory, CPU, frame time and tab-switch latency measurements on a laptop before claiming a performance target.
4. **Runtime updates.** The interface depends on Firefox internals. Test multiple installed versions, keep a known-good compatibility matrix and verify that profile data survives updates. Some advanced controls still open runtime pages.
5. **Distribution.** The executable is unsigned. Review third-party assets and notices before distributing binaries. There is no automatic updater or independent security audit.
6. **Experimental engine.** Expand the fixture suite before drawing conclusions about general CSS compatibility. The native engine is intended for local research.

[Reproduce the tests](docs/testing.md) · [Windows setup](desktop/README.md)

Archive checked · SHA-256 of Arete-Web-Original.zip

```text
d3befa11364c073e0e16d4a33e00082514127a8fdacab86e08b726a084376a26
```
