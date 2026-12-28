// All lengths are in scene units, time in seconds. Interruptible at any frame.
class Travel {
  constructor(start = 0) {
    this.x =
      this.goal =
      this.target =
        Math.max(0, Math.min(2, Math.round(start)));
    this.v = 0;
    this.phase = 0;
    this.measured = 0;
    this.reduced = false;
  }
  get active() {
    return (
      this.phase === 2 ||
      (this.phase === 1 &&
        (Math.abs(this.x - this.target) > 0.00004 || Math.abs(this.v) > 0.0005))
    );
  }
  arrive(k) {
    this.x = this.goal = this.target = k;
    this.v = this.measured = 0;
    this.phase = 0;
  }
  setReduced(flag) {
    if (flag && !this.reduced)
      this.arrive(Math.round(this.phase === 1 ? this.target : this.goal));
    this.reduced = flag;
  }
  go(k) {
    k = Math.max(0, Math.min(2, Math.round(k)));
    if (this.reduced || Math.abs(k - this.x) < 0.00008) {
      this.arrive(k);
      return;
    }
    if (this.phase === 2 && k === this.goal) return;
    this.phase = 2;
    this.goal = this.target = k;
    this.start = this.x;
    this.t = 0;
    this.measured = 0;
    this.D = 0.185 + 0.56 * Math.sqrt(Math.abs(k - this.x));
    this.m = Math.max(0, Math.min(2.4, (this.v * this.D) / (k - this.x)));
  }
  step(dir) {
    this.go(
      dir > 0
        ? Math.floor(this.x + 0.0001) + 1
        : Math.ceil(this.x - 0.0001) - 1,
    );
  }
  begin() {
    this.phase = 1;
    this.target = this.x;
    this.v = this.measured = 0;
    // A gesture can cross only one boundary from its starting interval.
    const b = Math.round(this.x);
    this.lo = Math.max(0, b - 1);
    this.hi = Math.min(2, b + 1);
  }
  drag(d, dt) {
    if (!Number.isFinite(d) || !Number.isFinite(dt)) return;
    if (this.phase !== 1) this.begin();
    const curr = this.target;
    this.target = Math.max(this.lo, Math.min(this.hi, curr + d));
    const measured = Math.min(
      5,
      Math.max(-5, (this.target - curr) / Math.max(dt, 0.008)),
    );
    if (measured * this.measured < 0) this.measured = 0;
    this.measured += 0.44 * (measured - this.measured);
    if ((this.target - this.x) * this.v < 0) this.v = 0;
  }
  release(hold = 0) {
    if (this.phase !== 1) return;
    const ahead = 0.074 * this.measured * Math.exp(-4 * hold);
    this.go(
      Math.max(this.lo, Math.min(this.hi, Math.round(this.target + ahead))),
    );
  }
  advance(dt) {
    if (!(dt > 0) || !Number.isFinite(dt)) return;
    if (this.phase === 1 && !this.reduced) {
      const w = 42,
        y = this.x - this.target,
        u = this.v + w * y,
        E = Math.exp(-w * dt);
      this.x = this.target + (y + u * dt) * E;
      this.v = (this.v - w * u * dt) * E;
      if (!this.active) {
        this.x = this.target;
        this.v = 0;
      }
    } else if (this.phase === 2) {
      this.t += dt;
      const q = Math.min(1, this.t / this.D),
        r = 1 - q;
      if (q === 1) {
        this.arrive(this.goal);
        return;
      }
      const s =
        q * q * q * (10 + q * (-15 + 6 * q)) +
        this.m * q * r * r * r * (1 + 3 * q);
      const ds = r * r * (30 * q * q + this.m * (1 + 2 * q - 15 * q * q));
      this.x = this.start + (this.goal - this.start) * s;
      this.v = ((this.goal - this.start) * ds) / this.D;
    }
  }
}
if (typeof module !== "undefined") module.exports = { Travel };
