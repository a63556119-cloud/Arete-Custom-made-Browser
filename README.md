<h1 align="center">Arete</h1>
<p align="center">A Windows browser with a quiet workspace and a changing landscape.</p>
<p align="center"><a href="#build-on-windows">Build</a> · <a href="desktop/README.md">User guide</a> · <a href="VERIFICATION.md">Test results</a> · <a href="docs/testing.md">Run the tests</a></p>

![Arete Home at Afterglow Falls, with a clock and search field above a forest lake](docs/images/home.jpg)

## The workspace

Move to the left edge to reveal your tabs. Scroll over the drawer to switch pages without changing the width of the site. On Home, the right edge holds your pinned sites. The three markers below the clock move through **Afterglow Falls**, **First Light** and **Tidal Moon**.

| First Light · Pinned sites | Appearance · Settings |
| --- | --- |
| ![The right-hand drawer with saved websites](docs/images/pins.jpg) | ![Arete Settings with the Appearance controls open](docs/images/settings.png) |

Settings opens over the current page. Press **Alt + Left** to return to the article you were reading. Press it again to go back in browsing history.

## How it works

The [Rust launcher](desktop/Source) prepares a separate application directory and profile. The [window interface](desktop/Frontend) manages tabs, menus and settings. [Home](desktop/Home) draws the landscape with Canvas and handles search and pins. The installed Firefox runtime provides Gecko, JavaScript, networking and media playback.

The [experimental Rust engine](crates) is a separate project within this repository. It parses HTML and CSS, builds a layout tree and paints pages. Its tests compare local fixtures with Firefox. It does not power Arete Web.

## Build on Windows

Install desktop Firefox x64, the MSVC C++ build tools, a Windows SDK and Rust via rustup. From the repository root in PowerShell run

```powershell
.\tools\build-windows.ps1
```

The script tests the launcher, builds **Arete-Web.exe**, copies the Home assets and runs a self-test before creating a ZIP in `dist`. Extract the whole archive before launching. Keep Firefox installed.

**Preview status** · The executable is unsigned. [Windows verification](tools/windows-verification.csv) is still open. See [security](SECURITY.md) and [distribution notices](NOTICE.md).

<details>
<summary>Tidal Moon · Third landscape</summary>

![Arete Home at Tidal Moon](docs/images/moon.jpg)

</details>
