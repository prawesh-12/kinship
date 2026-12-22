/* twin <ram file> <state file> <return address> <candidate.bin>...
   The live machine is paused. For every candidate: map its memory copy-on-write, put one processor at the entry of the function,
   run it with no devices and no interrupts until the function returns. Then compare each candidate's twin with the original's twin. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/kvm.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
struct state { struct kvm_regs r; struct kvm_sregs s; struct kvm_fpu f; uint64_t kgs; } st;
struct twin { uint8_t *mem; struct kvm_regs r; double us, cold, setup; int why, vm, cpu; size_t rs; struct kvm_run *run; int patched; long own; uint8_t *mine; };
static size_t size; static int kvm; static uint64_t page, off, ret; static struct kvm_cpuid2 *id;
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e6 + t.tv_nsec / 1e3; }
static void die(const char *w) { perror(w); exit(1); }
static void nop(int s) { (void)s; }
static struct twin go(const char *ram, const char *code) {
  struct twin t = {0}; double a = now(); int fd = open(ram, O_RDONLY);
  t.mem = mmap(0, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_NORESERVE, fd, 0); close(fd); if (t.mem == MAP_FAILED) die("mmap");
  if (code) { uint8_t b[1024]; int c = open(code, O_RDONLY); ssize_t n = read(c, b, sizeof b); close(c); if (n <= 0 || n > 1000) die("candidate");
    memcpy(t.mem + page + 0x800, b, n); int32_t j = 0x800 - off - 5; t.mem[page + off] = 0xe9; memcpy(t.mem + page + off + 1, &j, 4); }
  int vm = ioctl(kvm, KVM_CREATE_VM, 0); if (vm < 0) die("vm"); ioctl(vm, KVM_SET_TSS_ADDR, 0xfffbd000);
  struct kvm_userspace_memory_region m = {.memory_size = size, .userspace_addr = (uint64_t)t.mem}; if (ioctl(vm, KVM_SET_USER_MEMORY_REGION, &m)) die("region");
  int cpu = ioctl(vm, KVM_CREATE_VCPU, 0); size_t rs = ioctl(kvm, KVM_GET_VCPU_MMAP_SIZE, 0); struct kvm_run *run = mmap(0, rs, PROT_READ | PROT_WRITE, MAP_SHARED, cpu, 0);
  if (ioctl(cpu, KVM_SET_CPUID2, id)) die("cpuid"); if (ioctl(cpu, KVM_SET_SREGS, &st.s)) die("sregs");
  struct kvm_xcrs x = {.nr_xcrs = 1, .xcrs = {{.xcr = 0, .value = 7}}}; if (ioctl(cpu, KVM_SET_XCRS, &x)) die("xcrs");
  if (ioctl(cpu, KVM_SET_FPU, &st.f)) die("fpu"); if (ioctl(cpu, KVM_SET_REGS, &st.r)) die("regs");
  struct { struct kvm_msrs h; struct kvm_msr_entry e[1]; } ms = {.h.nmsrs = 1, .e = {{.index = 0xc0000102, .data = st.kgs}}}; if (ioctl(cpu, KVM_SET_MSRS, &ms) != 1) die("msrs");
  struct kvm_guest_debug d = {.control = KVM_GUESTDBG_ENABLE | KVM_GUESTDBG_USE_HW_BP | KVM_GUESTDBG_BLOCKIRQ}; d.arch.debugreg[0] = ret; d.arch.debugreg[7] = 0x403; if (ioctl(cpu, KVM_SET_GUEST_DEBUG, &d)) die("debug");
  t.setup = now() - a; t.mine = calloc(size >> 12, 1); t.vm = vm; t.cpu = cpu; t.run = run; t.rs = rs; t.patched = code != 0; return t; }
static double once(struct twin *t) { struct itimerval w = {.it_value.tv_sec = 2}, z = {0}; setitimer(ITIMER_REAL, &w, 0); double b = now();
  do { int e = ioctl(t->cpu, KVM_RUN, 0); if (e) { t->why = -errno; break; } t->why = t->run->exit_reason; if (t->why == KVM_EXIT_DEBUG) ioctl(t->cpu, KVM_GET_REGS, &t->r); }
  while (t->why == KVM_EXIT_DEBUG && t->r.rsp <= st.r.rsp && t->r.rip == ret);
  double u = now() - b; setitimer(ITIMER_REAL, &z, 0); return u; }
static void written(struct twin *t) { static uint64_t *v; static int p = -1; if (!v) v = malloc(size >> 9), p = open("/proc/self/pagemap", O_RDONLY);
  if (pread(p, v, size >> 9, (uint64_t)t->mem >> 9) != (ssize_t)(size >> 9)) die("pagemap"); t->own = 0;
  for (size_t i = 0; i < size >> 12; i++) if ((v[i] >> 63 & 1 && !(v[i] >> 61 & 1)) || v[i] >> 62 & 1) t->mine[i] = 1, t->own++; }
/* The verdict comes from this first run only: the twin is exactly the live machine. */
static void judge(struct twin *t) { t->cold = once(t); ioctl(t->cpu, KVM_GET_REGS, &t->r); written(t); }
/* Speed only: put back what the run wrote and run again, now that every page is in place. The processor still remembers address
   translations from the last run, so the memory a repeat leaves behind must not be compared. */
static void speed(struct twin *t, const uint8_t *was) { for (int k = 0; k < 4 && t->why == KVM_EXIT_DEBUG; k++) {
    for (size_t i = 0; i < size >> 12; i++) if (t->mine[i] && !(t->patched && i == page >> 12)) memcpy(t->mem + (i << 12), was + (i << 12), 4096);
    ioctl(t->cpu, KVM_SET_SREGS, &st.s); ioctl(t->cpu, KVM_SET_FPU, &st.f); ioctl(t->cpu, KVM_SET_REGS, &st.r);
    double u = once(t); if (!k || u < t->us) t->us = u; written(t); } }
static void end(struct twin *t) { munmap(t->run, t->rs); close(t->cpu); close(t->vm); munmap(t->mem, size); free(t->mine); }
/* where a guest user address points, or -1 */
static int64_t walk(struct twin *t, uint64_t va) { uint64_t p = st.s.cr3 & 0xffffffffff000ull;
  for (int s = 39; s >= 12; s -= 9) { if (p >= size) return -1; uint64_t e = *(uint64_t *)(t->mem + p + (va >> s & 511) * 8); if (!(e & 1)) return -1;
    if (s == 12 || (s < 39 && e >> 7 & 1)) { uint64_t m = (1ull << s) - 1; return ((e & 0xffffffffff000ull & ~m) | (va & m)) & ~0xfffull; } p = e & 0xffffffffff000ull; } return -1; }
static long bytes, dead, pages; static uint64_t first;
static void leaf(struct twin *a, struct twin *b, uint64_t va) { static uint8_t zero[4096]; int64_t x = walk(a, va), y = walk(b, va); if (x < 0 && y < 0) return;
  if ((x >= 0 && (size_t)x >= size) || (y >= 0 && (size_t)y >= size)) return; if (x == y && !a->mine[x >> 12] && !b->mine[y >> 12]) return;
  if (va == (st.r.rip & ~0xfffull)) return; /* the code we changed on purpose */
  uint8_t *p = x < 0 ? zero : a->mem + x, *q = y < 0 ? zero : b->mem + y; pages++; if (!memcmp(p, q, 4096)) return;
  for (int i = 0; i < 4096; i++) if (p[i] != q[i]) { uint64_t at = va + i; if (at < a->r.rsp && at > a->r.rsp - (1 << 20)) dead++; else { if (!bytes++) first = at; } } }
static void tree(struct twin *a, struct twin *b, uint64_t pa, uint64_t pb, uint64_t va, int s) { /* visit user addresses present in either twin */
  for (int i = 0; i < (s == 39 ? 256 : 512); i++) { uint64_t e = pa < size ? ((uint64_t *)(a->mem + pa))[i] : 0, f = pb < size ? ((uint64_t *)(b->mem + pb))[i] : 0; if (!((e | f) & 1)) continue; uint64_t v = va | (uint64_t)i << s;
    if (s == 12) { leaf(a, b, v); continue; } if (s < 39 && ((e | f) >> 7 & 1)) { for (uint64_t o = 0; o < 1ull << s; o += 4096) leaf(a, b, v + o); continue; }
    tree(a, b, e & 1 ? e & 0xffffffffff000ull : ~0ull, f & 1 ? f & 0xffffffffff000ull : ~0ull, v, s - 9); } }
int main(int c, char **v) {
  struct stat q; if (stat(v[1], &q)) die("ram"); size = q.st_size; int fd = open(v[2], O_RDONLY); if (read(fd, &st, sizeof st) != sizeof st) die("state");
  ret = strtoull(v[3], 0, 0); off = st.r.rip & 4095;
  { int m = open(v[1], O_RDONLY); struct twin live = {.mem = mmap(0, size, PROT_READ, MAP_SHARED, m, 0)}; int64_t at = walk(&live, st.r.rip); if (at < 0) { printf("{\"runs\":[]}\n"); return 0; } page = at; munmap(live.mem, size); close(m); } struct sigaction sa = {.sa_handler = nop}; sigaction(SIGALRM, &sa, 0);
  if ((kvm = open("/dev/kvm", O_RDWR)) < 0) die("kvm"); id = calloc(1, sizeof *id + 256 * sizeof id->entries[0]); id->nent = 256; if (ioctl(kvm, KVM_GET_SUPPORTED_CPUID, id)) die("supported");
  struct twin o = go(v[1], 0); judge(&o); printf("{\"runs\":[");
  int rf = open(v[1], O_RDONLY); const uint8_t *was = mmap(0, size, PROT_READ, MAP_SHARED, rf, 0);
  for (int i = 4; i < c; i++) { struct twin t = go(v[1], strcmp(v[i], "-") ? v[i] : 0); judge(&t); double k = now(); bytes = dead = pages = 0; first = 0;
    int done = o.why == KVM_EXIT_DEBUG && t.why == KVM_EXIT_DEBUG && o.r.rip == ret && t.r.rip == ret; long kernel = 0;
    if (done) { tree(&o, &t, st.s.cr3 & 0xffffffffff000ull, t.mem ? st.s.cr3 & 0xffffffffff000ull : 0, 0, 39); for (size_t j = 0; j < size >> 12; j++) if ((o.mine[j] || t.mine[j]) && memcmp(o.mem + (j << 12), t.mem + (j << 12), 4096)) kernel++; }
    int regs = o.r.rax != t.r.rax || o.r.rbx != t.r.rbx || o.r.rbp != t.r.rbp || o.r.rsp != t.r.rsp || o.r.r12 != t.r.r12 || o.r.r13 != t.r.r13 || o.r.r14 != t.r.r14 || o.r.r15 != t.r.r15 || ((o.r.rflags ^ t.r.rflags) & 0x400);
    k = now() - k; speed(&t, was);
    printf("%s{\"name\":\"%s\",\"finished\":%s,\"exits\":[%d,%d],\"registers_differ\":%s,\"live_bytes_differ\":%ld,\"first\":\"%#lx\",\"dead_stack_bytes\":%ld,\"pages_compared\":%ld,\"physical_pages_differ\":%ld,\"own_pages\":[%ld,%ld],\"new_us\":%.1f,\"cold_us\":%.1f,\"setup_us\":%.0f,\"compare_us\":%.0f}",
      i > 4 ? "," : "", strrchr(v[i], '/') ? strrchr(v[i], '/') + 1 : v[i], done ? "true" : "false", o.why, t.why, regs ? "true" : "false", bytes, first, dead, pages, kernel, o.own, t.own, t.us, t.cold, t.setup, k);
    end(&t); }
  speed(&o, was); printf("],\"old_us\":%.1f,\"old_cold_us\":%.1f}\n", o.us, o.cold); return 0; }
