# Arete Web · Windows x64 verification build

This is an unsigned candidate for owner testing. It uses the installed desktop Firefox runtime, including Gecko networking, certificate validation and media. Firefox is not bundled. Keep Firefox updated separately. Arete has no automatic updater. Changes to Firefox internal interfaces can require a new Arete build.

## Setup

1. Install current desktop Firefox x64 in its standard folder on Windows. Close other Arete sessions.
2. Extract the entire ZIP into a local folder you control. Keep Arete-Web.exe and Home together. Do not run the executable from inside the ZIP. Moving Home may reset local pins and scene selection.
3. Start Arete-Web.exe. On first launch it prepares a frontend and a dedicated profile under LocalAppData in AreteDesktop. The launcher manages Profile/user.js at each launch. Keep your regular Firefox profile separate. Only one Arete Web session should own this profile at once.
4. To check installation without browsing, open PowerShell in this folder and run the command below. Exit code 0 means the launcher found a runtime and assembled and checked its frontend in a temporary directory. It does not prove browsing or media playback.

```powershell
(Start-Process -FilePath .\Arete-Web.exe -ArgumentList '--self-test' -PassThru -Wait).ExitCode
```

**SmartScreen.** The executable has no publisher signature or established reputation. Windows may display an unknown-publisher or protection warning. Stop at an unexpected warning. Verify the source and the separately supplied SHA-256 digest with Get-FileHash. A matching hash checks file identity only. Keep SmartScreen and antivirus enabled. If Windows blocks launch, record the warning and request a signed build or use your organization's approved software review process. Do not bypass the warning.

## Controls

- Ctrl+L focuses the address bar. On scenic Home, choose a provider, type a search or enter a web address. Select the bottom markers to switch scenes. Reveal the upper-right panel to add, edit or remove pins.
- Ctrl+T opens Home. Ctrl+W closes a tab. Ctrl+Shift+T restores it. Firefox can replace a lone empty tab during restore. Alt+Left and Alt+Right move through history. Ctrl+R reloads. Ctrl+D bookmarks. Home pins and Firefox bookmarks are separate.
- Hover at the left edge for vertical tabs. The wheel over the tab rail selects tabs. Use the gear for Arete Settings. Alt+F opens the menu. Ctrl+H opens recent history and Ctrl+B opens recent bookmarks. Menu > About > Open license notices shows the runtime licenses. Return or Alt+Left dismisses the panel without navigating away. Advanced options may open Firefox runtime pages.
- On supported HTTPS Google and Reddit domains in normal windows, use **Open externally** in the address bar. The button is present even without a block. If a challenge appears, Arete leaves it intact. Confirm to send only the public site homepage to the Windows default browser. Your current query, path, cookies and credentials are not transferred. Your other browser may use its own signed-in session. Private windows do not offer this action.

## Known limits and reporting

Local navigation, tab restore, bookmarks and a generated WebM clip were checked using Linux Firefox 153.0. Windows, public sites, online playback, DRM, codecs and the default-browser handoff need owner verification. No site access is guaranteed. Do not proceed past certificate warnings. If a runtime update fails, finish updating Firefox, close Arete, and repeat the self-test. Do not delete your profile. The separate custom Arete.exe engine is experimental and excluded from this package.

Report the checklist step, Windows build, Firefox version, display scale, expected and actual behavior, and sanitized error text. Use only a public origin or a local page label. Omit usernames, paths, queries, tokens, cookies, credentials, screenshots with personal information and raw logs. For media issues, record the Firefox media error code and whether an ordinary local video works. The native network-debug log cannot diagnose Firefox playback.

## Notices

The desktop runtime is installed separately. Its license texts remain available at about:license. The Home/fonts directory contains the Inter and Bodoni Moda license notices. Arete has no general project license. See the source distribution for NOTICE.md and SECURITY.md.
