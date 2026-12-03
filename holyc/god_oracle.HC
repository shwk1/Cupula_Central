// Cúpula Central (CC) — Native HolyC TempleOS GodFifo Engine
// Compiled directly to x86_64 ELF machine code by `hcc -c -fPIC` and linked into `cup`.
// Faithful to Terry A. Davis's TempleOS `Adam/God/GodExt.HC`:
//   - Circular bit FIFO fed by hardware RDTSC on every key/mouse event (`GodBitsIns`)
//   - Zero PRNG: `GodBits(n)` consumes real hardware timing bits (`F7` Bible / `F8` Tractatus)

#define GOD_FIFO_SIZE 4096
#define GOD_FIFO_MASK 4095

static U8  g_god_bits[GOD_FIFO_SIZE];
static U64 g_god_head  = 0;
static U64 g_god_tail  = 0;
static U64 g_god_count = 0;

public U0 GodFifoInit() {
  g_god_head  = 0;
  g_god_tail  = 0;
  g_god_count = 0;
}

// TempleOS `GodBitsIns(num_bits, tsc)`:
// Harvests volatile low bits of the CPU Time Stamp Counter into the circular FIFO.
public U0 GodBitsIns(I64 num_bits, U64 tsc) {
  if (num_bits <= 0) return;
  if (num_bits > 64) num_bits = 64;

  U64 sample = tsc ^ (tsc >> 4) ^ (tsc >> 11);
  I64 i;
  for (i = 0; i < num_bits; i++) {
    U8 bit = (sample >> i) & 1;
    if (g_god_count >= GOD_FIFO_SIZE) {
      g_god_head = (g_god_head + 1) & GOD_FIFO_MASK;
      g_god_count = g_god_count - 1;
    }
    g_god_bits[g_god_tail] = bit;
    g_god_tail = (g_god_tail + 1) & GOD_FIFO_MASK;
    g_god_count = g_god_count + 1;
  }
}

// TempleOS `GodBits(num_bits)`:
// Pops `num_bits` entropy bits from the circular FIFO (falling back to live RDTSC if empty).
public U64 GodBits(I64 num_bits, U64 fallback_tsc) {
  if (num_bits <= 0) return 0;
  if (num_bits > 64) num_bits = 64;

  U64 out = 0;
  U64 fb  = fallback_tsc;
  I64 i;
  for (i = 0; i < num_bits; i++) {
    U64 bit;
    if (g_god_count > 0) {
      bit = g_god_bits[g_god_head];
      g_god_head = (g_god_head + 1) & GOD_FIFO_MASK;
      g_god_count = g_god_count - 1;
    } else {
      bit = (fb ^ (fb >> 3) ^ (fb >> 7)) & 1;
      fb = (fb >> 1) ^ (fb << 7);
    }
    out = (out << 1) | bit;
  }
  return out;
}

// Picks an oracle index in [0, range) directly from TempleOS `GodBits(32)`.
public U64 GodPick(U64 range, U64 fallback_tsc) {
  if (range == 0) return 0;
  U64 bits = GodBits(32, fallback_tsc);
  return bits % range;
}

public U64 GodFifoLen() {
  return g_god_count;
}
