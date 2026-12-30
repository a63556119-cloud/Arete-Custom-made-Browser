# Arete

Arete is a Windows desktop browser built on Mozilla’s Gecko engine, the rendering and networking engine used in Firefox. The Arete interface puts open tabs on the left, pinned sites on Home and recent browsing activity in the application menu.

<p align="center">
  <img src="docs/images/pins.jpg" alt="Arete Home with pinned sites" width="49%" />
  <img src="docs/images/settings.png" alt="Arete Settings" width="49%" />
</p>

## Status

**Early release. Windows verification is in progress.** Use `Arete-Web.exe` for browsing. Some sites and media may fail. The separate `Arete.exe` runs an experimental Rust engine for local research. It is not the recommended app.

## Why Gecko

Modern sites depend on a full implementation of web standards. Building layout, scripting, networking and media support from scratch takes years. Using Gecko lets Arete focus on its launcher, interface, tabs and Home page.

Mozilla ships [security updates](https://www.mozilla.org/en-US/security/known-vulnerabilities/firefox/) through the installed runtime. Keep that installation updated. At launch, Arete checks the build ID and engine version. When either changes, Arete prepares a new local copy of the interface for that runtime. Arete has no automatic updater of its own.

Pages should generally behave as they do in the same Firefox runtime. Site access rules, codecs, profile settings and runtime changes can affect the result. An engine update can also require a new Arete build.

## Features

- **Home** has three landscapes. Select one with the markers below the search field.
- **Search** accepts a web address or a query for Google, Bing, YouTube or Reddit.
- **Pins** store up to 32 named links on Home, separately from bookmarks.
- **Vertical tabs** open over the page. Scroll the wheel inside the drawer to change tabs.
- **History and Bookmarks** show recent web pages. Select an entry to open it in another tab.
- **Downloads** shows a snapshot of recent transfers. Use **Manage all downloads** for file controls.
- **Settings** lets you adjust toolbar density, tab text size, contrast and drawer motion without leaving the article.
- **Navigation** includes Back, Forward, closed-tab recovery, Find and page zoom.

## How to use

1. Select a provider on Home. Enter a query and press **Enter**.
2. Open a result in the same tab. Press **Alt+Left** to return to the results and again to return Home. Press **Alt+Right** to move forward.
3. Press **Ctrl+T** for a new Home tab in a regular window. Move to the upper-left edge to switch tabs.
4. On Home, move to the upper-right edge. Choose **Add site**, enter a name and web address, then select **Save**. Use the dots beside a pin to edit or remove it.
5. Open the three-dot menu for recent activity. In Settings, choose **Return to previous tab** or press **Alt+Left** to dismiss the panel.

| Shortcut | Action |
| --- | --- |
| Ctrl+T | Open a tab |
| Ctrl+W / Ctrl+Shift+T | Close / reopen a tab |
| Alt+Left / Alt+Right | Go back / forward with panels closed |
| Alt+F | Open the Arete menu |
| Ctrl+H / Ctrl+B | Show recent history / bookmarks |
| Ctrl+D | Bookmark the current page |
| Ctrl+F | Find text on the page |
| Escape | Dismiss the tab drawer or settings panel |

## Installation

Target platform: Windows 10 or 11 x64. Install the current 64-bit desktop version of [Firefox](https://www.mozilla.org/firefox/) as the engine runtime. Leave it installed. The test runtime was **Firefox 153.0 on Linux x64**. No Windows runtime version has passed the full checklist yet.

1. Download the Windows release ZIP supplied with the build. A source archive requires the build step below.
2. Close Arete and extract the entire archive into a local folder you control.
3. Keep `Home` beside `Arete-Web.exe`. Use the files from the same build.
4. Run `Arete-Web.exe` from the extracted folder. The first launch prepares a dedicated profile.

The [launcher](desktop/Source/src/main.rs) searches absolute paths from `ProgramW6432`, `ProgramFiles`, then `LOCALAPPDATA`. Within each root it checks `Mozilla Firefox` first, then `Programs\Mozilla Firefox`. It selects the first folder containing both `firefox.exe` and `browser\omni.ja`. Metadata checks follow. A custom install outside these paths may go undetected.

**SmartScreen.** This executable is unsigned. Windows may warn that the publisher is unknown or the file has little [download reputation](https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation). Stop if Windows blocks it. Keep protection enabled. Verify the source and compare the ZIP against a trusted checksum. A matching checksum alone cannot establish who published it.

### Troubleshooting

Run this in PowerShell from the extracted folder while Arete is closed.

```powershell
(Start-Process -FilePath .\Arete-Web.exe -ArgumentList '--self-test' -Wait -PassThru).ExitCode
```

Exit code 0 means the launcher prepared and checked a temporary application directory. Browsing and media require separate checks. If the profile is locked, close the other Arete session. If an update is incomplete, finish the runtime update and retry. Keep your profile when replacing the app. Moving Home can affect locally saved pins and scene choices.

## Security and privacy

The launcher stores its generated application and profile under `%LOCALAPPDATA%\AreteDesktop`. It manages `Profile\user.js` on launch. Home sends submitted searches to the selected provider. It rejects some common credential patterns. Keep secrets out of both search and address fields.

Gecko handles site permissions, cookies and certificate validation. Keep certificate warnings intact. The frontend runs with browser privileges. Only use a build you trust. See [Security](SECURITY.md) for the trust boundaries and private reporting process.

## Build from source

Use Windows x64 with the installed runtime, PowerShell, the [pinned Rust toolchain](rust-toolchain.toml), the x64 MSVC target, Visual Studio C++ build tools and a Windows SDK. From the repository root run

```powershell
.\tools\build-windows.ps1
```

The [script](tools/build-windows.ps1) tests the launcher, compiles it, copies the reviewed Home assets and runs the launcher self-test. On success it writes `Arete-Web-Windows-x64.zip` under a timestamped folder in `dist`.

## Testing and limitations

Linux checks used temporary profiles, local documents and a generated WebM clip. See the [results](VERIFICATION.md), [test commands](docs/testing.md) and [Windows checklist](tools/windows-verification.csv). Live sites, online video, Windows display scaling and printing still need verification.

The full library organizer, advanced preferences, security dialogs and some internal pages use runtime controls. The [surface review](design-review/firefox-surfaces.md) lists known exceptions.

For a bug report, include the build, runtime version, Windows version, display scale, steps, expected result and actual result. Remove personal data, local paths and query strings.

## License and notices

This repository has no project-wide LICENSE file. The Rust workspace declares `UNLICENSED`. See [NOTICE.md](NOTICE.md) for third-party materials. Open **Menu → About → Open license notices** for the runtime’s license texts. The [Inter](desktop/Home/fonts/Inter-OFL.txt) and [Bodoni Moda](desktop/Home/fonts/Bodoni-OFL.txt) notices accompany the fonts.
