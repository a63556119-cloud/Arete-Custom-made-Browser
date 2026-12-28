// One continuous, scroll-addressable landscape. Both this motion demo and
// the MP4 render this file, with no timers that trigger scene changes.
const clamp = (x, a = 0, b = 1) => Math.max(a, Math.min(b, x));
const smooth = (a, b, x) => {
  let t = clamp((x - a) / (b - a));
  return t * t * (3 - 2 * t);
};
const labels = ["Afterglow Falls", "First Light", "Tidal Moon"];
const akeys = ["falls", "light", "moon", "far", "mid", "near"];
function paintScene(ctx, W, H, p, tex) {
  p = clamp(p, 0, 2);
  const i = Math.min(Math.floor(p), 1),
    t = p - i;
  const far = 1.2 - 1.74 * t,
    mid = 1.35 - 1.91 * t,
    near = 1.53 - 2.14 * t;
  const cut = Math.round((far + 0.08) * H);
  function plate(key, offset) {
    const im = tex[akeys[key]];
    const scale = Math.max(W / 1672, H / 941) * 1.075;
    const w = 1672 * scale,
      h = 941 * scale;
    const xx = (W - w) * (W / H < 1.2 ? 0.74 : 0.62);
    const yy = (H - h) * 0.5 + offset;
    ctx.drawImage(im, xx, yy, w, h);
  }
  if (cut < H) plate(i + 1, (1 - t) * 0.123 * H);
  if (cut > 0) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, 0, W, Math.min(H, cut));
    ctx.clip();
    plate(i, -t * 0.123 * H);
    ctx.restore();
  }
  const lw = Math.max(W, 1.46 * H),
    lh = (H * 1024) / 1152;
  function ridge(key, anchor) {
    const y = anchor * H - lh * 0.5;
    if (y < H && y + lh > 0) ctx.drawImage(tex[key], (W - lw) * 0.5, y, lw, lh);
  }
  if (t > 0 && t < 1) {
    ridge("far", far);
    ridge("mid", mid);
    ridge("near", near);
  }
  const l = ctx.createLinearGradient(0, 0, W, 0);
  if (W / H < 1.1) {
    l.addColorStop(0, "rgba(10,8,27,.61)");
    l.addColorStop(0.68, "rgba(12,10,29,.42)");
    l.addColorStop(1, "rgba(12,10,29,.16)");
  } else {
    l.addColorStop(0, "rgba(10,8,27,.43)");
    l.addColorStop(0.36, "rgba(12,10,29,.27)");
    l.addColorStop(0.71, "rgba(12,10,29,0)");
  }
  ctx.fillStyle = l;
  ctx.fillRect(0, 0, W, H);
  const f = ctx.createLinearGradient(0, 0.76 * H, 0, H);
  f.addColorStop(0, "rgba(10,6,24,0)");
  f.addColorStop(1, "rgba(10,6,24,.44)");
  ctx.fillStyle = f;
  ctx.fillRect(0, 0, W, H);
}
if (typeof module !== "undefined")
  module.exports = { paintScene, clamp, smooth, labels, akeys };
