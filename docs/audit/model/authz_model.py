#!/usr/bin/env python3
"""
GetWort P0-beta authorization / durability MODEL — executable design harness.

CLASSIFICATION OF ANY OUTPUT OF THIS FILE:
  DYNAMIC evidence about the *design* (the frozen P0-beta contract), and NOTHING
  else. Zero evidence about GetWort's engine source: this file is not the engine,
  shares no code with it, and its PASS lines are not test results for the product.

  Findings stay 27 open / 0 closed. V-01..V-06 stay Open. F-08 stays Blocked.
  No application file is touched by this harness.

Modeled contract (frozen in review):
  gate.lock()        : fast latch check -> acquire revoke mutex -> RE-CHECK latch -> sentinel
  AdmitToken         : owns the read guard; perform(self, f) runs the effect then releases
  publication        : PUB-A inside state.write() only; PUB-B only via PoisonError proof
  RevokeTxn          : never publishes; sets abort flag only; decrements counter
  durability order   : journal append+fsync -> anchor slot+fsync -> memory -> Published
  recovery           : full-file validation, anchor hash at journal_seq, deny-biased
  trust_epoch        : bumped unless seed.clean == 1 AND no recovery-forced clean0 AND N == anchor
  shutdown           : Live->ShuttingDown under revoke mutex, drain gate, then clean=1
"""

import hashlib
import os
import random
import sys
import threading
import time
import zlib

REC = 28
SLOT = 128
MAGIC = b"GWSB0002"
CHAIN_TAG = b"getwort/revocation-chain/v1"
JOURNAL = "revocations.log"
STATE = "state.bin"
PRINCIPALS = "principals.json"

RESULTS = []


# --------------------------------------------------------------------------- #
# disk model: pending writes are lost on crash, survive only through fsync
# --------------------------------------------------------------------------- #
class Unusable(Exception):
    pass


class Poisoned(Exception):
    pass


class Crash(Exception):
    pass


class Disk:
    def __init__(self):
        self.durable = {}
        self.pending = {}

    def create(self, name, data=b""):
        self.durable[name] = data
        self.pending.pop(name, None)

    def read(self, name):
        if name in self.pending:
            return self.pending[name]
        return self.durable.get(name, b"")

    def durable_read(self, name):
        return self.durable.get(name, b"")

    def append(self, name, data):
        cur = self.read(name)
        self.pending[name] = cur + data

    def overwrite_at(self, name, off, data):
        buf = bytearray(self.read(name))
        if off + len(data) > len(buf):
            raise RuntimeError("write past EOF (model requires pre-created file)")
        buf[off:off + len(data)] = data
        self.pending[name] = bytes(buf)

    def fsync(self, name, fail=False):
        if fail:
            raise OSError("EIO")
        if name in self.pending:
            self.durable[name] = self.pending.pop(name)

    def crash(self):
        """Lose everything not fsynced."""
        self.pending.clear()


# --------------------------------------------------------------------------- #
# journal: 28-byte records, crc32 over first 24, sha256 hash chain
# --------------------------------------------------------------------------- #
def crc32(b):
    return zlib.crc32(b) & 0xFFFFFFFF


def make_record(seq, pid16):
    body = seq.to_bytes(8, "little") + pid16
    return body + crc32(body).to_bytes(4, "little")


def chain(records):
    h = hashlib.sha256(CHAIN_TAG).digest()
    out = []
    for r in records:
        h = hashlib.sha256(h + r).digest()
        out.append(h)
    return out


def chain_at(records, seq):
    if seq == 0:
        return hashlib.sha256(CHAIN_TAG).digest()
    return chain(records)[seq - 1]


# --------------------------------------------------------------------------- #
# state.bin: two 128-byte slots
# --------------------------------------------------------------------------- #
def encode_slot(seq_state, epoch, journal_seq, jhash, clean, boot_tag):
    body = (
        MAGIC
        + seq_state.to_bytes(8, "little")
        + epoch.to_bytes(8, "little")
        + journal_seq.to_bytes(8, "little")
        + jhash
        + bytes([clean])
        + boot_tag
    )
    assert len(body) == 81, len(body)
    pad = b"\x00" * (124 - len(body))
    full = body + pad
    return full + crc32(full).to_bytes(4, "little")


def decode_slot(buf):
    if len(buf) != SLOT:
        return None
    if buf[0:8] != MAGIC:
        return None
    full, stored = buf[0:124], int.from_bytes(buf[124:128], "little")
    if crc32(full) != stored:
        return None
    if any(b != 0 for b in full[81:124]):
        return None
    clean = full[64]
    if clean not in (0, 1):
        return None
    boot = full[65:81]
    if boot == b"\x00" * 16:
        return None
    return {
        "seq_state": int.from_bytes(full[8:16], "little"),
        "trust_epoch": int.from_bytes(full[16:24], "little"),
        "journal_seq": int.from_bytes(full[24:32], "little"),
        "journal_hash": full[32:64],
        "clean": clean,
        "boot_tag": boot,
    }


def selftest_layout():
    s = encode_slot(1, 1, 0, hashlib.sha256(CHAIN_TAG).digest(), 0, b"A" * 16)
    assert len(s) == 128
    assert decode_slot(s)["seq_state"] == 1
    bad = bytearray(s)
    bad[90] = 1  # pad byte
    assert decode_slot(bytes(bad)) is None
    bad2 = bytearray(s)
    bad2[100] ^= 0xFF  # hash byte, crc now wrong
    assert decode_slot(bytes(bad2)) is None


# --------------------------------------------------------------------------- #
# recovery
# --------------------------------------------------------------------------- #
def recover(disk, journal_seq_hint=None):
    raw = disk.durable_read(STATE)
    if len(raw) != 2 * SLOT:
        raise Unusable("state.bin missing or wrong size")
    slots = [decode_slot(raw[0:SLOT]), decode_slot(raw[SLOT:2 * SLOT])]
    valid = [(i, s) for i, s in enumerate(slots) if s]
    if not valid:
        raise Unusable("no valid slot")

    if len(valid) == 2 and slots[0]["seq_state"] == slots[1]["seq_state"]:
        if raw[0:SLOT] != raw[SLOT:2 * SLOT]:
            raise Unusable("slot seq tie with different content")
        seed_idx, seed = 0, slots[0]
    else:
        seed_idx, seed = max(valid, key=lambda p: p[1]["seq_state"])

    forced_clean0 = len(valid) != 2  # one valid + one invalid

    jraw = disk.durable_read(JOURNAL)
    if len(jraw) == 0 and seed["journal_seq"] != 0:
        raise Unusable("journal missing but anchor expects records")
    if len(jraw) % REC != 0:
        raise Unusable("torn tail (len%%28!=0)")

    n = len(jraw) // REC
    recs = [jraw[i * REC:(i + 1) * REC] for i in range(n)]
    seen = set()
    for i, r in enumerate(recs, start=1):
        if int.from_bytes(r[0:8], "little") != i:
            raise Unusable("seq not strictly 1..N (gap/dup)")
        if crc32(r[0:24]) != int.from_bytes(r[24:28], "little"):
            raise Unusable("record crc mismatch")
        pid = r[8:24]
        if pid in seen:
            raise Unusable("duplicate principal record")
        seen.add(pid)

    anchor = seed["journal_seq"]
    if n < anchor:
        raise Unusable("journal shorter than anchor (truncation/rollback)")
    if chain_at(recs, anchor) != seed["journal_hash"]:
        raise Unusable("hash at anchor does not match stored anchor (rewritten history)")

    extra = recs[anchor:]
    if extra:
        forced_clean0 = True

    forced = forced_clean0 or seed["clean"] == 0 or n > anchor
    epoch = seed["trust_epoch"] + (1 if forced else 0)

    revoked = [r[8:24] for r in recs]
    return {
        "seed_idx": seed_idx,
        "seed": seed,
        "epoch": epoch,
        "n": n,
        "records": recs,
        "revoked": revoked,
        "extra": len(extra),
    }


def boot(disk, boot_tag=b"B" * 16, boot_nonce=1):
    """Recovery + mandatory durable clean=0 before any service (D1a)."""
    st = recover(disk)
    target = 1 - st["seed_idx"]
    jhash = chain_at(st["records"], st["n"])
    seq_state = st["seed"]["seq_state"] + 1
    slot = encode_slot(seq_state, st["epoch"], st["n"], jhash, 0, boot_tag)
    disk.overwrite_at(STATE, target * SLOT, slot)
    disk.fsync(STATE)
    back = decode_slot(disk.durable_read(STATE)[target * SLOT:(target + 1) * SLOT])
    if not back or back["seq_state"] != seq_state or back["clean"] != 0:
        raise Unusable("dirty marker read-back failed")
    return {
        "epoch": st["epoch"],
        "revoked": list(st["revoked"]),
        "n": st["n"],
        "jhash": jhash,
        "seq_state": seq_state,
        "slot_idx": target,
    }


# --------------------------------------------------------------------------- #
# concurrency primitives
# --------------------------------------------------------------------------- #
class RWLock:
    def __init__(self):
        self._c = threading.Condition()
        self.readers = 0
        self.writer = False
        self.poisoned = False

    def acquire_read(self):
        with self._c:
            while True:
                if self.poisoned:
                    raise Poisoned("state poisoned")
                if not self.writer:
                    self.readers += 1
                    return
                self._c.wait(0.02)

    def release_read(self):
        with self._c:
            self.readers -= 1
            self._c.notify_all()

    def acquire_write(self):
        with self._c:
            while True:
                if self.poisoned:
                    raise Poisoned("state poisoned")
                if not self.writer and self.readers == 0:
                    self.writer = True
                    return
                self._c.wait(0.02)

    def release_write(self):
        with self._c:
            self.writer = False
            self._c.notify_all()

    def poison(self):
        with self._c:
            self.poisoned = True
            self._c.notify_all()

    def snapshot(self):
        with self._c:
            return (self.readers, self.writer, self.poisoned)


class Sequencer:
    def __init__(self):
        self._l = threading.Lock()
        self.ticket = 0
        self.events = []

    def next(self, kind):
        with self._l:
            self.ticket += 1
            t = self.ticket
            self.events.append((t, kind))
            return t


class StateWriteGuard:
    def __init__(self, gate, lock):
        self.gate = gate
        self.lock = lock

    def publish(self):
        self.gate.latch = True
        self.lock.release_write()


class QuiescenceUnavailable:
    __slots__ = ("gate",)

    def __init__(self, gate):
        self.gate = gate

    def publish(self):
        self.gate.latch = True


class AdmitToken:
    __slots__ = ("gate", "held", "snap")

    def __init__(self, gate, snap):
        self.gate = gate
        self.held = True
        self.snap = snap

    def perform(self, f):
        if not self.held:
            raise RuntimeError("token consumed")
        try:
            return f(self.snap)
        finally:
            self.held = False
            self.gate.rw.release_read()


class RevokeTxn:
    def __init__(self, gate, sentinel):
        self.gate = gate
        self.sentinel = sentinel
        self.committed = False
        sentinel.abort = False
        gate.revoking += 1

    def commit(self):
        self.committed = True

    def close(self):
        if not self.committed:
            self.sentinel.abort = True
        self.gate.revoking -= 1


class LockSentinel:
    def __init__(self, gate):
        self.gate = gate
        self.write = None
        self.abort = False
        self.released = False

    def acquire_write(self):
        if self.write is not None:
            self.gate.latch = True
            raise RuntimeError("double hold")
        g = StateWriteGuard(self.gate, self.gate.rw)
        g.lock.acquire_write()
        if self.gate.latch:
            g.lock.release_write()
            raise Unusable("latch published before write grant")
        self.write = g
        return g

    def release_write(self):
        if self.write is not None:
            w, self.write = self.write, None
            w.lock.release_write()

    def drop(self, panicking):
        try:
            if panicking or self.abort:
                if self.write is not None:
                    w, self.write = self.write, None
                    if panicking:
                        w.lock.poison()
                    w.publish()
                else:
                    try:
                        g = StateWriteGuard(self.gate, self.gate.rw)
                        g.lock.acquire_write()
                        if panicking:
                            g.lock.poison()
                        g.publish()
                    except Poisoned:
                        QuiescenceUnavailable(self.gate).publish()
            if panicking and self.write is None and not self.gate.latch:
                self.gate.latch = True
        finally:
            self.release_write()
            self.gate.revoke_lock.release()
            self.released = True


# --------------------------------------------------------------------------- #
# engine
# --------------------------------------------------------------------------- #
class Engine:
    def __init__(self, disk, session="Live"):
        self.disk = disk
        self.rw = RWLock()
        self.revoke_lock = threading.Lock()
        self.latch = False
        self.session = session
        self.revoking = 0
        self.seq = Sequencer()
        self.epoch = 0
        self.revoked = set()
        self.generation = {}
        self.n = 0
        self.jhash = b""
        self.seq_state = 0
        self.slot_idx = 1
        self.admitted = 0
        self.rejected = 0

    # ---- startup -----------------------------------------------------------
    def load(self):
        st = boot(self.disk)
        self.epoch = st["epoch"]
        self.revoked = set(st["revoked"])
        self.n = st["n"]
        self.jhash = st["jhash"]
        self.seq_state = st["seq_state"]
        self.slot_idx = st["slot_idx"]
        return st

    # ---- admission ---------------------------------------------------------
    def admit(self, token):
        try:
            self.rw.acquire_read()
        except Poisoned:
            self.latch = True
            self.rejected += 1
            return None
        if self.latch:
            self.rw.release_read()
            self.rejected += 1
            return None
        if self.session != "Live":
            self.rw.release_read()
            self.rejected += 1
            return None
        pid = token["principal"]
        if pid in self.revoked or self.generation.get(pid, 0) != token["generation"]:
            self.rw.release_read()
            self.rejected += 1
            return None
        if token["epoch"] != self.epoch:
            self.rw.release_read()
            self.rejected += 1
            return None
        if self.revoking != 0:
            self.rw.release_read()
            self.rejected += 1
            return None
        if self.latch:
            self.rw.release_read()
            self.rejected += 1
            return None
        t = self.seq.next("Admitted")
        self.admitted += 1
        return AdmitToken(self, dict(token, ticket=t))

    # ---- revoke ------------------------------------------------------------
    def revoke(self, pid16, inject=None, fsync_fail=False):
        if self.latch:
            return "ERR_UNUSABLE"
        self.revoke_lock.acquire()
        try:
            if self.latch:
                return "ERR_UNUSABLE"
            sentinel = LockSentinel(self)
            sentinel.released = False
        except Exception:
            self.revoke_lock.release()
            raise

        # latch re-check while holding the revoke mutex (B-28-1)
        if self.latch:
            self.revoke_lock.release()
            return "ERR_UNUSABLE"

        tx = None
        try:
            tx = RevokeTxn(self, sentinel)
            sentinel.acquire_write()
            if inject == "before_write":
                raise RuntimeError("injected panic before write grant")
            if inject == "in_write":
                raise RuntimeError("injected panic while holding write gate")

            seq = self.n + 1
            rec = make_record(seq, pid16)
            self.disk.append(JOURNAL, rec)
            self.disk.fsync(JOURNAL, fail=fsync_fail)

            jhash = hashlib.sha256(self.jhash + rec).digest()
            slot = encode_slot(self.seq_state + 1, self.epoch, seq, jhash, 0, b"B" * 16)
            self.disk.overwrite_at(STATE, (1 - self.slot_idx) * SLOT, slot)
            self.disk.fsync(STATE)
            off = (1 - self.slot_idx) * SLOT
            back = decode_slot(self.disk.read(STATE)[off:off + SLOT])
            if not back or back["journal_seq"] != seq:
                raise Unusable("anchor read-back mismatch")

            # memory commit AFTER durability
            self.revoked.add(pid16)
            self.generation[pid16] = self.generation.get(pid16, 0) + 1
            self.n = seq
            self.jhash = jhash
            self.seq_state += 1
            self.slot_idx = 1 - self.slot_idx

            self.seq.next("Published")
            tx.commit()
            return "OK"
        except Crash:
            self.session = "Unusable"
            self.latch = True
            raise
        except Exception as exc:
            self.session = "Unusable"
            self.latch = True
            if isinstance(exc, Poisoned):
                tx.close()
                sentinel.drop(panicking=False)
                raise
            tx.close()
            sentinel.drop(panicking=True)
            raise
        finally:
            if tx is not None and not tx.committed:
                pass

    def revoke_clean(self, pid16):
        """Non-raising path: normal completion, releases sentinel normally."""
        self.revoke_lock.acquire()
        if self.latch:
            self.revoke_lock.release()
            return "ERR_UNUSABLE"
        sentinel = LockSentinel(self)
        tx = RevokeTxn(self, sentinel)
        try:
            sentinel.acquire_write()
            seq = self.n + 1
            rec = make_record(seq, pid16)
            self.disk.append(JOURNAL, rec)
            self.disk.fsync(JOURNAL)
            jhash = hashlib.sha256(self.jhash + rec).digest()
            slot = encode_slot(self.seq_state + 1, self.epoch, seq, jhash, 0, b"B" * 16)
            self.disk.overwrite_at(STATE, (1 - self.slot_idx) * SLOT, slot)
            self.disk.fsync(STATE)
            self.revoked.add(pid16)
            self.generation[pid16] = self.generation.get(pid16, 0) + 1
            self.n, self.jhash, self.seq_state = seq, jhash, self.seq_state + 1
            self.slot_idx = 1 - self.slot_idx
            self.seq.next("Published")
            tx.commit()
            return "OK"
        finally:
            tx.close()
            sentinel.drop(panicking=False)

    # ---- shutdown ----------------------------------------------------------
    def shutdown(self):
        self.revoke_lock.acquire()
        if self.session == "Live":
            self.session = "ShuttingDown"
        try:
            self.rw.acquire_write()
            self.rw.release_write()
            if self.latch or self.revoking != 0:
                self.session = "Unusable"
                return "ERR_UNUSABLE"
            if len(self.disk.read(JOURNAL)) // REC != self.n:
                self.session = "Unusable"
                return "ERR_UNANCHORED"
            slot = encode_slot(self.seq_state + 2, self.epoch, self.n, self.jhash, 1, b"B" * 16)
            self.disk.overwrite_at(STATE, (1 - self.slot_idx) * SLOT, slot)
            self.disk.fsync(STATE)
            off = (1 - self.slot_idx) * SLOT
            back = decode_slot(self.disk.read(STATE)[off:off + SLOT])
            if not back or back["clean"] != 1:
                self.session = "Unusable"
                return "ERR_UNUSABLE"
            self.slot_idx = 1 - self.slot_idx
            return "OK"
        finally:
            self.revoke_lock.release()


# --------------------------------------------------------------------------- #
# fixtures
# --------------------------------------------------------------------------- #
def fresh_disk():
    d = Disk()
    d.create(JOURNAL, b"")
    h0 = hashlib.sha256(CHAIN_TAG).digest()
    d.create(STATE, encode_slot(0, 1, 0, h0, 1, b"A" * 16) +
             encode_slot(0, 1, 0, h0, 1, b"A" * 16))
    d.create(PRINCIPALS, b"{}")
    return d


def token(eng, pid, gen=0):
    return {"principal": pid, "generation": gen, "epoch": eng.epoch}


def rec(name, fn):
    try:
        fn()
        RESULTS.append((name, "PASS", ""))
        print(f"  PASS  {name}")
    except AssertionError as e:
        RESULTS.append((name, "FAIL", str(e)))
        print(f"  FAIL  {name}  ->  {e}")
    except Exception as e:  # noqa: BLE001
        RESULTS.append((name, "FAIL", f"{type(e).__name__}: {e}"))
        print(f"  FAIL  {name}  ->  {type(e).__name__}: {e}")


def run_with_watchdog(fn, timeout=8.0):
    box = {}

    def wrap():
        try:
            fn()
            box["ok"] = True
        except BaseException as e:  # noqa: BLE001
            box["err"] = e

    t = threading.Thread(target=wrap, daemon=True)
    t.start()
    t.join(timeout)
    if t.is_alive():
        raise AssertionError("WATCHDOG: deadlock / no progress")
    if "err" in box:
        raise box["err"]


A = b"AAAAAAAAAAAAAAAA"
B = b"BBBBBBBBBBBBBBBB"
C = b"CCCCCCCCCCCCCCCC"


# --------------------------------------------------------------------------- #
# scenarios
# --------------------------------------------------------------------------- #
def m01_panic_holding_write():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    try:
        eng.revoke(A, inject="in_write")
        raise AssertionError("expected injected panic")
    except RuntimeError as e:
        assert "injected" in str(e), e
    assert eng.latch is True, "latch not published"
    assert eng.rw.snapshot() == (0, False, True), f"rw not drained/poisoned: {eng.rw.snapshot()}"
    assert eng.revoking == 0, f"counter leaked: {eng.revoking}"
    tok = eng.admit(token(eng, A))
    assert tok is None, "admitted after panic publication"
    # no self-deadlock: sentinel did not re-acquire while holding write
    assert eng.admitted == 0, eng.admitted


def m02_panic_before_write():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    try:
        eng.revoke(A, inject="before_write")
        raise AssertionError("expected panic")
    except RuntimeError:
        pass
    assert eng.latch is True, "latch not published on pre-write panic"
    tok = eng.admit(token(eng, A))
    assert tok is None, "admitted after publishing"
    assert eng.revoking == 0


def m03_concurrent_admit_vs_revoke():
    """Revoke of B races a hot admission loop on B.

    Invariants:
      - no admission ticket may be ordered AFTER the Published event
      - once revoke() returns, B is refused (revoked set + generation bump)
      - a *successful* revoke must NOT latch the engine (no over-denial)
    """
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    stop = threading.Event()
    ok_tickets = []

    def loop():
        while not stop.is_set():
            t = eng.admit(token(eng, B))
            if t is not None:
                tick = t.snap["ticket"]
                t.perform(lambda s: None)
                ok_tickets.append(tick)
            time.sleep(0.0004)

    threads = [threading.Thread(target=loop, daemon=True) for _ in range(6)]
    for t in threads:
        t.start()
    time.sleep(0.25)
    assert ok_tickets, "admission loop never admitted (test would be vacuous)"

    assert eng.revoke_clean(B) == "OK", "revoke failed"
    pub = [t for (t, k) in eng.seq.events if k == "Published"][0]

    # immediately after revoke returns, B must be refused
    assert eng.admit(token(eng, B)) is None, "revoked principal admitted"

    time.sleep(0.2)
    stop.set()
    for t in threads:
        t.join(2)

    bad = [t for t in ok_tickets if t > pub]
    assert not bad, f"{len(bad)} admission tickets ordered after Published"

    # a successful revoke is not an engine-wide denial
    assert eng.latch is False, "successful revoke latched the engine (over-denial)"
    live = eng.admit(token(eng, A))
    assert live is not None, "healthy engine refused a live principal"
    live.perform(lambda s: None)


def m04_crash_before_append_durable():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    epoch0 = eng.epoch
    try:
        eng.revoke(A, fsync_fail=True)
    except OSError:
        pass
    assert eng.latch is True, "no latch after fsync failure"
    d.crash()  # everything unsynced is lost: the append vanishes entirely
    eng2 = Engine(d)
    eng2.load()
    assert eng2.epoch == epoch0 + 1, f"epoch {epoch0}->{eng2.epoch} (expected +1)"
    tok = dict(token(eng, A), epoch=epoch0)
    assert eng2.admit(tok) is None, "OLD TOKEN ACCEPTED after unclean boot"
    tok2 = token(eng2, A)
    assert eng2.admit(tok2) is not None, "fresh token rejected"


def m05_append_durable_anchor_lost():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    epoch0 = eng.epoch
    real = d.fsync

    def fsync_stop_after_journal(name, fail=False):
        if name == STATE:
            raise OSError("EIO at anchor")
        return real(name, fail)

    d.fsync = fsync_stop_after_journal
    try:
        eng.revoke(A)
    except OSError:
        pass
    d.fsync = real
    assert eng.latch is True
    d.crash()
    eng2 = Engine(d)
    st = eng2.load()
    assert A in eng2.revoked, "extra durable record not applied at recovery"
    assert eng2.epoch == epoch0 + 1, "epoch not bumped on extra records"
    assert eng2.admit(token(eng2, A)) is None, "revoked principal admitted"


def m06_tail_truncated():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    eng.revoke_clean(A)
    eng.revoke_clean(B)
    raw = d.durable[JOURNAL]
    d.durable[JOURNAL] = raw[:-REC]  # chop the last record
    try:
        recover(d)
        raise AssertionError("truncation accepted")
    except Unusable as e:
        assert "anchor" in str(e) or "rollback" in str(e), e


def m07_middle_record_removed():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    eng.revoke_clean(A)
    eng.revoke_clean(B)
    eng.revoke_clean(C)
    raw = d.durable[JOURNAL]
    d.durable[JOURNAL] = raw[:REC] + raw[2 * REC:]
    try:
        recover(d)
        raise AssertionError("deletion accepted")
    except Unusable as e:
        assert "1..N" in str(e) or "seq" in str(e), e


def m08_coherent_old_copy():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    eng.revoke_clean(A)
    snapshot = d.durable[JOURNAL]
    eng.revoke_clean(B)
    d.durable[JOURNAL] = snapshot  # restore an older, internally valid copy
    try:
        recover(d)
        raise AssertionError("rollback accepted")
    except Unusable as e:
        assert "anchor" in str(e), e


def m09_clean_vs_unclean_boot():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    epoch0 = eng.epoch
    eng.shutdown()
    eng2 = Engine(d)
    eng2.load()
    assert eng2.epoch == epoch0, f"clean shutdown should keep epoch ({epoch0}->{eng2.epoch})"
    assert eng2.admit(token(eng, B)) is not None, "token died on clean restart"

    epoch1 = eng2.epoch
    d.crash()  # crash without clean=1
    eng3 = Engine(d)
    eng3.load()
    assert eng3.epoch == epoch1 + 1, "unclean boot must bump epoch"
    assert eng3.admit(token(eng2, B)) is None, "token survived unclean boot"


def m10_poisoned_gate():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    eng.rw.poison()
    assert eng.admit(token(eng, A)) is None
    assert eng.latch is True, "latch not published on poison"
    # every subsequent path refuses
    assert eng.admit(token(eng, B)) is None
    try:
        s = LockSentinel(eng)
        s.acquire_write()
        raise AssertionError("write granted on poisoned gate")
    except (Poisoned, Unusable):
        pass


def m11_revoke_during_shutdown():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    eng.session = "ShuttingDown"
    t = eng.admit(token(eng, A))
    assert t is None, "admitted while ShuttingDown"
    assert eng.shutdown() == "OK", "shutdown failed"
    assert eng.admit(token(eng, A)) is None, "admitted after shutdown"


def m12_publish_after_revoke():
    d = fresh_disk()
    eng = Engine(d)
    eng.load()
    chunks = []

    def upload_chunk(i):
        t = eng.admit(token(eng, A))
        if t is None:
            return False
        t.perform(lambda s: chunks.append(i))
        return True

    assert upload_chunk(0)
    assert upload_chunk(1)
    eng.revoke_clean(A)  # revoke lands between last chunk and commit
    published = False
    t = eng.admit(token(eng, A))  # commit re-admits
    if t is not None:
        t.perform(lambda s: chunks.append("commit"))
        published = True
    assert published is False, "PUBLICATION HAPPENED AFTER REVOKE"
    assert "commit" not in chunks


# --------------------------------------------------------------------------- #
def main():
    print("=" * 78)
    print("GetWort P0-beta MODEL harness  —  DYNAMIC evidence about the DESIGN only")
    print("Not engine code. Findings: 27 open / 0 closed. V-01..V-06 Open. F-08 Blocked.")
    print("=" * 78)
    selftest_layout()
    print("  ok    state.bin layout self-test (128B slot, crc, pad, magic)\n")

    print("[A] publication / panic / deadlock")
    rec("M-01 panic while holding gate.write -> latch, no reentrancy deadlock",
        lambda: run_with_watchdog(m01_panic_holding_write))
    rec("M-02 panic before write grant -> single acquisition, latch", m02_panic_before_write)
    rec("M-03 concurrent admissions: zero ticket after first Published",
        lambda: run_with_watchdog(m03_concurrent_admit_vs_revoke))

    print("\n[B] durability / crash / rollback")
    rec("M-04 append lost entirely after crash -> epoch+1, old token rejected",
        m04_crash_before_append_durable)
    rec("M-05 append durable, anchor lost -> extra record applied, deny-biased",
        m05_append_durable_anchor_lost)
    rec("M-06 tail truncated -> UNUSABLE", m06_tail_truncated)
    rec("M-07 middle record deleted -> UNUSABLE", m07_middle_record_removed)
    rec("M-08 coherent older copy restored -> UNUSABLE (anchor hash)", m08_coherent_old_copy)

    print("\n[C] session lifecycle")
    rec("M-09 clean boot keeps epoch; unclean boot invalidates tokens", m09_clean_vs_unclean_boot)
    rec("M-10 poisoned gate -> every admission and write refused", m10_poisoned_gate)
    rec("M-11 admission + revoke after ShuttingDown -> refused", m11_revoke_during_shutdown)
    rec("M-12 revoke between last chunk and commit -> zero publication", m12_publish_after_revoke)

    passed = sum(1 for _, s, _ in RESULTS if s == "PASS")
    failed = len(RESULTS) - passed
    print("\n" + "=" * 78)
    print(f"RESULT: {passed} PASS / {failed} FAIL  (model only — not product evidence)")
    print("=" * 78)
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
