// Cúpula Central (CC) — Native HolyC Module
// Compiled & executed in-process via x86_64 JIT (`hcc -jit holyc/cupula_temple.HC`)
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
  // Trim trailing newline
  while (n > 0 && (out->buf[n - 1] == '\n' || out->buf[n - 1] == '\r')) {
    n--;
  }
  out->buf[n] = 0;
  out->len = n;
}

U0 DrawTempleStar() {
  "\x1b[1;93m";
  "               /\\\n";
  "              /  \\\n";
  "        _____/____\\_____\n";
  "        \\    /    \\    /\n";
  "         \\  /  CC  \\  /\n";
  "         /  \\      /  \\\n";
  "        /____\\____/____\\\n";
  "              \\  /\n";
  "               \\/\n";
  "\x1b[0m";
}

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

  "\x1b[1;96m  HolyC GodWords : \x1b[1;97m";
  U64 x = seed ^ 0x9E3779B97F4A7C15;
  I64 i;
  for (i = 0; i < 6; i++) {
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    "%s ", words[x & 15];
  }
  "\n\x1b[0m";
}

U0 Main() {
  "\x1b[44;97m\n";
  "\x1b[1;93m  ╔══════════════════════════════════════════════════════════════╗\n";
  "  ║   CUPULA CENTRAL · NATIVE HOLYC MODULE (x86_64 JIT · hcc)   ║\n";
  "  ╚══════════════════════════════════════════════════════════════╝\x1b[0m\n\n";

  DrawTempleStar;

  SysReading load, up, ver;
  ReadProcFile("/proc/loadavg", &load);
  ReadProcFile("/proc/uptime", &up);
  ReadProcFile("/proc/sys/kernel/osrelease", &ver);

  "\x1b[1;96m  Kernel         : \x1b[1;97m%s\n", ver.buf;
  "\x1b[1;96m  Load Average   : \x1b[1;97m%s\n", load.buf;
  "\x1b[1;96m  Uptime (s)     : \x1b[1;97m%s\n", up.buf;

  // Derive entropy seed from live uptime bytes
  U64 seed = 0xCAFEBABE1337C0DE;
  I64 k;
  for (k = 0; k < up.len; k++) {
    seed = (seed * 131) ^ up.buf[k];
  }
  PrintGodWords(seed);

  "\n\x1b[1;93m  \"God's temple is 640x480 16-color, ring-0, and compiled JIT.\" — T.A.D.\x1b[0m\n\n";
}

Main;
