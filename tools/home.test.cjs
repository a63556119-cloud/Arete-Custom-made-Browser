const test = require("node:test");
const assert = require("node:assert/strict");
const { Travel } = require("../desktop/Home/motion.js");
const {
  destination,
  validPins,
  siteURL,
} = require("../desktop/Home/navigation.js");

test("URLs and searches stay distinct", () => {
  assert.equal(destination(" example.org/a "), "https://example.org/a");
  assert.equal(destination("http://localhost:8080"), "http://localhost:8080/");
  assert.equal(
    destination("C++ & Rust"),
    "https://www.google.com/search?q=C%2B%2B+%26+Rust",
  );
  assert.equal(destination("  "), "");
});
test("reject local paths, active schemes and credential-bearing inputs", () => {
  for (const input of [
    "javascript:alert(1)",
    "data:text/html,x",
    "file:///tmp/x",
    "C:\\Users\\example",
    "https://joe:pass@example.com",
    "joe:pass@example.org",
    "https://[broken",
  ]) {
    assert.equal(destination(input), "", input);
    assert.equal(siteURL(input), "", input);
  }
});
test("corrupt storage cannot disable home or create arbitrary links", () => {
  const pair = ["Docs", "example.org"];
  assert.deepEqual(
    validPins([null, {}, [1, 2], ["x", "file:///a"], pair], []),
    [pair],
  );
  assert.deepEqual(validPins("oops", [pair]), [pair]);
  assert.equal(validPins(Array(100).fill(pair), []).length, 32);
});
test("motion settles at different refresh rates and can reverse", () => {
  for (const hz of [30, 60, 144]) {
    const t = new Travel(0);
    t.go(2);
    for (let n = 0; n < hz / 2; n++) t.advance(1 / hz);
    assert.ok(t.x > 0 && t.x < 2);
    t.go(0);
    for (let n = 0; n < hz * 2; n++) t.advance(1 / hz);
    assert.equal(t.x, 0);
    assert.equal(t.active, false);
  }
});
test("drag is bounded and reduced motion snaps to the target", () => {
  const t = new Travel(0);
  t.begin();
  t.drag(12, 0.016);
  t.release();
  t.setReduced(true);
  assert.equal(t.x, 1);
  t.go(20);
  assert.equal(t.x, 2);
  assert.equal(t.active, false);
});

test("site searches encode queries and preserve explicit addresses", () => {
  for (const [key, expected] of [
    ["google","https://www.google.com/search?q="],
    ["reddit","https://www.reddit.com/search/?q="],
    ["youtube","https://www.youtube.com/results?search_query="],
    ["bing","https://www.bing.com/search?q="]
  ]) {
    assert.equal(destination("a & b",key),expected+"a+%26+b");
    assert.equal(destination("https://example.org/path",key),"https://example.org/path");
    assert.equal(destination("file:///x",key),"");
  }
});

test("external offer requires a trusted, confirmed action and passes only a site flag", () => {
  const vm = require("node:vm");
  const source = require("node:fs").readFileSync(
    require.resolve("../desktop/Frontend/arete.js"), "utf8");
  let start, update, command, button, accepted = false, prompts = 0;
  const calls = [];
  const file = { append(name) { assert.equal(name, "Arete-Web.exe"); } };
  const window = { addEventListener() {} };
  const browser = {currentURI:{scheme:"about"}};
  const context = {
    window,
    document:{
      getElementById(id) {
        return id === "page-action-buttons" ? {prepend(b){button=b;}} : null;
      },
      createXULElement(){return {
        setAttribute(){}, addEventListener(name,fn){if(name==="command") command=fn;}
      };}
    },
    gBrowser:{ selectedBrowser:browser, tabContainer:{addEventListener(){}},
      addProgressListener(listener){update=listener.onLocationChange;} },
    ChromeUtils:{importESModule(){return {AboutNewTab:{}};}},
    PrivateBrowsingUtils:{isWindowPrivate(){return false;}},
    Services:{
      appinfo:{OS:"WINNT"},
      prefs:{getStringPref(){return "file:///Home/index.html";}},
      obs:{addObserver(fn){start=fn;},removeObserver(){}},
      prompt:{confirm(){prompts++;return accepted;},alert(){assert.fail("unexpected alert");}},
      io:{newURI(){return {QueryInterface(){return {file:{parent:{parent:file}}};}};}}
    },
    Ci:{}, Cc:{"@mozilla.org/process/util;1":{createInstance(){return {
      init(f){assert.equal(f,file);},runAsync(args){calls.push(Array.from(args));}
    };}}}
  };
  vm.runInNewContext(source,context);
  start(window);
  assert.equal(button.hidden,true);
  for (const host of ["google.com.invalid","notreddit.com","example.com"]) {
    browser.currentURI={scheme:"https",asciiHost:host,port:-1};
    update();
    assert.equal(button.hidden,true);
    command({isTrusted:true});
  }
  browser.currentURI={scheme:"https",asciiHost:"www.google.com",port:-1};
  update();
  assert.equal(button.hidden,false);
  command({isTrusted:false});
  assert.equal(prompts,0);
  command({isTrusted:true});
  assert.equal(prompts,1);
  assert.deepEqual(calls,[]);
  accepted=true;
  command({isTrusted:true});
  browser.currentURI.asciiHost="old.reddit.com";
  command({isTrusted:true});
  assert.deepEqual(calls,[["--default-google"],["--default-reddit"]]);
  context.Services.prompt.confirm=()=>{
    browser.currentURI.asciiHost="google.com";
    return true;
  };
  command({isTrusted:true});
  assert.deepEqual(calls,[["--default-google"],["--default-reddit"]]);
  context.PrivateBrowsingUtils.isWindowPrivate=()=>true;
  command({isTrusted:true});
  assert.equal(calls.length,2);
  button=null;
  start(window);
  assert.equal(button,null);
});

test("sensitive text and local paths stay out of Home searches", () => {
  for (const input of ["/home/example/file", "../local.txt", "~/Documents",
    "mailto:test@example.org", "Authorization: Bearer sample-only",
    "api_key=sample-only", "https://example.org/?access_token=sample-only",
    "https://example.org/\u202Etest", "line\nbreak", "a".repeat(8193)]) {
    for (const provider of ["google","bing","youtube","reddit"])
      assert.equal(destination(input, provider), "");
  }
  assert.ok(destination("site:example.org test").startsWith("https://www.google.com/"));
  assert.ok(destination("how to reset a password").startsWith("https://www.google.com/"));
  assert.equal(siteURL("localhost:8000/demo"), "https://localhost:8000/demo");
  assert.deepEqual(validPins([["  Docs  ","example.org", "ignored"],
    ["Private","https://example.org/?client_secret=sample"],["A\u202eB","example.org"]],[]),
    [["Docs","example.org"]]);
});
