// Compare the same local fixture in two engines. No screenshot thresholds or Internet access.
const { firefox } = require("playwright");
const { execFileSync } = require("node:child_process");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const assert = require("node:assert/strict");
const root = path.join(__dirname, "..");
const output = process.argv.includes("--prebuilt")
  ? execFileSync(path.join(root, "target/debug/examples/reflow"), ["--csv"], { cwd: root, encoding: "utf8" })
  : execFileSync(
  "cargo",
  [
    "run",
    "--quiet",
    "--locked",
    "-p",
    "arete-layout",
    "--example",
    "reflow",
    "--",
    "--csv",
  ],
  { cwd: root, encoding: "utf8" },
);
const rows = output
  .trim()
  .split(/\r?\n/)
  .map((line) => line.split(","));
const widths = [360, 420, 421, 540, 587, 588, 840, 1024, 1280, 1366, 1920];
(async () => {
  const browser = await firefox.launch();
  try {
    const page = await browser.newPage();
    await page.goto(
      pathToFileURL(path.join(root, "crates/arete-layout/examples/reflow.html"))
        .href,
    );
    let count = 0;
    for (const width of widths) {
      await page.setViewportSize({ width, height: 480 });
      const elements = await page.locator("section,#outer,#center,#offset,#mid,#avatar,#badge,#player,#preview,#thumb").evaluateAll((nodes) =>
        nodes.map((node) => {
          const { x, y, width, height } = node.getBoundingClientRect();
          return [node.id, x, y, width, height];
        }),
      );
      assert.equal(elements.length, 12);
      for (const [id, ...expected] of elements) {
        const row = rows.find((r) => Number(r[0]) === width && r[1] === id);
        assert.ok(row, "missing box " + id);
        const actual = row.slice(2).map(Number);
        assert.ok(actual.every((v,i)=>Math.abs(v-expected[i])<0.02),
          width + "px #" + id + " got "+actual+" expected "+expected);
        count++;
      }
    }
    console.log(
      "PASS: " +
        count +
        " matching box rectangles at " +
        widths.length +
        " viewport widths",
    );
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
