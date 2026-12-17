#include <cstdio>
#include <cstdlib>
#include <vector>
#include "../geyser_remote/auto_off.h"

using namespace autooff;

static uint32_t nvs = 0;
static int writes = 0;
static std::vector<uint8_t> pressed;
static int crashOnSave = -1;
static bool crashOnPress = false;
struct Crash {};

static void save(uint32_t w) {
  if (crashOnSave >= 0 && writes == crashOnSave) throw Crash();
  nvs = w;
  writes++;
}

static void press(uint8_t mask) {
  if (crashOnPress) throw Crash();
  pressed.push_back(mask);
}

static int failures = 0;
#define CHECK(c) do { if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); failures++; } } while (0)

static void reset() {
  nvs = 0;
  writes = 0;
  pressed.clear();
  crashOnSave = -1;
  crashOnPress = false;
}

static void expiry() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  CHECK(t.arm(B800, 20, 1000));
  CHECK(t.armed() && t.secondsLeft(1000) == 1200);
  t.tick(1000 + 1199999);
  CHECK(pressed.empty());
  t.tick(1000 + 1200000);
  CHECK(pressed.size() == 1 && pressed[0] == B800);
  CHECK(!t.armed() && t.lastOutcome() == PRESSED && t.lastMask() == B800 && t.lastAgeKnown());
  t.tick(1000 + 9999999);
  CHECK(pressed.size() == 1);
  Timer r(save, press);
  r.begin(nvs, 5);
  CHECK(!r.armed());
  r.tick(99999999);
  CHECK(pressed.size() == 1);
}

static void both() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  CHECK(t.arm(BOTH, 2, 0));
  t.tick(120000);
  CHECK(pressed.size() == 1 && pressed[0] == BOTH);
}

static void validation() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  CHECK(!t.arm(0, 20, 0));
  CHECK(!t.arm(4, 20, 0));
  CHECK(!t.arm(B800, 1, 0));
  CHECK(!t.arm(B800, 121, 0));
  CHECK(!t.armed() && writes == 0);
}

static void renewal() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(B800, 20, 0);
  int w = writes;
  t.arm(B800, 20, 600000);
  t.arm(B800, 30, 900000);
  CHECK(writes == w);
  t.tick(1200000);
  CHECK(pressed.empty());
  t.tick(900000 + 1800000);
  CHECK(pressed.size() == 1);
  reset();
  Timer u(save, press);
  u.begin(nvs, 0);
  u.arm(B800, 20, 0);
  u.arm(BOTH, 20, 100);
  CHECK(u.mask() == BOTH);
  u.tick(100 + 1200000);
  CHECK(pressed.size() == 1 && pressed[0] == BOTH);
}

static void cancel() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(B1200, 20, 0);
  t.cancel();
  t.tick(99999999);
  CHECK(pressed.empty() && !t.armed());
  Timer r(save, press);
  r.begin(nvs, 0);
  CHECK(!r.armed());
  int w = writes;
  t.cancel();
  CHECK(writes == w);
}

static void staleByApp() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(BOTH, 20, 0);
  t.stale(B800);
  CHECK(t.mask() == B1200);
  t.tick(1200000);
  CHECK(pressed.size() == 1 && pressed[0] == B1200);

  reset();
  Timer u(save, press);
  u.begin(nvs, 0);
  u.arm(B800, 20, 0);
  u.stale(B1200);
  CHECK(u.mask() == B800);
  u.stale(BOTH);
  CHECK(!u.armed());
  u.tick(99999999);
  CHECK(pressed.empty());
  Timer r(save, press);
  r.begin(nvs, 0);
  CHECK(!r.armed());
}

static void staleByFamily() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(B800, 20, 0);
  t.heard(500000, B800);
  CHECK(!t.armed());
  t.tick(99999999);
  CHECK(pressed.empty());

  reset();
  Timer u(save, press);
  u.begin(nvs, 0);
  u.arm(BOTH, 20, 0);
  u.heard(1000, 0);
  CHECK(u.mask() == BOTH);
  u.heard(2000, BOTH);
  CHECK(!u.armed());
}

static void ownEcho() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(B800, 20, 0);
  t.ownSend(5000);
  t.heard(5300, BOTH);
  CHECK(t.armed());
  t.heard(5000 + ECHO_MS, B800);
  CHECK(!t.armed());
}

static void noiseAndGarble() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(BOTH, 20, 0);
  int w = writes;
  t.heardUnknown(1000, 12);
  t.heardUnknown(2000, MIN_GARBLED_RAW - 1);
  t.heardUnknown(3000, 4);
  CHECK(t.mask() == BOTH && t.dropped() == 0 && writes == w);
  t.ownSend(10000);
  t.heardUnknown(10200, 68);
  CHECK(t.mask() == BOTH && t.dropped() == 0);
  t.heardUnknown(20000, 66);
  CHECK(!t.armed() && t.dropped() == BOTH);
  t.tick(99999999);
  CHECK(pressed.empty());
  Timer r(save, press);
  r.begin(nvs, 0);
  CHECK(!r.armed() && r.dropped() == BOTH);
  r.arm(B800, 20, 0);
  CHECK(r.dropped() == 0);
}

static void dropped() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  CHECK(t.dropped() == 0);
  t.stale(BOTH);
  CHECK(t.dropped() == 0);
  t.arm(BOTH, 20, 0);
  t.stale(B800);
  CHECK(t.mask() == B1200 && t.dropped() == B800);
  t.cancel();
  CHECK(!t.armed() && t.dropped() == 0);
  Timer r(save, press);
  r.begin(nvs, 0);
  CHECK(r.dropped() == 0);
}

static void reboot() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(BOTH, 20, 0);
  int w = writes;
  Timer r(save, press);
  r.begin(nvs, 777);
  CHECK(writes == w);
  CHECK(r.armed() && r.mask() == BOTH && r.fromBoot());
  CHECK(r.secondsLeft(777) == 300);
  r.tick(777 + BOOT_GRACE_MS - 1);
  CHECK(pressed.empty());
  r.tick(777 + BOOT_GRACE_MS);
  CHECK(pressed.size() == 1 && pressed[0] == BOTH);

  reset();
  Timer a(save, press);
  a.begin(nvs, 0);
  a.arm(B800, 20, 0);
  Timer b(save, press);
  b.begin(nvs, 10);
  b.arm(B800, 20, 100000);
  CHECK(!b.fromBoot());
  b.tick(10 + BOOT_GRACE_MS + 1);
  CHECK(pressed.empty());

  reset();
  Timer c(save, press);
  c.begin(nvs, 0);
  c.arm(B800, 20, 0);
  Timer d(save, press);
  d.begin(nvs, 10);
  d.cancel();
  d.tick(99999999);
  CHECK(pressed.empty());
  Timer e(save, press);
  e.begin(nvs, 0);
  CHECK(!e.armed());
}

static void crashDuringPress() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(B800, 20, 0);
  crashOnPress = true;
  try { t.tick(1200000); CHECK(false); } catch (Crash &) {}
  crashOnPress = false;
  CHECK(pressed.empty());
  Timer r(save, press);
  r.begin(nvs, 50);
  CHECK(!r.armed());
  CHECK(r.lastOutcome() == INTERRUPTED && r.lastMask() == B800 && !r.lastAgeKnown());
  r.tick(99999999);
  CHECK(pressed.empty());
  Timer r2(save, press);
  r2.begin(nvs, 60);
  CHECK(r2.lastOutcome() == INTERRUPTED && !r2.armed());
}

static void crashAfterPress() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(BOTH, 20, 0);
  crashOnSave = writes + 1;
  try { t.tick(1200000); CHECK(false); } catch (Crash &) {}
  crashOnSave = -1;
  CHECK(pressed.size() == 1);
  Timer r(save, press);
  r.begin(nvs, 50);
  CHECK(!r.armed() && r.lastOutcome() == INTERRUPTED);
  r.tick(99999999);
  CHECK(pressed.size() == 1);
}

static void crashBeforeFiringWrite() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  t.arm(B800, 20, 0);
  crashOnSave = writes;
  try { t.tick(1200000); CHECK(false); } catch (Crash &) {}
  crashOnSave = -1;
  CHECK(pressed.empty());
  Timer r(save, press);
  r.begin(nvs, 50);
  CHECK(r.armed());
  r.tick(50 + BOOT_GRACE_MS);
  CHECK(pressed.size() == 1);
}

static void rollover() {
  reset();
  uint32_t start = 0xFFFFFFFFu - 30000;
  Timer t(save, press);
  t.begin(nvs, start);
  t.arm(B800, 2, start);
  CHECK(t.secondsLeft(start) == 120);
  uint32_t before = start + 119999;
  CHECK(before < start);
  t.tick(before);
  CHECK(pressed.empty() && t.secondsLeft(before) == 1);
  t.tick(start + 120000);
  CHECK(pressed.size() == 1);

  reset();
  Timer r(save, press);
  r.begin(0, 0xFFFFFF00u);
  r.arm(B1200, 20, 0xFFFFFF00u);
  r.tick(0xFFFFFF00u + 1199999);
  CHECK(pressed.empty());
  r.tick(0xFFFFFF00u + 1200000);
  CHECK(pressed.size() == 1);

  reset();
  Timer g(save, press);
  g.begin(pack({B800, 0, 0, NONE, 0}), 0xFFFFFFF0u);
  g.tick(0xFFFFFFF0u + BOOT_GRACE_MS - 1);
  CHECK(pressed.empty());
  g.tick(0xFFFFFFF0u + BOOT_GRACE_MS);
  CHECK(pressed.size() == 1);
}

static void wear() {
  reset();
  Timer t(save, press);
  t.begin(nvs, 0);
  for (int i = 0; i < 100; i++) t.arm(B800, 20, i * 60000);
  CHECK(writes == 1);
  t.stale(B1200);
  CHECK(writes == 1);
  t.tick(99 * 60000 + 1200000);
  CHECK(writes == 3);
}

int main() {
  expiry(); both(); validation(); renewal(); cancel(); staleByApp(); staleByFamily(); ownEcho();
  reboot(); crashDuringPress(); crashAfterPress(); crashBeforeFiringWrite(); rollover(); wear(); noiseAndGarble(); dropped();
  printf(failures ? "%d FAILED\n" : "all passed\n", failures);
  return failures ? 1 : 0;
}
