//! KVM single-vCPU runner for executing one function call inside a private twin.

use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use kvm_bindings::{
    KVM_GUESTDBG_BLOCKIRQ, KVM_GUESTDBG_ENABLE, KVM_GUESTDBG_SINGLESTEP, KVM_GUESTDBG_USE_HW_BP,
    KVM_MAX_CPUID_ENTRIES, Msrs, kvm_guest_debug, kvm_msr_entry, kvm_regs, kvm_userspace_memory_region,
    kvm_xcrs,
};
use kvm_ioctls::{Kvm, VcpuExit, VcpuFd, VmFd};

use crate::memory::{Memory, OnDemand};
use crate::pages::{PAGE_SIZE, Put, Tape, apply_puts};
use crate::state::State;

/// Maximum guest memory accepted by the twin runner (3 GiB, avoids PCI hole).
const MAX_GUEST_MEMORY: u64 = 3 * 1024 * 1024 * 1024;

/// Allowed MSRs copied from the source state.
/// Explicitly excludes KVM clock MSRs (`0x4b564d*`), TSC, and APIC MSRs.
const ALLOWED_MSRS: &[u32] = &[
    0x174, 0x175, 0x176, 0x277, 0xc000_0081, 0xc000_0082, 0xc000_0083, 0xc000_0084, 0xc000_0102,
    0xc000_0103, 0x1a0, 0xda0,
];

/// Signal used to interrupt a running vCPU thread at timeout or missing page.
fn kick_signal() -> libc::c_int {
    libc::SIGRTMIN() + 5
}

extern "C" fn nop_handler(_sig: libc::c_int) {}

fn install_kick_handler() {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    // SAFETY: registering an empty async-signal-safe handler with sigaction.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = nop_handler as *const () as usize;
        libc::sigemptyset(&mut sa.sa_mask);
        sa.sa_flags = 0;
        libc::sigaction(kick_signal(), &sa, std::ptr::null_mut());
    }
}

/// The shortest loop time to measure. It is far longer than the variation in the time it takes to enter a twin.
const LOOP_TIME: Duration = Duration::from_micros(500);

pub struct Limits {
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(2),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Stop {
    Returned,
    Time,
    Device(String),
    Missing(u64),
    Crashed(String),
}

#[derive(Debug, Clone)]
pub struct Ran {
    pub stop: Stop,
    pub regs: kvm_regs,
    /// `(fcw, mxcsr)` control words after execution.
    pub control: (u16, u32),
    pub elapsed: Duration,
}

/// Read the 8-byte return address at `rsp` using `read_page`.
pub fn read_return_address(
    rsp: u64,
    cr3: u64,
    cr4: u64,
    mut read_page: impl FnMut(u64) -> Option<crate::pages::Page>,
) -> Option<u64> {
    let pfn = crate::walk::translate(&mut read_page, cr3, cr4, rsp)?;
    let page = read_page(pfn)?;
    let off = (rsp as usize) & (PAGE_SIZE - 1);
    if off + 8 > PAGE_SIZE {
        let next_pfn = crate::walk::translate(&mut read_page, cr3, cr4, rsp + 8)?;
        let next_page = read_page(next_pfn)?;
        let mut buf = [0u8; 8];
        let first = PAGE_SIZE - off;
        buf[..first].copy_from_slice(&page[off..]);
        buf[first..].copy_from_slice(&next_page[..8 - first]);
        return Some(u64::from_le_bytes(buf));
    }
    Some(u64::from_le_bytes(
        page[off..off + 8].try_into().unwrap_or([0; 8]),
    ))
}

fn build_debug_bp(bp_addr: u64) -> kvm_guest_debug {
    let mut dbg = kvm_guest_debug {
        control: KVM_GUESTDBG_ENABLE | KVM_GUESTDBG_USE_HW_BP | KVM_GUESTDBG_BLOCKIRQ,
        ..Default::default()
    };
    dbg.arch.debugreg[0] = bp_addr;
    dbg.arch.debugreg[7] = 0x403;
    dbg
}

fn build_debug_step() -> kvm_guest_debug {
    kvm_guest_debug {
        control: KVM_GUESTDBG_ENABLE | KVM_GUESTDBG_SINGLESTEP | KVM_GUESTDBG_BLOCKIRQ,
        ..Default::default()
    }
}

pub fn create_vm_and_vcpu(
    kvm: &Kvm,
    mem: &dyn Memory,
    state: &State,
    return_address: u64,
) -> anyhow::Result<(VmFd, VcpuFd)> {
    if mem.size() > MAX_GUEST_MEMORY {
        bail!(
            "guest memory {} bytes exceeds 3 GiB limit",
            mem.size()
        );
    }

    let vm = kvm.create_vm().context("KVM_CREATE_VM")?;
    vm.set_tss_address(0xfffb_d000).context("KVM_SET_TSS_ADDR")?;

    let region = kvm_userspace_memory_region {
        slot: 0,
        flags: 0,
        guest_phys_addr: 0,
        memory_size: mem.size(),
        userspace_addr: mem.address() as u64,
    };
    // SAFETY: `mem` outlives the VM (callers drop VM before Memory).
    unsafe {
        vm.set_user_memory_region(region)
            .context("KVM_SET_USER_MEMORY_REGION")?;
    }

    let vcpu = vm.create_vcpu(0).context("KVM_CREATE_VCPU")?;

    // 1. CPUID
    let entries = state.cpuid_entries()?;
    if entries.is_empty() {
        let supported = kvm
            .get_supported_cpuid(KVM_MAX_CPUID_ENTRIES)
            .context("KVM_GET_SUPPORTED_CPUID")?;
        vcpu.set_cpuid2(&supported).context("KVM_SET_CPUID2")?;
    } else {
        let cpuid = kvm_bindings::CpuId::from_entries(&entries)
            .context("building CpuId from state entries")?;
        vcpu.set_cpuid2(&cpuid).context("KVM_SET_CPUID2")?;
    }

    // 2. Sregs (clear interrupt_bitmap)
    let mut sregs = state.sregs()?;
    sregs.interrupt_bitmap = [0; 4];
    vcpu.set_sregs(&sregs).context("KVM_SET_SREGS")?;

    // 3. XCRs
    if let Some(xcrs) = state.xcrs()? {
        vcpu.set_xcrs(&xcrs).context("KVM_SET_XCRS")?;
    } else {
        let mut xcrs = kvm_xcrs::default();
        xcrs.nr_xcrs = 1;
        xcrs.xcrs[0].xcr = 0;
        xcrs.xcrs[0].value = 7;
        vcpu.set_xcrs(&xcrs).context("KVM_SET_XCRS default")?;
    }

    // 4. Vector / FPU state
    if let Some(xsave) = state.xsave()? {
        // SAFETY: xsave bytes originate from KVM_GET_XSAVE of the same CPU family.
        unsafe { vcpu.set_xsave(&xsave).context("KVM_SET_XSAVE")? };
    } else if let Some(fpu) = state.fpu()? {
        vcpu.set_fpu(&fpu).context("KVM_SET_FPU")?;
    }

    // 5. General registers
    let regs = state.regs()?;
    vcpu.set_regs(&regs).context("KVM_SET_REGS")?;

    // 6. Filtered MSRs (set individually, ignoring host refusals)
    for &(index, data) in &state.msrs {
        if !ALLOWED_MSRS.contains(&index) {
            continue;
        }
        if let Ok(msrs) = Msrs::from_entries(&[kvm_msr_entry {
            index,
            data,
            ..Default::default()
        }]) {
            let _ = vcpu.set_msrs(&msrs);
        }
    }

    // 7. Hardware breakpoint at return address
    let debug = build_debug_bp(return_address);
    vcpu.set_guest_debug(&debug)
        .context("KVM_SET_GUEST_DEBUG")?;

    Ok((vm, vcpu))
}

fn read_control_words(vcpu: &VcpuFd) -> (u16, u32) {
    if let Ok(fpu) = vcpu.get_fpu() {
        return (fpu.fcw, fpu.mxcsr);
    }
    (0, 0)
}

/// `below`: the return address counts only while the stack pointer is above this value. Otherwise a recursive call
/// would look like the end of the call.
fn run_vcpu_loop(
    vcpu: &mut VcpuFd,
    below: u64,
    return_address: u64,
    deadline: Instant,
) -> (Stop, kvm_regs, (u16, u32)) {
    let mut stepping = false;
    loop {
        if Instant::now() >= deadline {
            let regs = vcpu.get_regs().unwrap_or_default();
            let ctl = read_control_words(vcpu);
            return (Stop::Time, regs, ctl);
        }

        match vcpu.run() {
            Ok(VcpuExit::Debug(_)) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                if stepping {
                    stepping = false;
                    let _ = vcpu.set_guest_debug(&build_debug_bp(return_address));
                    continue;
                }
                if regs.rip == return_address && regs.rsp > below {
                    let ctl = read_control_words(vcpu);
                    return (Stop::Returned, regs, ctl);
                }
                if regs.rip == return_address {
                    // Recursive call hit the return breakpoint; single-step over it.
                    stepping = true;
                    let _ = vcpu.set_guest_debug(&build_debug_step());
                    continue;
                }
                let ctl = read_control_words(vcpu);
                return (
                    Stop::Crashed(format!("unexpected debug exit at {:#x}", regs.rip)),
                    regs,
                    ctl,
                );
            }
            Ok(VcpuExit::MmioRead(addr, _)) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Device(format!("MMIO read at {addr:#x}")),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(VcpuExit::MmioWrite(addr, _)) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Device(format!("MMIO write at {addr:#x}")),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(VcpuExit::IoIn(port, _)) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Device(format!("IO in port {port:#x}")),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(VcpuExit::IoOut(port, _)) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Device(format!("IO out port {port:#x}")),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(VcpuExit::Hypercall(_)) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Device("hypercall".to_string()),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(VcpuExit::Hlt) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Device("it waited for an interrupt (hlt)".to_string()),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(VcpuExit::Shutdown) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Crashed("triple fault (shutdown)".to_string()),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(VcpuExit::InternalError) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Crashed("KVM internal error".to_string()),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(VcpuExit::FailEntry(reason, _)) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Crashed(format!("VM entry failed ({reason:#x})")),
                    regs,
                    read_control_words(vcpu),
                );
            }
            Ok(other) => {
                let desc = format!("unexpected exit: {other:?}");
                let regs = vcpu.get_regs().unwrap_or_default();
                return (Stop::Device(desc), regs, read_control_words(vcpu));
            }
            Err(err) if err.errno() == libc::EINTR => {
                if Instant::now() >= deadline {
                    let regs = vcpu.get_regs().unwrap_or_default();
                    return (Stop::Time, regs, read_control_words(vcpu));
                }
            }
            Err(err) => {
                let regs = vcpu.get_regs().unwrap_or_default();
                return (
                    Stop::Crashed(format!("KVM_RUN failed: {err}")),
                    regs,
                    read_control_words(vcpu),
                );
            }
        }
    }
}

fn make_done_pipe() -> anyhow::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: valid 2-element array passed to pipe2.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(std::io::Error::last_os_error()).context("pipe2");
    }
    // SAFETY: pipe2 returned two valid unique file descriptors.
    unsafe { Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))) }
}

/// Execute one call in a `Mapped` twin with a wall-clock timeout.
pub fn run_mapped(
    kvm: &Kvm,
    mem: &dyn Memory,
    state: &State,
    return_address: u64,
    limits: &Limits,
) -> anyhow::Result<Ran> {
    install_kick_handler();
    let start_rsp = state.regs()?.rsp;
    let (_vm, mut vcpu) = create_vm_and_vcpu(kvm, mem, state, return_address)?;
    let (done_r, done_w) = make_done_pipe()?;

    let start = Instant::now();
    let deadline = start + limits.time;

    let vcpu_tid = AtomicUsize::new(0);
    let mut result = None;
    std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            // SAFETY: pthread_self returns the calling thread's valid pthread_t.
            vcpu_tid.store(unsafe { libc::pthread_self() } as usize, Ordering::Release);
            let out = run_vcpu_loop(&mut vcpu, start_rsp, return_address, deadline);
            let byte = [1u8];
            // SAFETY: valid fd written with 1 byte.
            unsafe { libc::write(done_w.as_raw_fd(), byte.as_ptr().cast(), 1) };
            out
        });

        let mut pfd = libc::pollfd {
            fd: done_r.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout_ms = limits.time.as_millis().min(i32::MAX as u128) as libc::c_int;
        // SAFETY: valid pollfd slice of length 1.
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc == 0 {
            let tid = vcpu_tid.load(Ordering::Acquire);
            if tid != 0 {
                // SAFETY: `tid` is the live scoped vCPU thread's pthread_t.
                unsafe { libc::pthread_kill(tid as libc::pthread_t, kick_signal()) };
            }
        }
        result = handle.join().ok();
    });

    let elapsed = start.elapsed();
    let (stop, regs, control) =
        result.unwrap_or_else(|| (Stop::Crashed("vCPU thread panicked".into()), kvm_regs::default(), (0, 0)));
    Ok(Ran {
        stop,
        regs,
        control,
        elapsed,
    })
}

/// Execute one call in an `OnDemand` (userfaultfd) twin, serving pages from `tape`.
pub fn run_on_demand(
    kvm: &Kvm,
    mem: &mut OnDemand,
    state: &State,
    return_address: u64,
    tape: &mut Tape<'_>,
    puts: &[Put],
    limits: &Limits,
) -> anyhow::Result<Ran> {
    let below = state.regs()?.rsp;
    run_on_demand_above(kvm, mem, state, return_address, below, tape, puts, limits)
}

/// Runs the twin's vCPU in its own thread with `drive` and supplies each page when it is first used. Also returns the
/// first page that was not available.
#[allow(clippy::too_many_arguments)]
fn drive_on_demand<T: Send>(
    kvm: &Kvm,
    mem: &mut OnDemand,
    state: &State,
    return_address: u64,
    tape: &mut Tape<'_>,
    puts: &[Put],
    limits: &Limits,
    drive: impl FnOnce(&mut VcpuFd, Instant) -> T + Send,
) -> anyhow::Result<(Option<T>, Option<u64>, Duration)> {
    install_kick_handler();
    let (_vm, mut vcpu) = create_vm_and_vcpu(kvm, mem, state, return_address)?;
    let (done_r, done_w) = make_done_pipe()?;

    let start = Instant::now();
    let deadline = start + limits.time;
    let base_addr = mem.address() as u64;
    let uffd_fd = mem.uffd().as_raw_fd();
    let done_fd = done_r.as_raw_fd();

    let vcpu_tid = AtomicUsize::new(0);
    let mut missing_page: Option<u64> = None;
    let mut kicked = false;
    let mut result = None;

    let kick = |tid_cell: &AtomicUsize| {
        let tid = tid_cell.load(Ordering::Acquire);
        if tid != 0 {
            // SAFETY: `tid` is the live scoped vCPU thread's pthread_t.
            unsafe { libc::pthread_kill(tid as libc::pthread_t, kick_signal()) };
        }
    };

    std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            // SAFETY: pthread_self returns the calling thread's valid pthread_t.
            vcpu_tid.store(unsafe { libc::pthread_self() } as usize, Ordering::Release);
            let out = drive(&mut vcpu, deadline);
            let byte = [1u8];
            // SAFETY: valid fd written with 1 byte.
            unsafe { libc::write(done_w.as_raw_fd(), byte.as_ptr().cast(), 1) };
            out
        });

        let mut pfds = [
            libc::pollfd {
                fd: uffd_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: done_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];

        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as libc::c_int;
            // SAFETY: valid pollfd array of length 2.
            let rc = unsafe { libc::poll(pfds.as_mut_ptr(), 2, timeout_ms) };
            if rc < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if rc == 0 && !kicked {
                kicked = true;
                kick(&vcpu_tid);
            }
            if pfds[0].revents & libc::POLLIN != 0 {
                while let Ok(Some(event)) = mem.uffd().read_event() {
                    if let userfaultfd::Event::Pagefault { addr, .. } = event {
                        let page_num = ((addr as u64).saturating_sub(base_addr)) / PAGE_SIZE as u64;
                        match tape.copy_page(page_num) {
                            Ok(Some(mut page)) => {
                                apply_puts(page_num, &mut page, puts);
                                let _ = mem.supply(page_num, &page);
                            }
                            Ok(None) | Err(_) => {
                                if missing_page.is_none() {
                                    missing_page = Some(page_num);
                                }
                                let zeros = [0u8; PAGE_SIZE];
                                let _ = mem.supply(page_num, &zeros);
                                if !kicked {
                                    kicked = true;
                                    kick(&vcpu_tid);
                                }
                            }
                        }
                    }
                }
            }
            if pfds[1].revents & libc::POLLIN != 0 {
                break;
            }
        }

        result = handle.join().ok();
    });

    Ok((result, missing_page, start.elapsed()))
}

/// Runs `state` in a twin until it reaches `return_address` with the stack pointer above `below`. Memory pages come
/// from `tape` when they are first used.
#[allow(clippy::too_many_arguments)]
pub fn run_on_demand_above(
    kvm: &Kvm,
    mem: &mut OnDemand,
    state: &State,
    return_address: u64,
    below: u64,
    tape: &mut Tape<'_>,
    puts: &[Put],
    limits: &Limits,
) -> anyhow::Result<Ran> {
    let (ran, missing, elapsed) =
        drive_on_demand(kvm, mem, state, return_address, tape, puts, limits, |vcpu, deadline| {
            run_vcpu_loop(vcpu, below, return_address, deadline)
        })?;
    let (mut stop, regs, control) =
        ran.unwrap_or_else(|| (Stop::Crashed("vCPU thread panicked".into()), kvm_regs::default(), (0, 0)));
    if let Some(page) = missing {
        stop = Stop::Missing(page);
    }
    Ok(Ran { stop, regs, control, elapsed })
}

/// Measures a loop that starts at `state`, counts `rbp` down, and ends at `end`. Everything runs in one twin. The first
/// run loads the memory and is not counted. Returns nanoseconds per pass.
pub fn time_loop_on_demand(
    kvm: &Kvm,
    mem: &mut OnDemand,
    state: &State,
    end: u64,
    tape: &mut Tape<'_>,
    puts: &[Put],
    limits: &Limits,
) -> anyhow::Result<f64> {
    let first = state.regs()?;
    let below = first.rsp - 1;
    let (timed, missing, _) = drive_on_demand(kvm, mem, state, end, tape, puts, limits, |vcpu, deadline| {
        let mut run = |passes: u64| -> Result<Duration, Stop> {
            vcpu.set_regs(&kvm_regs { rbp: passes, ..first }).map_err(|why| Stop::Crashed(why.to_string()))?;
            let start = Instant::now();
            match run_vcpu_loop(vcpu, below, end, deadline).0 {
                Stop::Returned => Ok(start.elapsed()),
                other => Err(other),
            }
        };
        run(1)?;
        let mut one = run(1)?;
        let (mut passes, mut many) = (4, run(4)?);
        // The time to enter the twin varies by a few microseconds.
        while many.saturating_sub(one) < LOOP_TIME && passes < 1 << 24 {
            passes *= 4;
            many = run(passes)?;
        }
        for _ in 0..8 {
            one = one.min(run(1)?);
            many = many.min(run(passes)?);
        }
        Ok::<f64, Stop>(many.saturating_sub(one).as_nanos() as f64 / (passes - 1) as f64)
    })?;
    if let Some(page) = missing {
        bail!("the timing loop needs page {page}, which is missing");
    }
    match timed.context("the timing loop's vCPU thread stopped")? {
        Ok(nanoseconds) => Ok(nanoseconds),
        Err(stop) => bail!("the timing loop did not finish: {stop:?}"),
    }
}
