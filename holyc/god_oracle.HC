// Cúpula Central (CC) — Native HolyC TempleOS GodFifo Engine (100% Zero-PRNG)
// Compiled directly to x86_64 ELF machine code by `hcc -c -fPIC` and linked into `cup`.
// Faithful to Terry A. Davis's TempleOS `Adam/God/GodExt.HC`:
//   - Circular bit FIFO fed with 1 hardware RDTSC bit per human input event (`GodBitIns`)
//   - Zero PRNG, zero fallback LFSR: caller checks `GodFifoLen() >= num_bits` and prompts
//     "Press keys for God" in the TUI when more human timing entropy is needed.
//   - Modulo selection (`GodBits(num_bits) % range`) matches TempleOS directly.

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

// Inserts exactly 1 entropy bit from a single hardware RDTSC reading (zero intra-sample correlation).
public U0 GodBitIns(U64 tsc) {
  U8 bit = (tsc ^ (tsc >> 4) ^ (tsc >> 11)) & 1;
  if (g_god_count >= GOD_FIFO_SIZE) {
    g_god_head = (g_god_head + 1) & GOD_FIFO_MASK;
    g_god_count = g_god_count - 1;
  }
  g_god_bits[g_god_tail] = bit;
  g_god_tail = (g_god_tail + 1) & GOD_FIFO_MASK;
  g_god_count = g_god_count + 1;
}

// Pops `num_bits` pure hardware bits from the circular FIFO (MSB-first). Never fabricates PRNG bits.
public U64 GodBits(I64 num_bits) {
  if (num_bits <= 0) return 0;
  if (num_bits > 64) num_bits = 64;

  U64 out = 0;
  I64 i;
  for (i = 0; i < num_bits; i++) {
    U64 bit = 0;
    if (g_god_count > 0) {
      bit = g_god_bits[g_god_head];
      g_god_head = (g_god_head + 1) & GOD_FIFO_MASK;
      g_god_count = g_god_count - 1;
    }
    out = (out << 1) | bit;
  }
  return out;
}

// Picks an oracle index in [0, range) using `num_bits` pure bits from `GodBits`.
public U64 GodPick(U64 range, I64 num_bits) {
  if (range == 0) return 0;
  U64 bits = GodBits(num_bits);
  return bits % range;
}

public U64 GodFifoLen() {
  return g_god_count;
}
