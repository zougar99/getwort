import { sleep } from './util.js';

/**
 * Token bucket used for the global and per-download speed limits.
 * `rate` is bytes/second; 0 means unlimited.
 */
export class RateLimiter {
  private rate: number;
  private tokens: number;
  private last = Date.now();

  constructor(rate = 0) {
    this.rate = rate;
    this.tokens = this.capacity();
  }

  private capacity(): number {
    return this.rate > 0 ? Math.max(this.rate / 4, 64 * 1024) : 0;
  }

  setRate(rate: number): void {
    if (rate === this.rate) return;
    this.rate = rate;
    this.tokens = this.capacity();
    this.last = Date.now();
  }

  getRate(): number {
    return this.rate;
  }

  /** Wait until `bytes` may be sent through this limiter. */
  async consume(bytes: number): Promise<void> {
    if (this.rate <= 0) return;
    for (;;) {
      const now = Date.now();
      const elapsed = (now - this.last) / 1000;
      if (elapsed > 0) {
        this.tokens = Math.min(this.capacity(), this.tokens + elapsed * this.rate);
        this.last = now;
      }
      if (this.tokens >= bytes) {
        this.tokens -= bytes;
        return;
      }
      const missing = bytes - this.tokens;
      const waitMs = Math.max(5, Math.min(1000, (missing / this.rate) * 1000));
      await sleep(waitMs);
    }
  }

  /** For tests: refill immediately. */
  reset(): void {
    this.tokens = this.capacity();
    this.last = Date.now();
  }
}
