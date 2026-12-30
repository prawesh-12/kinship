/* atlas: shows which page of this machine's memory holds which part of which file.
     atlas                 the mapped code of every program, one line per page
     atlas FILE [ADDR..]   the pages of FILE that hold these file offsets (default: all pages)
   Output: <page number> <file offset> <pid or -> <address in that program or -> <pinned|loose> <file>
   pinned means that Linux does not drop the page when memory is low (mlock). Only such pages can be changed from
   outside.
   Runs inside a scout, as root. Pages that are not in memory are skipped, and asking does not load them. */
#define _GNU_SOURCE
#include <dirent.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
static uint64_t frame(int map, uint64_t address) {
  uint64_t entry; if (pread(map, &entry, 8, address / 4096 * 8) != 8 || !(entry >> 63)) return 0;
  return entry & ((1ull << 55) - 1);
}
static const char *stays(uint64_t page) {
  static int flags = -1; uint64_t is = 0; if (flags < 0) flags = open("/proc/kpageflags", O_RDONLY);
  return pread(flags, &is, 8, page * 8) == 8 && is >> 18 & 1 ? "pinned" : "loose"; /* bit 18: UNEVICTABLE */
}
static int one(const char *file, int count, char **at) {
  int fd = open(file, O_RDONLY), self = open("/proc/self/pagemap", O_RDONLY); struct stat s;
  if (fd < 0 || self < 0 || fstat(fd, &s) || !s.st_size) { perror(file); return 1; }
  size_t pages = (s.st_size + 4095) / 4096; unsigned char *in = malloc(pages);
  volatile unsigned char *map = mmap(0, s.st_size, PROT_READ, MAP_SHARED, fd, 0);
  if (map == MAP_FAILED || !in || mincore((void *)map, s.st_size, in)) { perror(file); return 1; }
  for (size_t i = 0; i < (count ? (size_t)count : pages); i++) {
    uint64_t offset = count ? strtoull(at[i], 0, 0) / 4096 * 4096 : i * 4096;
    if (offset / 4096 >= pages || !(in[offset / 4096] & 1)) continue;
    (void)map[offset]; uint64_t page = frame(self, (uint64_t)map + offset);
    if (page) printf("%" PRIu64 " %" PRIu64 " - - %s %s\n", page, offset, stays(page), file);
  }
  return 0;
}
int main(int count, char **word) {
  if (count > 1) return one(word[1], count - 2, word + 2);
  DIR *all = opendir("/proc"); struct dirent *d; if (!all) return 1;
  while ((d = readdir(all))) {
    int pid = atoi(d->d_name); char name[64], line[4600]; if (pid <= 0 || pid == getpid()) continue;
    snprintf(name, sizeof name, "/proc/%d/pagemap", pid); int map = open(name, O_RDONLY);
    snprintf(name, sizeof name, "/proc/%d/maps", pid); FILE *maps = fopen(name, "r");
    while (maps && map >= 0 && fgets(line, sizeof line, maps)) {
      uint64_t from, to, offset; char may[5], file[4200] = "";
      if (sscanf(line, "%" SCNx64 "-%" SCNx64 " %4s %" SCNx64 " %*s %*s %4199[^\n]", &from, &to, may, &offset, file) < 5) continue;
      if (may[2] != 'x' || file[0] != '/') continue;
      for (uint64_t a = from; a < to; a += 4096) { uint64_t page = frame(map, a);
        if (page) printf("%" PRIu64 " %" PRIu64 " %d %#" PRIx64 " %s %s\n", page, offset + a - from, pid, a, stays(page), file); }
    }
    if (maps) fclose(maps); if (map >= 0) close(map);
  }
  return 0;
}
