# Arete

**A Windows browser for people who work across many tabs.** Switch pages with the scroll wheel, search four services from one field, and change settings without losing your place in an article.

[Get started](#get-started) · [Everyday controls](#everyday-controls) · [Security](#security-and-privacy) · [Test results](#testing) · [Build from source](#build-from-source)

## Why Arete?

When you compare documentation, tutorials and search results, you need quick access to your tabs and enough room to read. Arete puts **open tabs on the left** and **saved shortcuts on the right of Home**. Both drawers slide out of the way when you leave them. Opening the tab drawer keeps the page at the same width, so code samples and paragraphs stay in place.

Settings follows the same principle. Open a search result, change the toolbar size, then press **Alt + Left**. You’re back at the article. Press it again and you’re back at the search results.

| Home · Pinned sites | Settings · Reading preferences |
| --- | --- |
| ![Home with the pinned sites drawer open on the right](docs/images/pins.jpg) | ![Arete Settings showing toolbar density, tab text size and contrast controls](docs/images/settings.png) |

## Get started

Arete Web is an **unsigned Windows x64 preview**. It uses the installed desktop version of Firefox for web rendering, JavaScript, secure connections and media playback.

1. Install Firefox x64 in its standard Windows location. Keep it installed and up to date.
2. If you have a packaged build, extract the entire ZIP to a folder you control. If you downloaded the source code from GitHub, [build it first](#build-from-source).
3. Open **Arete-Web.exe** with the **Home** folder beside it. The launcher creates a dedicated Arete profile on first use.

### Try it in a minute

1. On Home, choose **YouTube** beside the search field, enter a topic and press **Enter**. You can also choose Google, Bing or Reddit, or paste a web address to visit it directly.
2. Press **Ctrl + T**, type `developer.mozilla.org` and press **Enter**.
3. Move the pointer to the upper-left edge. Scroll over the drawer to switch between the two tabs. Move away to return to the full page.
4. Press **Ctrl + D** to bookmark a useful page. For a site you visit every day, open a new tab, reveal the upper-right drawer and choose **Add site**. Home supports up to 32 editable shortcuts.

## Everyday controls

| Task | How to do it |
| --- | --- |
| Open, close or recover a tab | **Ctrl + T** · **Ctrl + W** · **Ctrl + Shift + T** |
| Jump to the address bar | **Ctrl + L** |
| Move through page history | **Alt + Left** or **Alt + Right** |
| Find text or print the page | **Ctrl + F** or **Ctrl + P** |
| Review saved pages and recent visits | Open **⋮ → Bookmarks** or **⋮ → History** |
| Check downloads | **Ctrl + J** |
| Adjust zoom or enter fullscreen | Open **⋮** and use the zoom controls |
| Reduce drawer motion or enlarge tab titles | Open **Settings → Accessibility** |
| Start a private session | Choose **⋮ → Private** |

## Security and privacy

- **Separate browsing data.** Arete keeps its profile under `%LOCALAPPDATA%\AreteDesktop`. It does not reuse your regular Firefox profile. Private windows still allow you to save bookmarks.
- **Search and external links.** Home sends searches to the provider you select. On supported Google and Reddit pages, **Open externally** asks before sending the public homepage to your default browser. It leaves out the current path, query and session data.
- **Runtime trust.** Firefox handles certificate validation. The Arete frontend runs with browser privileges, so use a trusted build and keep Windows protections enabled. Arete has no automatic updater or independent security audit.

See the [Windows guide](desktop/README.md) for SmartScreen and startup troubleshooting. Follow the [security policy](SECURITY.md) to report a vulnerability privately.

## Build from source

Install Git, desktop Firefox x64, Rust via rustup, the MSVC C++ build tools and a Windows SDK. Run these commands in PowerShell.

```powershell
git clone https://github.com/a63556119-cloud/Arete-Custom-made-Browser.git
cd Arete-Custom-made-Browser
.\tools\build-windows.ps1
```

The script tests the Rust launcher, builds the executable, copies the Home assets and runs a self-test. Extract the ZIP created under `dist` and launch **Arete-Web.exe**. The self-test checks installation and startup preparation. Use the [Windows checklist](tools/windows-verification.csv) to verify browsing.

## How it works

**Arete Web** pairs a [Rust launcher](desktop/Source/src/main.rs) with a [custom browser window](desktop/Frontend/arete.js). The launcher checks the installed runtime, prepares a versioned application directory and locks the profile against concurrent launches. The window handles tabs, menus and keyboard commands. Gecko renders websites.

**Arete Engine** is a separate [experimental Rust workspace](crates) for studying how a browser turns HTML and CSS into pixels. It builds a DOM, computes styles, lays out text and boxes, and paints the result through `wgpu`. Its JavaScript support is partial. Use it with trusted local fixtures. It does not power Arete Web.

## Testing

The latest recorded run used Linux x64, Firefox 153.0 and disposable profiles. The browser tests followed a search from Home to a local result and back, restored closed tabs, checked bookmarks, opened all 15 Settings sections and played a generated WebM clip.

| Check | Recorded result |
| --- | --- |
| Rust workspace | 221 passed, 2 live-network probes ignored |
| Desktop launcher | 10 passed |
| Home and search routing | 8 passed, including simulated 125%, 150% and 200% scaling |
| Experimental engine layout | 132 of 132 box measurements matched Firefox within 0.02 CSS pixels across 11 widths on one fixture |

[Read the verification report](VERIFICATION.md) · [Run the tests locally](docs/testing.md)

## What’s next

- **Windows compatibility.** Verify display scaling, video seeking, fullscreen playback and audio across Firefox versions on Windows hardware.
- **Long sessions.** Complete the 50-tab workload and measure memory use, CPU load and tab-switch latency.
- **Small screens.** Make all Settings categories easier to reach when the window is narrow.

## Report a bug

[Open an issue](https://github.com/a63556119-cloud/Arete-Custom-made-Browser/issues/new) with your Windows build, Firefox version, display scale, steps to reproduce, expected result and actual result. Remove private URLs, account details and session data before sharing screenshots or logs.

See [project notices](NOTICE.md) for licensing and third-party assets.
