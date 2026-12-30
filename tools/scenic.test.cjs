"use strict";
const { firefox } = require("playwright");
const { pathToFileURL } = require("node:url");
const path = require("node:path");
const assert = require("node:assert/strict");
const { test } = require("node:test");
const home = pathToFileURL(path.resolve("desktop/Home/index.html")).href;
test("Home, wallpaper, pins, local search routing and viewport scaling", async () => {
  const browser = await firefox.launch();
  try {
    for (const scale of [1.25, 1.5, 2]) {
      const ctx = await browser.newContext({deviceScaleFactor:scale,viewport:{
        width:Math.floor(1920/scale),height:Math.floor(950/scale)}});
      const page = await ctx.newPage();
      await page.goto(home);
      await page.waitForSelector("#view:not([hidden])");
      assert.equal(await page.evaluate(()=>devicePixelRatio),scale);
      await page.click("nav button:nth-child(2)");
      await page.waitForFunction(()=>localStorage.getItem("arete.scene")==="1");
      await page.hover("#edge");
      await page.click("#add");
      await page.fill("#label","Local check");
      await page.fill("#address","http://localhost:8955/");
      await page.click("#save");
      await page.reload();
      await page.waitForSelector('nav button:nth-child(2)[aria-current="true"]');
      await page.hover("#edge");
      const pin=page.getByRole("link",{name:/Local check/});
      assert.equal(await pin.getAttribute("href"),"http://localhost:8955/");
      await page.getByRole("button",{name:"Edit Local check"}).click();
      await page.click("#remove");
      assert.equal(await page.locator('#sites a[href="http://localhost:8955/"]').count(),0);
      await page.mouse.move(40,40);
      for (const [width,height] of [[Math.floor(1920/scale),Math.floor(950/scale)],[640,360],[360,280]]) {
        await page.setViewportSize({width,height});
        const fits=await page.evaluate(()=>{
          const [form,nav]=["#go","nav"].map(id=>document.querySelector(id).getBoundingClientRect());
          return form.left>=0 && form.right<=innerWidth && form.bottom<=nav.top &&
            document.querySelector("#search").getBoundingClientRect().width>80 &&
            document.documentElement.scrollWidth===innerWidth;
        });
        assert.ok(fits, "controls must fit at "+width+" x "+height);
      }
      // No upstream request. Only verify that the actual form dispatches the selected provider.
      await ctx.route("**/*", route=>route.fulfill({contentType:"text/html",body:"<title>Local capture</title>"}));
      await page.selectOption("#provider","bing");
      await page.fill("#search","rust & css");
      await page.press("#search","Enter");
      await page.waitForFunction(()=>document.title==="Local capture");
      const result = new URL(page.url());
      assert.ok(result.hostname==="www.bing.com" && result.searchParams.get("q")==="rust & css");
      console.log("Home checks passed at",scale);
      await ctx.close();
    }
  } finally {await browser.close();}
});

test("Home keeps rejected searches local and renders stored pin labels as text", async () => {
  const browser = await firefox.launch();
  try {
    const ctx = await browser.newContext();
    let requests = 0;
    await ctx.route(/^https?:/, route => {
      requests++;
      return route.abort();
    });
    const page = await ctx.newPage();
    await page.goto(home);
    await page.evaluate(() => localStorage.setItem("arete.pins", JSON.stringify([
      ["<b>Local</b>", "https://example.org/"],
      ["Invalid", "file:///example"],
    ])));
    await page.reload();
    await page.waitForSelector("#view:not([hidden])");
    const pin = page.locator("#sites a");
    assert.equal(await pin.count(), 1);
    assert.equal(await pin.locator("span").textContent(), "<b>Local</b>");
    assert.equal(await pin.locator("span *").count(), 0);
    assert.equal(await page.evaluate(() => document.referrerPolicy || document.querySelector('meta[name="referrer"]').content), "no-referrer");
    await page.fill("#search", "api_key=sample-only");
    await page.press("#search", "Enter");
    assert.ok(await page.locator("#search").evaluate(input => input.validity.customError));
    assert.equal(page.url(), home);
    assert.equal(requests, 0);
    await page.fill("#search", "ordinary search");
    assert.ok(await page.locator("#search").evaluate(input => input.checkValidity()));
  } finally {
    await browser.close();
  }
});
