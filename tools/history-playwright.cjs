"use strict";
// Linux diagnostic for the Firefox 153 Juggler commit timeout. Only local
// documents. Observe the target tab independently of its possibly stale frame.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const http = require("node:http");
const { pathToFileURL } = require("node:url");
const { firefox, errors } = require("playwright");

const home = pathToFileURL(path.resolve("desktop/Home/index.html")).href;
const key = "arete-test-pageshow";
const server = http.createServer((req, res) => {
  res.setHeader("Content-Type", "text/html");
  if (req.url !== "/search?q=test") {
    res.writeHead(404).end();
    return;
  }
  res.end('<title>Results</title><a href="/article">Result</a>');
});

async function trip(options, label, dest) {
  const ctx = await firefox.launchPersistentContext("", options);
  try {
    // Separate, same-origin readers stay attached across file ↔ HTTP process
    // swaps. Only the target receives the listener and can publish a receipt.
    const readers = [];
    for (const url of [home, dest]) {
      const reader = await ctx.newPage();
      await reader.goto(url);
      readers.push(reader);
    }
    const tab = await ctx.newPage();
    await tab.bringToFront();
    await tab.addInitScript((key) => {
      addEventListener("pageshow", (event) => {
        if (!event.isTrusted) return;
        const control = document.querySelector('#go #search, a[href="/article"]');
        localStorage.setItem(key, JSON.stringify({
          url: location.href, title: document.title, cached: event.persisted,
          visible: document.visibilityState === "visible",
          usable: !!control && control.getBoundingClientRect().width > 0 &&
            getComputedStyle(control).visibility === "visible" &&
            !control.matches(":disabled"),
        }));
      });
    }, key);
    await tab.goto(home);
    await tab.fill("#search", dest);
    await tab.press("#search", "Enter");
    await tab.waitForSelector('a[href="/article"]');
    assert.equal(tab.url(), dest);
    assert.equal(await tab.title(), "Results");
    assert.ok(await tab.evaluate(() => history.length >= 2));
    for (const [reader, method, url, title] of [
      [readers[0], "goBack", home, "Arete"],
      [readers[1], "goForward", dest, "Results"],
    ]) {
      // Do not accept the receipt from the first visit.
      await reader.evaluate((key) => localStorage.removeItem(key), key);
      const commit = tab[method]({ waitUntil: "commit", timeout: 6000 })
        .then(() => null, (err) => err);
      // Start the deadline at the command, not after a possible timeout.
      const record = await reader.waitForFunction(
        (key) => JSON.parse(localStorage.getItem(key)), key,
        { polling: 50, timeout: 6000 },
      );
      const state = await record.jsonValue();
      await record.dispose();
      const error = await commit;
      if (error && (!(error instanceof errors.TimeoutError) || !state.cached ||
          !error.message.startsWith("page." + method + ": Timeout"))) throw error;
      assert.equal(state.url, url, label + " wrong destination");
      assert.equal(state.title, title);
      assert.equal(state.visible, true);
      assert.equal(state.usable, true);
      assert.equal(tab.isClosed(), false);
      console.log(label, method, title, "pageshow.persisted=" + state.cached,
        error ? "commit timeout, verified cache restore" : "commit received");
    }
  } finally {
    await ctx.close();
  }
}

async function main() {
  assert.equal(process.platform, "linux", "Run the isolated Linux test harness");
  const data = path.resolve(process.argv[2]);
  const apps = fs.readdirSync(data).filter((d) => d.startsWith("desktop-"));
  assert.equal(apps.length, 1, "Use a fresh launcher assembly");
  const app = path.join(data, apps[0]);
  const prefs = {};
  const file = fs.readFileSync(path.join(data, "Profile/user.js"), "utf8");
  for (const line of file.split(/\r?\n/).filter((s) => s.trim())) {
    const [, args] = line.match(/^user_pref\((.*)\);$/);
    const [name, value] = JSON.parse("[" + args + "]");
    prefs[name] = value;
  }
  assert.equal(prefs["arete.scenic.url"], home);
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "arete-history-"));
  try {
    const exe = firefox.executablePath();
    const browser = path.join(path.dirname(exe), "browser");
    const wrapper = path.join(tmp, "run");
    fs.writeFileSync(wrapper, '#!/bin/sh\nexec "$ARETE_TEST_BINARY" -app "$ARETE_TEST_INI" "$@"\n', {mode: 0o700});
    const cases = [["arete", app, prefs]];
    if (process.argv.includes("--matrix")) {
      // Launch controls only. Never edit a profile, a cache setting or the
      // distributed frontend. The last control uses Playwright's own bootstrap.
      for (const [name, archive] of [["plain", browser], ["bootstrap", app]]) {
        const dir = path.join(tmp, name);
        fs.mkdirSync(dir);
        for (const [src, item] of [[app,"application.ini"], [archive,"omni.ja"]])
          fs.copyFileSync(path.join(src,item),path.join(dir,item));
        if (name === "bootstrap")
          fs.cpSync(path.join(browser,"defaults"),path.join(dir,"defaults"),{recursive:true});
        for (const profile of [{},prefs]) cases.push([name,dir,profile]);
      }
      cases.push(["direct",null,{}],["direct",null,prefs],["arete",app,{}]);
    }
    await new Promise((resolve,reject) => {
      server.once("error",reject);
      server.listen(0,"127.0.0.1",resolve);
    });
    for (const [name, dir, profile] of cases) {
      const opts = {headless:true,firefoxUserPrefs:profile};
      if (dir) {
        opts.executablePath = wrapper;
        opts.env = {...process.env, ARETE_TEST_BINARY:exe,
          ARETE_TEST_INI:path.join(dir,"application.ini")};
      }
      await trip(opts, name + (profile === prefs ? "+prefs" : "+clean"),
        "http://localhost:" + server.address().port + "/search?q=test");
    }
  } finally {
    server.close();
    fs.rmSync(tmp,{recursive:true,force:true});
  }
}
main().catch((err) => {
  console.error("History check failed", err.name, err.message.split("\n")[0].replace(/(?:file|https?):\S+/g,"[redacted]"));
  process.exitCode = 1;
});
