# Arete Web surface review

Build 11. The table maps each check to [the Windows sheet](../tools/windows-verification.csv). Evidence comes from the [launcher](../desktop/Source/src/main.rs), the [window script](../desktop/Frontend/arete.js), [stylesheet](../desktop/Frontend/arete.css), [preferences](../desktop/Frontend/prefs.js) and the assembled Linux 153.0 browser archive. Runtime identifiers are version-specific. The last column defines the Windows acceptance check. It does not record a pass.

| ID | Surface | Evidence and treatment | Expected on Windows |
| --- | --- | --- | --- |
| 47 | Window title | main.rs prepare writes Name and Vendor. package rewrites brand.ftl and brand.properties. | Caption includes Arete and the page title without a stock product suffix. |
| 48 | Taskbar icon | installWindow assigns group and icon from the launcher. build.rs embeds arete.ico. | Arete icon on both. Private status remains visible and groups stay separate. |
| 49 | Toolbar | installWindow and arete.css style native back, forward, reload and the address field. | Arete navigation works. Menu remains usable when the wordmark and gear collapse. |
| 50 | Application menu | installPanels and #PanelUI-button keep the native button available for badges and open panels. | Both open Arete menu with New tab, Private, zoom, Settings and About. |
| 51 | Menu bar | browser-menubar.js sends menu_preferences and aboutName commands. Arete captures these trusted events. | Arete sections open. Close each without losing the current page. |
| 52 | Tab strip | installRail and #browser[arete-dock] #vertical-tabs replace duplicate tab controls only after installation. | One tab list, working selection and close controls. No competing horizontal strip. |
| 53 | View and groups | #firefox-view-button, #menu_openFirefoxView, #alltabs-button and #appMenu-tab-groups-button in arete.css. | No stock View or duplicate group launcher in ordinary browsing. |
| 54 | Sidebar | prefs.js sets vertical tabs and sidebar hover. CSS hides the unused launcher outside explicit panels. | Only the Arete drawer expands. Content width stays constant. |
| 55 | Context menus | #contentAreaContextMenu, #toolbar-context-menu and #tabContextMenu retain native commands. CSS removes send-to-device entries. | No send-to-device promotion. Link opening and copying remain available. |
| 56 | History | recent in arete.js reads the last 40 Places results and filters to web addresses. | Recent Arete panel lists the article and opens it in a new tab. |
| 57 | Bookmarks | recent uses PlacesUtils.bookmarks.getRecent. The full organizer remains explicit. | Arete list opens the bookmark in another tab. Manage all opens the organizer. |
| 58 | Library window | Manage all invokes Browser:ShowAllHistory or Browser:ShowAllBookmarks. Native Places organizer retained. | Organizer remains usable. No unexpected organizer window on normal panel opening. |
| 59 | Downloads | recent uses Downloads.PUBLIC or PRIVATE. Tools:Downloads retains original file safety controls. | Snapshot shows the filename and state. Full manager opens. Private view excludes normal downloads. |
| 60 | Sync and accounts | #fxa-toolbar-menu-button, #appMenu-fxa-status2, #sync-setup and related promotion controls hidden. No change to account services. | No sign-in promotion in Arete controls. Security or reauthentication alerts remain accessible. |
| 61 | Default browser | prefs.js sets browser.shell.checkDefaultBrowser false. Settings section 6 explains the launcher. | No default-browser prompt. Windows association stays unchanged. |
| 62 | First run | prefs.js disables aboutwelcome and sets homepage_override.mstone to ignore. prepare writes startup homepage. | Arete Home opens without a welcome tour or promotional tab. |
| 63 | New tab | start assigns AboutNewTab.newTabURL in normal windows. Home/index.html supplies the title. | Arete Home opens with search, scene markers and pins. |
| 64 | Private window | Tools:PrivateBrowsing delegates private mode. artwork replaces shared private About art. Recent history is separate. | Private status is clear, no ordinary history list and no external handoff. |
| 65 | Settings | show and page in arete.js provide 15 sections, including Default browser and About. | Arete Settings closes on the original article. Its history position stays unchanged. |
| 66 | Advanced preferences | advanced invokes openPreferences only from labeled runtime links. about:preferences retains its native editor. | Runtime controls are accessible. Record any remaining stock copy or artwork. |
| 67 | About | page section 14 reads platformVersion. artwork replaces named branding icons, logos and wordmarks in the application copy. | Arete and Mozilla Gecko version shown. The license page opens in its own tab with notices intact. |
| 68 | Other internal pages | about:logins, about:support, Tools:Addons and View:AboutProcesses use the original tools. | Tools load and close without changing the previous tab. Record residual branding. |
| 69 | Update and restart | prepare keys the application directory by BuildID and Milestone. Badge exceptions in arete.css preserve notifications. | Prompts remain actionable. Updated runtime starts or reports incompatibility. Profile survives. |
| 70 | Crash and recovery | package copies unrelated entries. No crash preference or reporter change. | Recovery choices remain accessible. Record residual branding without submitting personal data. |
| 71 | Network errors | package changes product references in browser appstrings.properties and preserves placeholders. | An understandable connection error appears. No stock product identity in the rewritten text. |
| 72 | Certificate and permission dialogs | Network and permission UI stay native. package leaves policy, certificate logic and warning controls in place. | Certificate failure remains blocked. Permission prompts identify the real origin and offer denial. |
| 73 | Launcher and distribution | find_runtime, prepare, run and MessageBoxW use neutral messages. The ZIP has no installer. | Errors name Arete or the engine and explain recovery without stock branding. |
| 74 | Find, print and zoom | cmd_find, cmd_print and cmd_fullZoom commands are bound by installPanels. | Find opens, preview can be canceled, zoom returns to 100% and the page remains selected. |
| 75 | Visible strings | Desktop source and assembled en-US localization review. See the exceptions below. | No Firefox name or logo as the Arete product identity. Record exact control and locale for leaks. |

## Boundaries and remaining strings

The launcher transforms a local copy of browser/omni.ja. It adds the existing window script and stylesheet to browser.xhtml, substitutes five product terms in brand.ftl, changes product keys in brand.properties and selects only named branding artwork. The appstrings.properties substitutions preserve the surrounding error and its parameters. The installed program, its main runtime archive and application updater are separate. No blanket replacement runs on URLs, legal texts or arbitrary web content.

A scan of English localization resources in the assembled application found literal Firefox references in default-bookmarks.ftl, preferences.ftl (mobile Sync and extension tooltip), migrationWizard.ftl, appExtensionFields.ftl, policies-descriptions.ftl and developer resources (aboutdebugging, application, jsonview, memory and responsive). Some describe another application, an extension or an external destination. Existing user bookmarks are left intact. These strings can appear outside the main Arete controls. Their presence in resources does not prove that a screen was displayed.

Native permission panels, print preview, private browsing, the full organizer, extension and password managers, advanced settings, manually entered about: pages, startup recovery, update and crash dialogs can still show runtime UI. Some dialogs originate outside the assembled application. Hidden promotions do not disable Sync, remove an existing account or suppress warnings. Customization mode and a failed shell installation can expose native controls. The OS can identify the underlying executable by name. No installer ships here.

Linux Marionette checked the neutral article title, duplicate controls, Alt+F, recent lists, opening a bookmark, the empty Downloads panel, Settings, About, license navigation, find and zoom. Windows composition, taskbar, native dialogs, printing, full transfer handling, other versions and other locales remain unverified.
