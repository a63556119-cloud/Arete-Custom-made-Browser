// Runs only in the browser window. Site content has no access to this scope.
(() => {
  // Offer the public homepage throughout a supported site. No page sniffing,
  // challenge replay, forwarding of paths or automatic external navigation.
  function defaultSite(uri) {
    if (!uri || uri.scheme !== "https" || uri.userPass || uri.port !== -1)
      return null;
    for (const [domain, flag, label] of [
      ["google.com", "--default-google", "Google"],
      ["google.co.in", "--default-google-in", "Google India"],
      ["reddit.com", "--default-reddit", "Reddit"],
    ]) {
      if (uri.asciiHost === domain || uri.asciiHost.endsWith("." + domain))
        return { flag, label };
    }
    return null;
  }

  function installOffer(home) {
    if (Services.appinfo.OS !== "WINNT" || PrivateBrowsingUtils.isWindowPrivate(window))
      return;
    const parent = document.getElementById("page-action-buttons") ||
      document.getElementById("pageActionButtons");
    if (!parent || !home.startsWith("file:///"))
      throw new Error("Missing page actions");
    const button = document.createXULElement("toolbarbutton");
    button.id = "arete-default-browser";
    button.setAttribute("label", "Open externally");
    button.setAttribute("tooltiptext", "Open the site homepage in your Windows default browser");
    button.hidden = true;
    parent.prepend(button);
    const update = () => {
      button.hidden = !defaultSite(gBrowser.selectedBrowser.currentURI);
    };
    const progress = { onLocationChange: update };
    gBrowser.addProgressListener(progress);
    gBrowser.tabContainer.addEventListener("TabSelect", update);
    window.addEventListener("unload", () => {
      gBrowser.removeProgressListener(progress);
      gBrowser.tabContainer.removeEventListener("TabSelect", update);
    }, { once: true });
    button.addEventListener("command", event => {
      if (!event.isTrusted || PrivateBrowsingUtils.isWindowPrivate(window)) return;
      const source = gBrowser.selectedBrowser;
      const site = defaultSite(source.currentURI);
      if (!site || !Services.prompt.confirm(window, "Open externally",
        "Open the " + site.label + " homepage in your Windows default browser? Only the homepage will be sent. Your default browser may use its own signed-in session.")) return;
      // Confirmation can run a nested event loop. Check the active tab again.
      if (source !== gBrowser.selectedBrowser || PrivateBrowsingUtils.isWindowPrivate(window) ||
          defaultSite(source.currentURI)?.flag !== site.flag) return;
      try {
        const file = Services.io.newURI(home).QueryInterface(Ci.nsIFileURL).file.parent.parent;
        file.append("Arete-Web.exe");
        const helper = Cc["@mozilla.org/process/util;1"].createInstance(Ci.nsIProcess);
        helper.init(file);
        helper.runAsync([site.flag], 1);
      } catch {
        Services.prompt.alert(window, "Arete Web", "Unable to start Arete-Web.exe. Keep the launcher next to the Home folder.");
      }
    });
    update();
  }

  function installWindow(home) {
    const nav = document.getElementById("nav-bar");
    const target = document.getElementById("nav-bar-customization-target");
    const menu = document.getElementById("PanelUI-button");
    if (!nav || !target || !menu || target.parentNode !== nav || menu.parentNode !== nav) return;

    if (Services.appinfo.OS === "WINNT") {
      // Preserve separate taskbar groups for private sessions.
      try {
        Cc["@mozilla.org/windows-taskbar;1"].getService(Ci.nsIWinTaskbar)
          .setGroupIdForWindow(window, PrivateBrowsingUtils.isWindowPrivate(window) ? "Arete.Web.Private" : "Arete.Web.Desktop");
      } catch { console.warn("Arete window grouping unavailable"); }
      try {
        const launcher = Services.io.newURI(home).QueryInterface(Ci.nsIFileURL).file.parent.parent;
        launcher.append("Arete-Web.exe");
        Cc["@mozilla.org/windows-ui-utils;1"].getService(Ci.nsIWindowsUIUtils)
          .setWindowIconFromExe(window, launcher.path, 0);
      } catch { console.warn("Arete window icon unavailable"); }
    }
    const button = (id, title, before, action) => {
      const b = document.createXULElement("toolbarbutton");
      b.id = id;
      b.setAttribute("tooltiptext", title);
      b.setAttribute("aria-label", title);
      b.setAttribute("class", "toolbarbutton-1 chromeclass-toolbar-additional");
      b.addEventListener("command", action);
      nav.insertBefore(b, before);
      return b;
    };
    const brand = button("arete-brand", "Arete · New tab (Ctrl+T)", target,
      () => document.getElementById("cmd_newNavigatorTab").doCommand());
    brand.setAttribute("label", "Arete");
    const forward = document.getElementById("forward-button");
    if (forward?.parentNode === target && !target.querySelector("#stop-reload-button")) {
      const reload = document.createXULElement("toolbarbutton");
      reload.id = "arete-reload";
      reload.className = "toolbarbutton-1";
      reload.setAttribute("tooltiptext", "Reload (Ctrl+R)");
      reload.setAttribute("aria-label", "Reload");
      reload.setAttribute("command", "Browser:ReloadOrDuplicate");
      forward.after(reload);
    }
    installPanels(button,menu);
  }

  // Privileged window UI only. No content listeners, injected pages or web preferences.
  function installPanels(button, menu) {
    const browser = document.getElementById("browser");
    const html = (parent, tag, cls, text) => {
      const el = document.createElementNS("http://www.w3.org/1999/xhtml", tag);
      el.className = cls;
      if (text) el.textContent = text;
      parent.appendChild(el);
      return el;
    };
    const paths = {
      profile:"M16 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0ZM4 21a8 7 0 0 1 16 0",
      key:"M12 10a5 5 0 1 1-5-5 5 5 0 0 1 5 5Zm0 0h10v4m-4-4v3",
      shield:"M12 2 3.5 5v6c0 5 4 9 8.5 11 4.5-2 8.5-6 8.5-11V5Z M8 12l3 3 5-6",
      speed:"M3 18a10 10 0 1 1 18 0H3Zm9-4 5-6",
      look:"M12 2a10 10 0 1 0 10 10A10 10 0 0 0 12 2Zm0 0v20M15 7v10m3-8v6",
      search:"M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0Zm-2 5 6 6",
      window:"M3 4h18v16H3zM3 9h18",
      start:"M12 2v10M6 5a9 9 0 1 0 12 0",
      language:"M2 5h12M8 2v3M4 8l7 8M12 5Q11 14 2 17M12 21l5-13 5 13m-8-4h6",
      downloads:"M12 2v13m-5-5 5 5 5-5M3 16v5h18v-5",
      access:"M14 4a2 2 0 1 1-4 0 2 2 0 0 1 4 0ZM3 8l9 2 9-2m-9 2v4l-5 8m5-8 5 8",
      system:"M2 4h20v13H2zM12 17v4m-5 0h10",
      reset:"M3 4v6h6M3 10a9 9 0 1 1 2 8",
      extensions:"M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM17.5 14v7M14 17.5h7",
      about:"M2 21 12 3l10 18M6 15h12M3 21h4m10 0h5",
      add:"M4 12h16M12 4v16", private:"M2 10l10-6 10 6v4q-2 8-10 2-8 6-10-2Zm4 2 3 1m6 0 3-1",
      history:"M3 4v6h6M3 10a9 9 0 1 1 2 8m7-11v6l4 2",
      star:"M12 2l3 6.4 7 .9-5.1 5 1.3 7L12 18l-6.2 3.3 1.3-7-5.1-5 7-.9Z",
      print:"M6 9V3h12v6M6 17H2V9h20v8h-4M6 14h12v7H6Z",
      full:"M3 9V3h6m6 0h6v6M3 15v6h6m6 0h6v-6",
      back:"M20 12H4m7-7-7 7 7 7", next:"m9 6 6 6-6 6",
      settings:"M3 6h5m4 0h9M3 18h9m4 0h5M8 4h4v4H8zm4 12h4v4h-4z"
    };
    function icon(el, name) {
      const ns = "http://www.w3.org/2000/svg";
      const svg = document.createElementNS(ns,"svg");
      svg.setAttribute("viewBox","0 0 24 24");
      svg.setAttribute("aria-hidden","true");
      const path = document.createElementNS(ns,"path");
      path.setAttribute("d", paths[name]);
      svg.appendChild(path);
      el.appendChild(svg);
    }
    const overlay = html(browser,"div","ar-screen");
    overlay.id = "arete-panels";
    overlay.hidden = true;
    const settings = button("arete-settings","Arete settings",menu,() => toggle("settings"));
    const more = button("arete-more","Arete menu",menu,() => toggle("menu"));
    let mode = "", category = 0;
    function close(focus = true) {
      if (!mode) return;
      mode = "";
      overlay.hidden = true;
      overlay.replaceChildren();
      settings.setAttribute("aria-expanded","false");
      more.setAttribute("aria-expanded","false");
      if (focus) gBrowser.selectedBrowser.focus();
    }
    // Keep the complete organizer available for imports, folders and deletion.
    // Recent entries are data, never privileged navigation commands.
    async function recent(kind) {
      const bookmarks = kind === "Bookmarks";
      const transfers = kind === "Downloads";
      mode = "recent";
      overlay.replaceChildren();
      overlay.hidden = false;
      overlay.dataset.mode = mode;
      settings.setAttribute("aria-expanded","false");
      more.setAttribute("aria-expanded","true");
      const panel = html(overlay,"div","ar-menu ar-recent");
      panel.setAttribute("role","dialog");
      panel.setAttribute("aria-label",kind);
      control(panel,"Menu","back",()=>show("menu")).focus();
      html(panel,"h2","",kind);
      const list = html(panel,"div","ar-items");
      const message = html(list,"p","","Loading…");
      const organizer = transfers ? "Tools:Downloads" : bookmarks ? "Browser:ShowAllBookmarks" : "Browser:ShowAllHistory";
      control(panel,"Manage all "+kind.toLowerCase(),"next",()=>run(organizer));
      if (kind === "History" && PrivateBrowsingUtils.isWindowPrivate(window)) {
        message.textContent = "Recent history is hidden in private windows.";
        return;
      }
      try {
        if (transfers) {
          // A snapshot only. File operations and safety decisions stay in the manager.
          const { Downloads } = ChromeUtils.importESModule("resource://gre/modules/Downloads.sys.mjs");
          const scope = PrivateBrowsingUtils.isWindowPrivate(window) ? Downloads.PRIVATE : Downloads.PUBLIC;
          const downloads = await (await Downloads.getList(scope)).getAll();
          if (!panel.isConnected) return;
          message.textContent = "No recent downloads.";
          for (const file of downloads.slice(-40).reverse()) {
            const name = file.target.path.split(/[\\/]/).pop();
            const status = file.succeeded ? "Completed" : file.error ? "Failed or blocked" :
              file.canceled ? "Stopped" : file.stopped ? "Pending" : "In progress";
            control(list, name || "Download", "downloads", () => run(organizer), "ar-row", status);
            message.remove();
          }
          return;
        }
        const { PlacesUtils } = ChromeUtils.importESModule("resource://gre/modules/PlacesUtils.sys.mjs");
        const entries = [];
        if (bookmarks) {
          for (const item of await PlacesUtils.bookmarks.getRecent(40))
            entries.push([item.title, item.url.href]);
        } else {
          const history = PlacesUtils.history;
          const options = history.getNewQueryOptions();
          options.maxResults = 40;
          options.sortingMode = Ci.nsINavHistoryQueryOptions.SORT_BY_DATE_DESCENDING;
          const root = history.executeQuery(history.getNewQuery(), options).root;
          root.containerOpen = true;
          try {
            for (let i = 0; i < root.childCount; i++) {
              const item = root.getChild(i);
              entries.push([item.title, item.uri]);
            }
          } finally { root.containerOpen = false; }
        }
        if (!panel.isConnected) return;
        message.textContent = "No recent web pages.";
        for (const [title, raw] of entries) {
          let url;
          try { url = new URL(raw); } catch { continue; }
          if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) continue;
          message.remove();
          control(list, title || url.host, bookmarks ? "star" : "history", () => run(() =>
            window.openLinkIn(url.href, "tab", {
              triggeringPrincipal: Services.scriptSecurityManager.createNullPrincipal({
                userContextId: gBrowser.selectedTab.userContextId || 0,
                privateBrowsingId: PrivateBrowsingUtils.isWindowPrivate(window) ? 1 : 0
              })
            })), "ar-row", url.host);
        }
      } catch {
        message.textContent = "Recent items unavailable. Use Manage all.";
      }
    }
    function run(action) {
      close();
      if (typeof action === "function") action();
      else document.getElementById(action)?.doCommand();
    }
    function control(parent, label, symbol, action, cls = "ar-row", hint = "") {
      const b = html(parent,"button",cls);
      b.type = "button";
      b.setAttribute("aria-label",label);
      if (symbol) icon(b,symbol);
      if (cls !== "ar-icon") html(b,"span","",label);
      if (hint) html(b,"small","",hint);
      if (typeof action === "string" && !document.getElementById(action)) b.disabled = true;
      b.addEventListener("click", () => typeof action === "function" ? action() : run(action));
      return b;
    }
    const sections = [
      ["Your profile","profile"],["Passwords and autofill","key"],["Privacy and security","shield"],
      ["Performance","speed"],["Appearance","look"],["Search engine","search"],["Default browser","window"],
      ["On startup","start"],["Languages","language"],["Downloads","downloads"],["Accessibility","access"],
      ["System","system"],["Reset settings","reset"],["Extensions","extensions"],["About Arete","about"]
    ];
    const prefs = ["compact","motion","contrast","titles"];
    function apply() {
      for (const key of prefs)
        document.documentElement.toggleAttribute("arete-"+key,Services.prefs.getBoolPref("arete.ui."+key,false));
    }
    apply();
    Services.prefs.addObserver("arete.ui.",apply);
    window.addEventListener("unload",()=>Services.prefs.removeObserver("arete.ui.",apply),{once:true});
    function page(index) {
      category = index;
      const nav = overlay.querySelector(".ar-nav");
      [...nav.querySelectorAll("button")].forEach((b,i)=>b.setAttribute("aria-current",String(index===i)));
      const body = overlay.querySelector(".ar-body");
      body.replaceChildren();
      html(body,"h2","",sections[index][0]);
      const card = html(body,"div","ar-card");
      const note = text => html(card,"p","",text);
      const link = (label,cmd) => {
        const b = control(card,label,null,()=>run(cmd),"ar-action");
        icon(b,"next");
      };
      const advanced = (label,pane) => link(label+"  ·  Runtime settings",()=>window.openPreferences(pane));
      function option(label,key) {
        const pref = "arete.ui."+key;
        const b = control(card,label,null,()=>{
          Services.prefs.setBoolPref(pref,!Services.prefs.getBoolPref(pref,false));
          b.setAttribute("aria-checked",String(Services.prefs.getBoolPref(pref,false)));
        },"ar-action");
        b.setAttribute("role","switch");
        b.setAttribute("aria-checked",String(Services.prefs.getBoolPref(pref,false)));
        html(b,"i","ar-switch");
      }
      switch(index) {
        case 0:
          html(card,"strong","",PrivateBrowsingUtils.isWindowPrivate(window) ? "Private window" : "Arete  ·  Local profile");
          note(PrivateBrowsingUtils.isWindowPrivate(window) ? "Browsing history from this window is private. Saved bookmarks remain available." : "Your bookmarks, history and shortcuts are kept in your Arete profile.");
          link("Bookmarks",()=>recent("Bookmarks")); link("History",()=>recent("History"));
          link("Open Home to edit pinned sites","cmd_newNavigatorTab"); link("Appearance",()=>show("settings",4)); break;
        case 1: link("Saved passwords",()=>window.openTrustedLinkIn("about:logins","tab"));
          advanced("Autofill and sign-in","panePrivacy"); break;
        case 2: link("Browsing history",()=>recent("History")); link("Clear browsing data…","Tools:Sanitize");
          advanced("Cookies and site permissions","panePrivacy"); break;
        case 3: link("Running tabs and memory","View:AboutProcesses"); option("Reduce drawer animation","motion"); break;
        case 4: option("Compact toolbar","compact"); option("Larger tab titles","titles"); option("High contrast controls","contrast");
          note("Change the landscape with the three markers on Home. Move to the right edge to edit pinned sites.");
          link("Open Home in a new tab","cmd_newNavigatorTab"); break;
        case 5: note("Use the selector beside the search box on Home to change its provider.");
          link("Open Home in a new tab","cmd_newNavigatorTab"); advanced("Address bar search","paneSearch"); break;
        case 6: note("Arete uses a separate launcher. Choosing the underlying runtime in Windows opens its own interface.");
          note("Windows Settings  ›  Apps  ›  Default apps"); break;
        case 7: note("Arete opens Scenic Home on startup. Ctrl+T opens another Home tab.");
          link("Open Home in a new tab","cmd_newNavigatorTab"); link("Reopen closed tab","History:UndoCloseTab"); break;
        case 8: advanced("Language preferences","paneGeneral"); break;
        case 9: link("Open downloads",()=>recent("Downloads")); link("Manage all downloads","Tools:Downloads"); advanced("Download location","paneGeneral"); break;
        case 10: option("Reduce drawer animation","motion"); option("Larger tab titles","titles"); option("High contrast controls","contrast"); break;
        case 11: link("Process monitor","View:AboutProcesses"); link("Troubleshooting information",()=>window.openTrustedLinkIn("about:support","tab")); break;
        case 12: note("Restore Arete’s toolbar, contrast, motion and tab text defaults. Your browsing data stays intact.");
          link("Reset interface settings…",()=>{if (Services.prompt.confirm(window,"Arete","Reset the four interface settings?")) {
            for (const key of prefs) Services.prefs.clearUserPref("arete.ui."+key);
          }}); break;
        case 13: link("Manage extensions","Tools:Addons"); break;
        case 14: html(card,"strong","ar-sign","Arete"); note("Arete Web  ·  Build 11");
          note("Mozilla Gecko "+Services.appinfo.platformVersion); link("Open license notices",()=>window.openTrustedLinkIn("about:license","tab")); break;
      }
    }
    function show(kind,index=category) {
      mode = kind;
      overlay.replaceChildren();
      overlay.hidden = false;
      overlay.dataset.mode = mode;
      settings.setAttribute("aria-expanded",String(kind==="settings"));
      more.setAttribute("aria-expanded",String(kind==="menu"));
      const panel = html(overlay,"div","ar-"+kind);
      panel.setAttribute("role","dialog");
      panel.setAttribute("aria-label",kind==="settings"?"Arete settings":"Arete menu");
      if (kind === "settings") {
        control(panel,"Return to previous tab","back",()=>close(),"ar-return");
        const wrap = html(panel,"div","ar-wrap");
        const nav = html(wrap,"div","ar-nav");
        html(nav,"h1","","Settings");
        sections.forEach(([label,key],i)=>{
          if (i===8 || i===13) html(nav,"hr","");
          control(nav,label,key,()=>page(i));
        });
        html(wrap,"div","ar-body");
        page(index);
      } else {
        const tiles = html(panel,"div","ar-tiles");
        control(tiles,"New tab","add","cmd_newNavigatorTab");
        control(tiles,"New window","window","cmd_newNavigator");
        control(tiles,"Private","private","Tools:PrivateBrowsing");
        const items = html(panel,"div","ar-items");
        control(items,"Your profile","profile",()=>show("settings",0));
        for (const args of [
          ["History","history",()=>recent("History"),"Ctrl+H"],["Downloads","downloads",()=>recent("Downloads"),""],
          ["Bookmarks","star",()=>recent("Bookmarks"),"Ctrl+B"],["Reopen closed tab","reset","History:UndoCloseTab","Ctrl+Shift+T"],
          ["Extensions","extensions","Tools:Addons",""],["Clear browsing data…","shield","Tools:Sanitize",""]
        ]) control(items,args[0],args[1],args[2],"ar-row",args[3]);
        const zoom = html(items,"div","ar-zoom");
        html(zoom,"span","","Zoom");
        const updateZoom = () => Math.round((window.ZoomManager?.zoom || gBrowser.selectedBrowser.fullZoom || 1)*100)+"%";
        const change = id => {
          document.getElementById(id).doCommand();
          requestAnimationFrame(()=>{reset.querySelector("span").textContent=updateZoom();});
        };
        control(zoom,"−",null,()=>change("cmd_fullZoomReduce"));
        const reset = control(zoom,updateZoom(),null,()=>change("cmd_fullZoomReset"));
        control(zoom,"+",null,()=>change("cmd_fullZoomEnlarge"));
        control(zoom,"Fullscreen","full","View:FullScreen","ar-icon");
        control(items,"Find in page","search","cmd_find","ar-row","Ctrl+F");
        control(items,"Print","print","cmd_print","ar-row","Ctrl+P");
        const foot = html(panel,"div","ar-foot");
        control(foot,"Exit","start","cmd_quitApplication");
        control(foot,"Settings","settings",()=>show("settings"));
        control(foot,"About","about",()=>show("settings",14));
      }
      panel.querySelector("button").focus({preventScroll:true, focusVisible:false});
    }
    function toggle(kind) { if (mode===kind) close(); else show(kind); }
    overlay.addEventListener("click",e=>{if(e.target===overlay)close();});
    // Route only known window commands. Keep the runtime menu for update badges.
    window.addEventListener("command", e => {
      if (!e.isTrusted) return;
      const id = e.target.id;
      if (!["aboutName","menu_preferences","appMenu-settings-button"].includes(id)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      window.PanelUI?.hide();
      show("settings",id === "aboutName" ? 14 : 0);
    },true);
    // Avoid opening the platform menu bar on Alt release after leaving Settings.
    let returning = false;
    window.addEventListener("keyup", e=>{
      if (returning && e.key === "Alt") {
        returning = false;
        e.preventDefault();
      }
    },true);
    window.addEventListener("keydown",e=>{
      if (e.key === "Alt") returning = false;
      if (e.isTrusted && !e.shiftKey && !e.metaKey && !e.isComposing) {
        const key = e.key.toLowerCase();
        const menuKey = e.altKey && !e.ctrlKey && key === "f";
        const libraryKey = e.ctrlKey && !e.altKey && (key === "h" || key === "b");
        if (menuKey || libraryKey) {
          e.preventDefault();
          e.stopImmediatePropagation();
          if (menuKey) toggle("menu");
          else recent(key === "h" ? "History" : "Bookmarks");
          return;
        }
      }
      if (!mode) return;
      if (e.key==="Escape" || (e.altKey && e.key==="ArrowLeft")) {
        returning = e.key === "ArrowLeft";
        e.preventDefault();
        if (!returning) e.stopImmediatePropagation();
        close();
      } else if (e.key==="Tab") {
        const buttons=[...overlay.querySelectorAll("button:not(:disabled)")];
        const pos=buttons.indexOf(document.activeElement);
        if ((pos===0 && e.shiftKey) || (pos===buttons.length-1 && !e.shiftKey)) {
          e.preventDefault(); buttons[e.shiftKey?buttons.length-1:0].focus();
        }
      }
    },true);
    window.addEventListener("mousedown",e=>{
      if (mode && !overlay.contains(e.target) && !settings.contains(e.target) && !more.contains(e.target)) close(false);
    },true);
    gBrowser.tabContainer.addEventListener("TabSelect",()=>close(false));
    window.addEventListener("fullscreen",()=>close(false));
    window.addEventListener("blur",e=>{ if(e.target === window && mode === "menu") close(false); });
    document.getElementById("urlbar")?.addEventListener("focusin",()=>close(false));
    document.documentElement.setAttribute("arete-shell","true");
  }

  function installRail() {
    const browser = document.getElementById("browser");
    const box = (type, id, parent) => {
      const el = document.createXULElement(type);
      if (id) el.id = id;
      parent.appendChild(el);
      return el;
    };
    const rail = box("vbox", "arete-rail", browser);
    const grip = box("toolbarbutton", "arete-grip", rail);
    grip.setAttribute("aria-label", "Show tabs");
    grip.setAttribute("tooltiptext", "Tabs");
    const drawer = box("vbox", "arete-drawer", rail);
    const add = box("toolbarbutton", "arete-new", drawer);
    add.setAttribute("label", "＋    New tab");
    add.setAttribute("tooltiptext", "New tab (Ctrl+T)");
    const list = box("vbox", "arete-list", drawer);
    const rows = new Map();
    let leave, frame;
    function refresh() {
      frame = 0;
      const tabs = gBrowser.visibleTabs.filter(t => !t.closing);
      const visible = new Set(tabs);
      for (const [t, row] of rows) {
        if (!visible.has(t)) { row.remove(); rows.delete(t); }
      }
      tabs.forEach((tab,i) => {
        let row = rows.get(tab);
        if (!row) {
          row = box("hbox", "", list);
          rows.set(tab,row);
          const title = box("toolbarbutton", "", row);
          title.setAttribute("crop","end");
          title.addEventListener("command", () => { gBrowser.selectedTab = tab; });
          const close = box("toolbarbutton", "", row);
          close.setAttribute("label","×");
          close.setAttribute("aria-label","Close tab");
          close.setAttribute("tooltiptext","Close tab");
          close.addEventListener("command", () => gBrowser.removeTab(tab));
          row.addEventListener("auxclick", e => {
            if (e.button === 1 && e.isTrusted) gBrowser.removeTab(tab);
          });
        }
        if (list.children[i] !== row) list.insertBefore(row, list.children[i] || null);
        const label = (tab.hasAttribute("soundplaying") ? "♫   " : "") +
          (tab.label === "Arete" ? "Home" : tab.label || "New tab");
        if (row.firstChild.getAttribute("label") !== label)
          row.firstChild.setAttribute("label",label);
        row.toggleAttribute("current",tab === gBrowser.selectedTab);
      });
      const active = rows.get(gBrowser.selectedTab);
      if (active) active.scrollIntoView({block:"nearest"});
    }
    function update() {
      if (rail.hasAttribute("open") && !frame) frame = requestAnimationFrame(refresh);
    }
    function show() {
      clearTimeout(leave);
      rail.setAttribute("open","true");
      grip.setAttribute("aria-expanded","true");
      update();
    }
    function hide() {
      clearTimeout(leave);
      rail.removeAttribute("open");
      grip.setAttribute("aria-expanded","false");
    }
    rail.addEventListener("mouseenter",show);
    rail.addEventListener("mouseleave",() => {leave = setTimeout(hide,145);});
    grip.addEventListener("command",show);
    add.addEventListener("command", () => {
      document.getElementById("cmd_newNavigatorTab").doCommand();
      hide();
    });
    window.addEventListener("keydown",e => {
      if (e.key === "Escape" && rail.hasAttribute("open")) hide();
    },true);
    for (const type of ["TabOpen","TabClose","TabSelect","TabMove","TabShow","TabHide","TabAttrModified"])
      gBrowser.tabContainer.addEventListener(type,update);
    gBrowser.tabContainer.addEventListener("TabClose",e => {
      rows.get(e.target)?.remove();
      rows.delete(e.target);
    });
    browser.setAttribute("arete-dock","true");
    return rail;
  }

  const start = () => {
    const { AboutNewTab: tabs } = ChromeUtils.importESModule(
      "resource:///modules/AboutNewTab.sys.mjs",
    );
    const home = Services.prefs.getStringPref("arete.scenic.url", "");
    if (
      home.startsWith("file:///") &&
      !PrivateBrowsingUtils.isWindowPrivate(window)
    )
      tabs.newTabURL = home;
    try {
      installOffer(home);
    } catch {
      Services.prompt.alert(window, "Arete Web", "The external browser action is unavailable in this engine version.");
    }
    try { installWindow(home); } catch { console.warn("Arete toolbar unavailable"); }
    let strip = document.getElementById("vertical-tabs");
    if (!strip) return;
    try { strip = installRail(); } catch { console.warn("Using native tabs"); }
    let delta = 0,
      until = 0,
      reset = 0;
    strip.addEventListener(
      "wheel",
      (e) => {
        if (
          !e.isTrusted ||
          e.ctrlKey ||
          e.metaKey ||
          e.shiftKey ||
          e.altKey ||
          !e.deltaY ||
          Math.abs(e.deltaX) > Math.abs(e.deltaY)
        )
          return;
        const all = gBrowser.visibleTabs;
        if (all.length < 2) return;
        e.preventDefault();
        e.stopPropagation();
        const now = performance.now();
        if (now < until) return;
        if (now > reset || Math.sign(delta) !== Math.sign(e.deltaY)) delta = 0;
        reset = now + 180;
        delta += e.deltaMode ? Math.sign(e.deltaY) * 70 : e.deltaY;
        if (Math.abs(delta) < 55) return;
        const i = all.indexOf(gBrowser.selectedTab) + Math.sign(delta);
        if (all[i]) gBrowser.selectedTab = all[i];
        until = now + 115;
        delta = 0;
      },
      { capture: true, passive: false },
    );
  };
  const onStart = (win) => {
    if (win !== window) return;
    Services.obs.removeObserver(onStart, "browser-delayed-startup-finished");
    try {
      start();
    } catch {
      Services.prompt.alert(window, "Arete Web", "The Arete frontend could not start with this engine version. Close Arete and run the launcher self-test.");
    }
  };
  Services.obs.addObserver(onStart, "browser-delayed-startup-finished");
  window.addEventListener(
    "unload",
    () => {
      try {
        Services.obs.removeObserver(
          onStart,
          "browser-delayed-startup-finished",
        );
      } catch {}
    },
    { once: true },
  );
})();
