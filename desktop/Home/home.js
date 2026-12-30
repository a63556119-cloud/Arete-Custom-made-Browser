"use strict";
const by = (id) => document.getElementById(id);
function read(key, def) {
  try {
    return JSON.parse(localStorage.getItem("arete." + key)) ?? def;
  } catch {
    return def;
  }
}
function save(key, v) {
  try {
    localStorage.setItem("arete." + key, JSON.stringify(v));
  } catch {}
}
function updateClock() {
  const d = new Date();
  by("clock").textContent =
    String(d.getHours() % 12 || 12) +
    ":" +
    String(d.getMinutes()).padStart(2, "0");
  by("period").textContent = d.getHours() < 12 ? "AM" : "PM";
  by("date").textContent = d.toLocaleDateString("en-US", {
    weekday: "long",
    month: "long",
    day: "numeric",
  });
  setTimeout(updateClock, 60050 - (Date.now() % 60000));
}
updateClock();
const search = by("search");
const provider = by("provider");
provider.value = read("provider", "google");
if (!provider.value) provider.value = "google";
provider.onchange = () => {
  save("provider",provider.value);
  search.focus();
};
search.oninput = () => search.setCustomValidity("");
by("go").onsubmit = (e) => {
  e.preventDefault();
  const next = destination(search.value,provider.value);
  if (next) location.assign(next);
  else if (search.value.trim()) {
    search.setCustomValidity(
      "Check the address or remove private information before searching.",
    );
    search.reportValidity();
  }
};
const edge = by("edge"),
  modal = by("editor"),
  links = by("sites");
const defaults = [
  ["Google", "https://www.google.com/"],
  ["YouTube", "https://www.youtube.com/"],
  ["Reddit", "https://www.reddit.com/"],
  ["Wikipedia", "https://www.wikipedia.org/"],
  ["LinkedIn", "https://www.linkedin.com/"],
  ["GitHub", "https://github.com/"],
];
let pins = validPins(read("pins", defaults), defaults);
let selected = -1,
  leave;
function panel(open) {
  clearTimeout(leave);
  edge.classList.toggle("open", open);
  by("grip").setAttribute("aria-expanded", String(open));
  by("panel").inert = !open;
}
edge.onpointerenter = () => panel(true);
edge.onpointerleave = () => {
  if (!modal.open) leave = setTimeout(() => panel(false), 180);
};
by("grip").onclick = () => {
  panel(true);
  links.querySelector("a")?.focus();
};
edge.onfocusin = () => panel(true);
edge.onfocusout = () => {
  if (!modal.open && !edge.matches(":hover"))
    leave = setTimeout(() => panel(false), 140);
};
function edit(i) {
  selected = i;
  by("label").value = pins[i]?.[0] || "";
  by("address").value = pins[i]?.[1] || "";
  by("remove").hidden = i < 0;
  by("error").textContent = "";
  modal.showModal();
}
function render() {
  links.replaceChildren();
  pins.forEach(([name, href], i) => {
    const dest = siteURL(href);
    if (!dest) return;
    const row = document.createElement("div"),
      a = document.createElement("a"),
      label = document.createElement("span"),
      button = document.createElement("button");
    row.className = "row";
    a.href = dest;
    a.rel = "noreferrer noopener";
    label.textContent = name;
    const host = new URL(dest).hostname.replace(/^www\./, "");
    const icon = {
      "youtube.com": "youtube",
      "reddit.com": "reddit",
      "wikipedia.org": "wikipedia",
      "linkedin.com": "linkedin",
    }[host];
    const image = document.createElement(
      typeof icon === "string" ? "img" : "b",
    );
    if (typeof icon === "string") {
      image.src = "icons/" + icon + ".png";
      image.alt = "";
    } else image.textContent = name[0].toUpperCase();
    button.textContent = "···";
    button.setAttribute("aria-label", "Edit " + name);
    button.onclick = () => edit(i);
    a.append(image, label);
    row.append(a, button);
    links.append(row);
  });
  by("add").hidden = pins.length >= 32;
}
by("add").onclick = () => edit(-1);
by("cancel").onclick = () => modal.close();
function commit() {
  save("pins", pins);
  modal.close();
  render();
  panel(edge.matches(":hover"));
}
by("remove").onclick = () => {
  if (selected >= 0) {
    pins.splice(selected, 1);
    commit();
  }
};
by("edit").onsubmit = (e) => {
  e.preventDefault();
  const href = siteURL(by("address").value),
    name = by("label").value.trim();
  if (!validPins([[name, href]], []).length) {
    by("error").textContent = "Use a short name and a web address without private information.";
    return;
  }
  pins[selected < 0 ? pins.length : selected] = [name, href];
  commit();
};
addEventListener("storage", (e) => {
  if (e.key === "arete.pins" && !modal.open) {
    pins = validPins(read("pins", pins), pins);
    render();
  }
});
render();
const view = by("view"),
  ctx = view.getContext("2d", { alpha: false }),
  tex = {},
  travel = new Travel(
    Number.isInteger(read("scene", 0)) ? read("scene", 0) : 0,
  );
const reduce = matchMedia("(prefers-reduced-motion: reduce)"),
  dots = [...document.querySelectorAll("nav button")];
let frame = 0, last = 0, drag = null, lock = 0, selectedScene = -1;
const files = ["art/afterglow-falls", "art/first-light", "art/tidal-moon",
  "layers/far", "layers/mid", "layers/near"];
const loading = new Map();
function load(i) {
  if (!loading.has(i)) {
    const im = new Image();
    im.decoding = "async";
    im.src = files[i] + ".png";
    loading.set(i, im.decode().then(() => {
      tex[akeys[i]] = im;
    }).catch(() => { loading.delete(i); }));
  }
  return loading.get(i);
}
function prepareMotion() {
  if (!reduce.matches && loading.size < files.length)
    Promise.all(files.map((_, i) => load(i))).then(() => { if (akeys.every(k => tex[k]) && (drag || travel.active)) schedule(); });
}
function sizeCanvas(moving) {
  const w = Math.max(1, innerWidth), h = Math.max(1, innerHeight);
  const ratio = Math.min(1.5, devicePixelRatio, 2048/w,
    Math.sqrt((moving ? 921600 : 3200000) / (w*h)));
  const width = Math.max(1,Math.round(w*ratio)), height = Math.max(1,Math.round(h*ratio));
  if (view.width !== width) view.width = width;
  if (view.height !== height) view.height = height;
}
function draw(t) {
  frame = 0;
  if (document.hidden) return;
  const moving = travel.active || !!drag;
  if (moving && !reduce.matches && !akeys.every(k => tex[k])) { prepareMotion(); return; }
  travel.advance(Math.min(0.08, (t - last) / 1000));
  last = t;
  const current = Math.round(travel.x);
  if (!tex[akeys[current]]) {
    load(current).then(() => { if (tex[akeys[current]]) schedule(); });
    return;
  }
  const animating = travel.active || !!drag;
  document.body.classList.toggle("moving", animating);
  sizeCanvas(animating);
  paintScene(ctx, view.width, view.height, travel.x, tex);
  if (view.hidden) view.hidden = false;
  if (current !== selectedScene) {
    selectedScene = current;
    dots.forEach((el,i) => el.setAttribute("aria-current",String(i === current)));
  }
  if (travel.active) frame = requestAnimationFrame(draw);
  else if (!drag && read("scene",0) !== current) save("scene", current);
}
function schedule() {
  if (!frame && !document.hidden) {
    last = performance.now();
    frame = requestAnimationFrame(draw);
  }
}
addEventListener("resize",schedule);
document.addEventListener("visibilitychange", () => {
  if (document.hidden) {
    cancelAnimationFrame(frame);
    frame = 0;
  } else schedule();
});
travel.setReduced(reduce.matches);
reduce.onchange = () => { travel.setReduced(reduce.matches); schedule(); };
load(travel.x).then(schedule);
view.addEventListener("pointermove", prepareMotion, { once:true });
function go(i) {
  travel.go(i);
  if (travel.active) prepareMotion();
  schedule();
}
dots.forEach((el, i) => (el.onclick = () => go(i)));
view.onwheel = (e) => {
  if (e.ctrlKey || modal.open) return;
  if (Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
    if (Math.abs(e.deltaX) > 8) panel(e.deltaX > 0);
    return;
  }
  if (performance.now() < lock || Math.abs(e.deltaY) < 0.8) return;
  lock = performance.now() + 550;
  go(Math.round(travel.goal) + Math.sign(e.deltaY));
};
view.onpointerdown = (e) => {
  if (e.button !== 0) return;
  panel(false);
  view.setPointerCapture(e.pointerId);
  drag = [e.clientY, e.timeStamp];
  prepareMotion();
  travel.begin();
};
view.onpointermove = (e) => {
  if (!drag) return;
  if (reduce.matches) {
    if (Math.abs(drag[0] - e.clientY) > 48) {
      const direction = Math.sign(drag[0] - e.clientY);
      drag = null;
      go(travel.goal + direction);
    }
    return;
  }
  travel.drag(
    (drag[0] - e.clientY) / (0.55 * innerHeight),
    (e.timeStamp - drag[1]) / 1000,
  );
  drag = [e.clientY, e.timeStamp];
  schedule();
};
view.onlostpointercapture = () => {
  if (drag) {
    drag = null;
    travel.release();
    schedule();
  }
};
addEventListener("keydown", (e) => {
  if (modal.open || e.altKey || e.ctrlKey || e.metaKey) return;
  if (e.key === "Escape") {
    if (edge.contains(document.activeElement)) by("grip").focus();
    panel(false);
    search.blur();
    return;
  }
  if (e.target.matches("input,select,button")) return;
  if (e.key === "/") {
    e.preventDefault();
    by("search").focus();
  }
  if (["ArrowDown", "PageDown", "ArrowUp", "PageUp"].includes(e.key)) {
    e.preventDefault();
    go(travel.goal + (e.key.endsWith("Down") ? 1 : -1));
  }
});
