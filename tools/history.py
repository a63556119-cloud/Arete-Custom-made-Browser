"""Local Firefox chrome history regression. Only run in a trusted, isolated
test environment. Uses a disposable profile, loopback Marionette and the
browser chrome context for keyboard actions. Never pass a personal profile.
Usage from repository root: python tools/history.py FIREFOX_BINARY FRESH_DATA_DIR [--new-tab] [--daily] [--interface]
"""

import socket, json, subprocess, time, sys, threading, shutil, tempfile
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


daily = "--daily" in sys.argv[3:]
if daily:
    # Generate the test pattern locally. Never request a public media URL.
    sample = subprocess.check_output([
        "ffmpeg", "-v", "error", "-f", "lavfi", "-i",
        "testsrc2=size=320x180:rate=12", "-t", "3", "-c:v", "libvpx",
        "-f", "webm", "pipe:1"
    ])


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        # Never print request targets or query strings.
        pass

    def do_GET(self):
        if daily and self.path == "/sample.webm":
            self.send_response(200)
            self.send_header("Content-Type", "video/webm")
            self.send_header("Content-Length", str(len(sample)))
            self.end_headers()
            self.wfile.write(sample)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(
            b'<title>Results</title><a href="/article">Result</a>'
            if "/search" in self.path
            else b"<title>Article</title>"
        )


def read():
    n = b""
    while True:
        v = f.read(1)
        if not v:
            raise EOFError()
        if v == b":":
            break
        n += v
    return json.loads(f.read(int(n)))


def send(cmd, params={}):
    global i
    i += 1
    msg = json.dumps(
        [0, i, ("WebDriver:" + cmd if cmd != "Marionette:SetContext" else cmd), params]
    ).encode()
    c.sendall(str(len(msg)).encode() + b":" + msg)
    while True:
        a = read()
        if a[0] == 1 and a[1] == i:
            break
    if a[2]:
        raise RuntimeError(f"Marionette command failed: {cmd}")
    return a[3] if isinstance(a[3], list) else a[3].get("value")


def js(body):
    return send(
        "ExecuteScript",
        dict(
            script=body,
            args=[],
            newSandbox=True,
            sandbox="default",
            line=1,
            filename="history.py",
        ),
    )


def check_interface():
    """Exercise only the disposable chrome window, with a local article selected."""
    def require(script, label):
        for _ in range(100):
            if js(script):
                print("OK", label, flush=True)
                return
            time.sleep(.05)
        raise AssertionError(label)

    def press(selector):
        js("window.document.querySelector(" + json.dumps(selector) + ").click()")

    require("""const d=window.document;
        return d.documentElement.hasAttribute("arete-shell") &&
          !/firefox|nightly/i.test(d.title) && /Arete/.test(d.title) &&
          ["firefox-view-button","fxa-toolbar-menu-button","vertical-tabs"].every(id=>{
            const el=d.getElementById(id);
            return !el || !el.getClientRects().length || window.getComputedStyle(el).visibility!=="visible";
          })""", "Window identity and duplicate controls")
    press("#arete-more")
    require("return !!window.document.querySelector('.ar-foot')", "Menu")
    require("""let d=window.document;
        return ["cmd_print","cmd_find","cmd_fullZoomEnlarge","cmd_fullZoomReduce","cmd_fullZoomReset"]
          .every(id=>!!d.getElementById(id)) &&
          ["Print","Find in page"].every(label=>!d.querySelector('[aria-label="'+label+'"]').disabled)""",
            "Print, find and zoom commands")
    press(".ar-zoom button:nth-of-type(3)")
    require("return window.ZoomManager.zoom > 1", "Zoom in")
    press(".ar-zoom button:nth-of-type(2)")
    require("return window.ZoomManager.zoom === 1", "Zoom reset")
    press('.ar-items button[aria-label="Downloads"]')
    require("""const panel=window.document.querySelector('.ar-recent[aria-label="Downloads"]');
        return panel && panel.textContent.includes("No recent downloads.") &&
          !panel.querySelector('button[aria-label="Manage all downloads"]').disabled""","Downloads panel")
    shortcut("\ue012")
    require("return window.document.getElementById('arete-panels').hidden", "Downloads close")
    shortcut("f", "\ue009")
    require("return window.gFindBar && !window.gFindBar.hidden", "Find in page")
    js("window.gFindBar.close()")
    press("#arete-more")
    press(".ar-foot button:nth-child(2)")
    require("return window.document.querySelectorAll('.ar-nav button').length === 15",
            "Settings navigation")
    for i in range(1, 16):
        selector = f".ar-nav button:nth-of-type({i})"
        press(selector)
        require("""let d=window.document;
            return d.querySelector('.ar-body h2').textContent ===
                d.querySelector('.ar-nav [aria-current=true]').textContent &&
                d.querySelector('.ar-card').textContent.trim().length > 0""",
                f"Settings section {i}")
    require("""let card=window.document.querySelector('.ar-card');
        return /Mozilla Gecko/.test(card.textContent) && !/firefox|nightly/i.test(card.textContent)
          && card.querySelector("button").textContent.includes("Open license notices")""","About identity")
    press(".ar-nav button:nth-of-type(5)")
    for index, attr in enumerate(("compact", "titles", "contrast"), start=1):
        read = f"return window.document.documentElement.hasAttribute('arete-{attr}')"
        old = js(read)
        for expected in (not old, old):
            press(f".ar-action:nth-of-type({index})")
            require(read + " === " + json.dumps(expected), attr)
    press(".ar-return")
    closed = "return window.document.getElementById('arete-panels').hidden"
    require(closed, "Settings return")
    check("Article")
    shortcut("h", "\ue009")
    require("""return !!window.document.querySelector('.ar-recent[aria-label="History"] .ar-items button')""","Recent history")
    shortcut("\ue012")
    require(closed,"History return")
    shortcut("f")
    require("return !!window.document.querySelector('.ar-foot')", "Alt+F Arete menu")
    press(".ar-foot button:nth-child(3)")
    press(".ar-card button")
    require('return window.gBrowser.currentURI.spec === "about:license" && !window.gBrowser.selectedBrowser.webProgress.isLoadingDocument', "Runtime license page")
    js("window.gBrowser.removeTab(window.gBrowser.selectedTab)")
    require('return window.gBrowser.currentURI.spec.endsWith("/article")', "Return from licenses")
    press("#arete-settings")
    require("return !!window.document.querySelector('.ar-settings')", "Toolbar settings")
    shortcut("\ue012")
    require(closed, "Settings Alt+Left")
    check("Article")
    press("#arete-grip")
    require("""return window.document.querySelectorAll('#arete-list > hbox').length ===
        window.gBrowser.visibleTabs.length && !!window.document.querySelector('#arete-list [current]')""",
        "Drawer matches open tabs")
    send("PerformActions", {"actions": [{"type": "key", "id": "kb", "actions": [
        {"type": op, "value": "\ue00c"} for op in ("keyDown", "keyUp")
    ]}]})
    require("return !window.document.getElementById('arete-rail').hasAttribute('open')",
            "Escape dismisses drawer")


def check(title):
    if chrome:
        send("Marionette:SetContext", {"value": "content"})
    for _ in range(60):
        expected = {
            "Arete": home,
            "Results": base + "/search?q=test",
            "Article": base + "/article",
        }[title]
        if send("GetTitle") == title and send("GetCurrentURL") == expected:
            if title == "Arete" and not js(
                'return !!document.querySelector("#go #search")'
            ):
                raise AssertionError("Home UI missing")
            print("OK", title, flush=True)
            if chrome:
                send("Marionette:SetContext", {"value": "chrome"})
            return
        time.sleep(0.1)
    raise AssertionError(f"Expected title and URL for {title}")


def shortcut(k, modifier="\ue00a"):
    send(
        "PerformActions",
        dict(
            actions=[
                dict(
                    type="key",
                    id="kb",
                    actions=[
                        dict(type=t, value=v)
                        for t, v in [
                            ("keyDown", modifier),
                            ("keyDown", k),
                            ("keyUp", k),
                            ("keyUp", modifier),
                        ]
                    ],
                )
            ]
        ),
    )


i = 0
chrome = False
server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
threading.Thread(target=server.serve_forever, daemon=True).start()
base = "http://localhost:%d" % server.server_port
data = Path(sys.argv[2])
with tempfile.TemporaryDirectory() as tmp:
    profile = Path(tmp)
    shutil.copyfile(data / "Profile/user.js", profile / "user.js")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    with (profile / "user.js").open("a") as out:
        print('user_pref("marionette.port", %d);' % port, file=out)
    home = Path("desktop/Home/index.html").resolve().as_uri()
    proc = subprocess.Popen(
        [
            sys.argv[1],
            "-app",
            str(next(data.glob("*/application.ini"))),
            "-profile",
            tmp,
            "-no-remote",
            "-remote-allow-system-access",
            "-headless",
            "-marionette",
            home,
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        for _ in range(150):
            try:
                c = socket.create_connection(("127.0.0.1", port), 12)
                break
            except ConnectionRefusedError:
                time.sleep(0.1)
        else:
            raise RuntimeError("no driver")
        f = c.makefile("rb")
        print(read(), flush=True)
        send(
            "NewSession",
            {"capabilities": {"alwaysMatch": {"pageLoadStrategy": "normal"}}},
        )
        check("Arete")
        if "--new-tab" in sys.argv[3:]:
            if daily:
                # Preserve a meaningful background page. Firefox can reuse an empty Home.
                send("Navigate", {"url": base + "/search?q=test"})
                check("Results")
            prior = set(send("GetWindowHandles"))
            send("Marionette:SetContext", {"value": "chrome"})
            shortcut("t", "\ue009")
            send("Marionette:SetContext", {"value": "content"})
            for _ in range(60):
                opened = set(send("GetWindowHandles")) - prior
                if opened:
                    break
                time.sleep(0.1)
            if len(opened) != 1:
                raise AssertionError("Expected a single new tab")
            # WebDriver keeps its former target after Ctrl+T. Select the real
            # tab before clicking, or chrome shortcuts act on another tab.
            send("SwitchToWindow", {"handle": opened.pop()})
            check("Arete")
        js(
            'document.querySelector("#search").value='
            + json.dumps(base + "/search?q=test")
            + ";"
        )

        def click(sel):
            elem = send("FindElement", {"using": "css selector", "value": sel})
            send("ElementClick", {"id": next(iter(elem.values()))})

        click("#go button")
        check("Results")
        click("a")
        check("Article")
        send("Back")
        check("Results")
        send("Back")
        check("Arete")
        send("Forward")
        check("Results")
        send("Forward")
        check("Article")
        send("Marionette:SetContext", {"value": "chrome"})
        chrome = True
        if "--interface" in sys.argv[3:]:
            check_interface()
        shortcut("\ue012")
        check("Results")
        shortcut("\ue012")
        check("Arete")
        shortcut("\ue014")
        check("Results")
        shortcut("\ue014")
        check("Article")
        if daily:
            def until(code, label):
                for _ in range(100):
                    if js(code):
                        print("OK", label, flush=True)
                        return
                    time.sleep(.1)
                if chrome: print(js("return [window.gBrowser.tabs.length,window.gBrowser.selectedTab.label==='Article']"))
                raise AssertionError(label)
            send("Marionette:SetContext", {"value": "content"})
            chrome = False
            js("window.beforeReload=true")
            send("Refresh")
            check("Article")
            until("return !window.beforeReload", "Reload")
            js("""const video=document.createElement("video");
                video.muted=true;video.loop=true;video.src="/sample.webm";
                document.body.append(video);video.play();""")
            until("const v=document.querySelector('video');return v.videoWidth===320 && v.currentTime>.25", "Local WebM")
            send("Marionette:SetContext", {"value":"chrome"})
            shortcut("d","\ue009")
            until("return window.document.getElementById('star-button')?.hasAttribute('starred')","Bookmark")
            send("PerformActions", {"actions":[{"type":"key","id":"kb","actions":[{"type":"keyDown","value":"\ue007"},{"type":"keyUp","value":"\ue007"}]}]})
            time.sleep(.6)
            chrome = True
            before = js("return window.gBrowser.tabs.length")
            if before < 2: raise AssertionError("Use --new-tab with --daily")
            shortcut("w","\ue009")
            until("return window.gBrowser.tabs.length === "+str(before-1),"Close")
            send("Marionette:SetContext", {"value":"content"})
            send("SwitchToWindow",{"handle":next(iter(prior))})
            send("Marionette:SetContext",{"value":"chrome"})
            time.sleep(.6)
            send("PerformActions", {"actions":[{"type":"key","id":"kb","actions":[
                {"type":t,"value":v} for t,v in [
                    ("keyDown","\ue009"),("keyDown","\ue008"),("keyDown","T"),
                    ("keyUp","T"),("keyUp","\ue008"),("keyUp","\ue009")]]}]})
            until("return window.gBrowser.tabs.length === "+str(before)+" && window.gBrowser.currentURI.spec === "+json.dumps(base+"/article"),"Reopen article")
            until("return window.document.getElementById('star-button')?.hasAttribute('starred')","Bookmark on reopen")
            if "--interface" in sys.argv[3:]:
                shortcut("b", "\ue009")
                until("""return !!window.document.querySelector('.ar-recent[aria-label="Bookmarks"] .ar-items button')""", "Recent bookmarks")
                js("window.document.querySelector('.ar-recent .ar-items button').click()")
                until("return window.gBrowser.tabs.length === "+str(before+1)+" && window.gBrowser.currentURI.spec === "+json.dumps(base+"/article"), "Open recent bookmark")
    finally:
        try:
            proc.terminate()
            proc.wait(timeout=10)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            server.shutdown()
            server.server_close()
