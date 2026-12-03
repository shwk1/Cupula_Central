// Cúpula Central (CC) — Native HolyC Diagnostic Demo
// Compiled & executed in-process via x86_64 JIT (`hcc -jit holyc/cupula_temple.HC`).
// Notes:
//   - Uses libc POSIX wrappers (`open`/`read`/`close`) exposed by hcc's `tos.HH`.
//   - PrintGodWords uses a 16-word tribute list + xorshift for demo purposes
//     (the real Zero-PRNG RDTSC GodFifo for F7/F8 lives in `holyc/god_oracle.HC`).
//   - Pause on exit is handled by CC's runner (`pause = true`), keeping CLI runs clean.
// In tribute to Terry A. Davis (1969-2018) & TempleOS.

class SysReading {
  U8 buf[256];
  I64 len;
};

U0 ReadProcFile(U8 *path, SysReading *out) {
  I32 fd = open(path, 0);
  out->len = 0;
  if (fd < 0) {
    out->buf[0] = 0;
    return;
  }
  I64 n = read(fd, out->buf, 250);
  close(fd);
  if (n < 0) n = 0;
  while (n > 0 && (out->buf[n - 1] == '\n' || out->buf[n - 1] == '\r')) {
    n--;
  }
  out->buf[n] = 0;
  out->len = n;
}

U0 DrawTempleStar() {
  "\x1b[48;2;0;170;170m\x1b[1;38;2;255;255;85m";
  "               /\\\n";
  "              /  \\\n";
  "        _____/____\\_____\n";
  "        \\    /    \\    /\n";
  "         \\  /  CC  \\  /\n";
  "         /  \\      /  \\\n";
  "        /____\\____/____\\\n";
  "              \\  /\n";
  "               \\/\n";
  "\x1b[0m\x1b[48;2;0;170;170m";
}

// Tribute to TAD's GodWords (demo subset + xorshift; not the full TempleOS dictionary).
U0 PrintGodWords(U64 seed) {
  U8 *words[16];
  words[0]  = "LIGHT";
  words[1]  = "TEMPLE";
  words[2]  = "WISDOM";
  words[3]  = "KERNEL";
  words[4]  = "FAITH";
  words[5]  = "TRUTH";
  words[6]  = "SPIRIT";
  words[7]  = "RING0";
  words[8]  = "PSALM";
  words[9]  = "GLORY";
  words[10] = "MERCY";
  words[11] = "LOGIC";
  words[12] = "GRACE";
  words[13] = "SPARK";
  words[14] = "SOLAR";
  words[15] = "PEACE";

  "\x1b[1;38;2;85;255;255m  Tribute Words  : \x1b[1;38;2;255;255;255m";
  U64 x = seed ^ 0x9E3779B97F4A7C15;
  I64 i;
  for (i = 0; i < 6; i++) {
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    "%s ", words[x & 15];
  }
  "\n";
}

U0 Main() {
  "\x1b[48;2;0;170;170m\x1b[1;38;2;255;255;85m\n";
  "  ╔══════════════════════════════════════════════════════════════╗\n";
  "  ║   CUPULA CENTRAL · NATIVE HOLYC MODULE (x86_64 JIT · hcc)   ║\n";
  "  ╚══════════════════════════════════════════════════════════════╝\n\n";

  DrawTempleStar;

  SysReading load, up, ver;
  ReadProcFile("/proc/loadavg", &load);
  ReadProcFile("/proc/uptime", &up);
  ReadProcFile("/proc/sys/kernel/osrelease", &ver);

  "\x1b[1;38;2;85;255;255m  Kernel         : \x1b[1;38;2;255;255;255m%s\n", ver.buf;
  "\x1b[1;38;2;85;255;255m  Load Average   : \x1b[1;38;2;255;255;255m%s\n", load.buf;
  "\x1b[1;38;2;85;255;255m  Uptime (s)     : \x1b[1;38;2;255;255;255m%s\n", up.buf;

  // Demo seed from live uptime bytes (xorshift PRNG; Zero-PRNG oracle is in god_oracle.HC)
  U64 seed = 0xCAFEBABE1337C0DE;
  I64 k;
  for (k = 0; k < up.len; k++) {
    seed = (seed * 131) ^ up.buf[k];
  }
  PrintGodWords(seed);

  "\n\x1b[1;38;2;255;255;85m  \"God's temple is 640x480 16-color, ring-0, and compiled JIT.\" — T.A.D.\x1b[0m\n\n";
}

Main;
