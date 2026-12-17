#pragma once
#include <stdint.h>

namespace autooff {

const uint8_t B800 = 1;
const uint8_t B1200 = 2;
const uint8_t BOTH = 3;
const uint32_t MIN_MINUTES = 2;
const uint32_t MAX_MINUTES = 120;
const uint32_t BOOT_GRACE_MS = 300000;
const uint32_t ECHO_MS = 1500;
const uint16_t MIN_GARBLED_RAW = 60;

enum Outcome : uint8_t { NONE = 0, PRESSED = 1, INTERRUPTED = 2 };

struct Record {
  uint8_t armed;
  uint8_t firing;
  uint8_t lastMask;
  uint8_t lastOutcome;
  uint8_t dropped;
};

inline uint32_t pack(const Record &r) {
  return (uint32_t)(r.armed & 3) | (uint32_t)(r.firing & 3) << 2 | (uint32_t)(r.lastMask & 3) << 4 |
         (uint32_t)(r.lastOutcome & 3) << 6 | (uint32_t)(r.dropped & 3) << 8;
}

inline Record unpack(uint32_t w) {
  Record r;
  r.armed = w & 3;
  r.firing = (w >> 2) & 3;
  r.lastMask = (w >> 4) & 3;
  r.lastOutcome = (w >> 6) & 3;
  r.dropped = (w >> 8) & 3;
  if (r.lastOutcome > INTERRUPTED) r.lastOutcome = NONE;
  return r;
}

class Timer {
 public:
  typedef void (*SaveFn)(uint32_t);
  typedef void (*PressFn)(uint8_t);

  Timer(SaveFn save, PressFn press) : save_(save), press_(press) {}

  void begin(uint32_t stored, uint32_t now) {
    rec_ = unpack(stored);
    saved_ = stored;
    if (rec_.firing) {
      rec_.lastMask = rec_.firing;
      rec_.lastOutcome = INTERRUPTED;
      rec_.firing = 0;
      lastKnown_ = false;
      persist();
    }
    if (rec_.armed) {
      startedAt_ = now;
      durationMs_ = BOOT_GRACE_MS;
      fromBoot_ = true;
    }
  }

  bool arm(uint8_t mask, uint32_t minutes, uint32_t now) {
    if (mask < B800 || mask > BOTH || minutes < MIN_MINUTES || minutes > MAX_MINUTES) return false;
    rec_.armed = mask;
    rec_.dropped = 0;
    startedAt_ = now;
    durationMs_ = minutes * 60000UL;
    fromBoot_ = false;
    persist();
    return true;
  }

  void cancel() {
    rec_.armed = 0;
    rec_.dropped = 0;
    fromBoot_ = false;
    persist();
  }

  void stale(uint8_t mask) {
    uint8_t hit = rec_.armed & mask;
    if (!hit) return;
    rec_.armed &= ~mask;
    rec_.dropped |= hit;
    persist();
  }

  void ownSend(uint32_t now) {
    ownAt_ = now;
    hasOwn_ = true;
  }

  void heard(uint32_t now, uint8_t mask) {
    if (hasOwn_ && (uint32_t)(now - ownAt_) < ECHO_MS) return;
    stale(mask);
  }

  void heardUnknown(uint32_t now, uint16_t rawLength) {
    if (rawLength < MIN_GARBLED_RAW) return;
    heard(now, BOTH);
  }

  void tick(uint32_t now) {
    if (!rec_.armed) return;
    if ((uint32_t)(now - startedAt_) < durationMs_) return;
    uint8_t mask = rec_.armed;
    rec_.armed = 0;
    rec_.firing = mask;
    fromBoot_ = false;
    persist();
    press_(mask);
    rec_.firing = 0;
    rec_.lastMask = mask;
    rec_.lastOutcome = PRESSED;
    lastAt_ = now;
    lastKnown_ = true;
    persist();
  }

  bool armed() const { return rec_.armed != 0; }
  uint8_t mask() const { return rec_.armed; }
  bool fromBoot() const { return fromBoot_; }

  uint32_t secondsLeft(uint32_t now) const {
    if (!rec_.armed) return 0;
    uint32_t elapsed = now - startedAt_;
    if (elapsed >= durationMs_) return 0;
    return (durationMs_ - elapsed + 999) / 1000;
  }

  uint8_t dropped() const { return rec_.dropped; }
  uint8_t lastMask() const { return rec_.lastMask; }
  uint8_t lastOutcome() const { return rec_.lastOutcome; }
  bool lastAgeKnown() const { return lastKnown_; }
  uint32_t lastSecondsAgo(uint32_t now) const { return (now - lastAt_) / 1000; }
  uint32_t stored() const { return saved_; }

 private:
  void persist() {
    uint32_t word = pack(rec_);
    if (word == saved_) return;
    save_(word);
    saved_ = word;
  }

  SaveFn save_;
  PressFn press_;
  Record rec_ = {0, 0, 0, NONE, 0};
  uint32_t saved_ = 0;
  uint32_t startedAt_ = 0;
  uint32_t durationMs_ = 0;
  bool fromBoot_ = false;
  uint32_t lastAt_ = 0;
  bool lastKnown_ = false;
  uint32_t ownAt_ = 0;
  bool hasOwn_ = false;
};

}
