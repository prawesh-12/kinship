//! Twin guest memory backends: `Mapped` (private file mmap) and `OnDemand` (userfaultfd).

use std::collections::BTreeSet;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::os::unix::io::AsRawFd;
use std::ptr;

use anyhow::{Context, bail};
use userfaultfd::{Uffd, UffdBuilder};

use crate::pages::{PAGE_SIZE, Put};

/// Backing memory of one twin VM.
pub trait Memory {
    fn address(&self) -> *mut u8;
    fn size(&self) -> u64;
    /// Pages that may differ from the source: written (`Mapped`) or handed over (`OnDemand`).
    fn touched(&self) -> anyhow::Result<BTreeSet<u64>>;
    /// Read a copy of page `number` directly from this twin's memory.
    fn read_page(&self, number: u64) -> [u8; PAGE_SIZE] {
        let mut buf = [0u8; PAGE_SIZE];
        let offset = (number as usize) * PAGE_SIZE;
        if (offset + PAGE_SIZE) as u64 <= self.size() {
            // SAFETY: offset + PAGE_SIZE is within the mapped region owned by self.
            unsafe {
                ptr::copy_nonoverlapping(self.address().add(offset), buf.as_mut_ptr(), PAGE_SIZE);
            }
        }
        buf
    }
}

/// Copy-on-write `MAP_PRIVATE` mapping of a RAM file (used by the lab; requires no root).
pub struct Mapped {
    addr: *mut u8,
    size: u64,
}

impl Mapped {
    pub fn new(file: &File, size: u64, puts: &[Put]) -> anyhow::Result<Self> {
        // SAFETY: mapping a valid file descriptor with MAP_PRIVATE leaves the file unchanged.
        let addr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                size as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_NORESERVE,
                file.as_raw_fd(),
                0,
            )
        };
        if addr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error()).context("mmap RAM file");
        }
        let addr = addr.cast::<u8>();

        for put in puts {
            let start = (put.page as usize)
                .checked_mul(PAGE_SIZE)
                .and_then(|base| base.checked_add(put.offset))
                .context("Put offset overflow")?;
            let end = start
                .checked_add(put.bytes.len())
                .context("Put length overflow")?;
            if end as u64 > size {
                // SAFETY: unmap before returning error.
                unsafe { libc::munmap(addr.cast(), size as usize) };
                bail!("Put at page {} offset {} exceeds RAM size {}", put.page, put.offset, size);
            }
            // SAFETY: start..end lies inside the mapped region of `size` bytes.
            unsafe {
                ptr::copy_nonoverlapping(put.bytes.as_ptr(), addr.add(start), put.bytes.len());
            }
        }

        Ok(Self { addr, size })
    }
}

impl Memory for Mapped {
    fn address(&self) -> *mut u8 {
        self.addr
    }

    fn size(&self) -> u64 {
        self.size
    }

    fn touched(&self) -> anyhow::Result<BTreeSet<u64>> {
        let page_count = (self.size / PAGE_SIZE as u64) as usize;
        let mut entries = vec![0u8; page_count * 8];
        let pagemap = File::open("/proc/self/pagemap").context("opening /proc/self/pagemap")?;
        let offset = (self.addr as u64 / PAGE_SIZE as u64) * 8;
        pagemap
            .read_exact_at(&mut entries, offset)
            .context("reading /proc/self/pagemap")?;

        let mut set = BTreeSet::new();
        for (idx, chunk) in entries.chunks_exact(8).enumerate() {
            let entry = u64::from_ne_bytes(chunk.try_into().unwrap_or([0; 8]));
            let present = (entry >> 63) & 1 == 1;
            let swapped = (entry >> 62) & 1 == 1;
            let file_page = (entry >> 61) & 1 == 1;
            // Touched when backed by anonymous RAM (CoW'd) or swapped out.
            if (present && !file_page) || swapped {
                set.insert(idx as u64);
            }
        }
        Ok(set)
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: `self.addr` was returned by `mmap` with length `self.size`.
        unsafe {
            libc::munmap(self.addr.cast(), self.size as usize);
        }
    }
}

/// Demand-paged anonymous memory backed by `userfaultfd` (requires root for kernel faults).
pub struct OnDemand {
    addr: *mut u8,
    size: u64,
    uffd: Uffd,
    pub handed_over: BTreeSet<u64>,
}

impl OnDemand {
    pub fn new(size: u64) -> anyhow::Result<Self> {
        let uffd = UffdBuilder::new()
            .close_on_exec(true)
            .non_blocking(true)
            .user_mode_only(false)
            .create()
            .context("creating userfaultfd (requires root or CAP_SYS_PTRACE)")?;

        // SAFETY: anonymous private mapping with MAP_NORESERVE does not allocate physical RAM.
        let addr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                size as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if addr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error()).context("mmap anonymous region");
        }

        if let Err(err) = uffd.register(addr, size as usize) {
            // SAFETY: unmap before returning error.
            unsafe { libc::munmap(addr, size as usize) };
            return Err(err).context("registering region with userfaultfd");
        }

        Ok(Self {
            addr: addr.cast(),
            size,
            uffd,
            handed_over: BTreeSet::new(),
        })
    }

    pub fn uffd(&self) -> &Uffd {
        &self.uffd
    }

    /// Supply a 4 KiB page for a pending page fault at `number`.
    /// Ignores `EEXIST` (page was already populated concurrently).
    pub fn supply(&mut self, number: u64, data: &[u8; PAGE_SIZE]) -> anyhow::Result<()> {
        let offset = (number as usize) * PAGE_SIZE;
        if (offset + PAGE_SIZE) as u64 > self.size {
            bail!("supply page {number} out of bounds (size={})", self.size);
        }
        // SAFETY: `offset..offset+PAGE_SIZE` lies within the registered mapping.
        let dst = unsafe { self.addr.add(offset) };
        // SAFETY: `data` is one page, and `dst` is one page of the mapping that is registered with `uffd`.
        match unsafe { self.uffd.copy(data.as_ptr().cast(), dst.cast(), PAGE_SIZE, true) } {
            Ok(_) => {
                self.handed_over.insert(number);
                Ok(())
            }
            Err(userfaultfd::Error::SystemError(err)) if err as i32 == libc::EEXIST => Ok(()),
            Err(err) => Err(err).with_context(|| format!("uffd.copy for page {number}")),
        }
    }
}

impl Memory for OnDemand {
    fn address(&self) -> *mut u8 {
        self.addr
    }

    fn size(&self) -> u64 {
        self.size
    }

    fn touched(&self) -> anyhow::Result<BTreeSet<u64>> {
        Ok(self.handed_over.clone())
    }
}

impl Drop for OnDemand {
    fn drop(&mut self) {
        // SAFETY: `self.addr` was returned by `mmap` with length `self.size`.
        unsafe {
            libc::munmap(self.addr.cast(), self.size as usize);
        }
    }
}
