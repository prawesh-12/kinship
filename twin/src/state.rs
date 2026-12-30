//! CPU state captured at function entry, stored as raw KVM struct bytes.

use anyhow::{Context, bail};
use kvm_bindings::{kvm_cpuid_entry2, kvm_fpu, kvm_regs, kvm_sregs, kvm_xcrs, kvm_xsave};
use serde::{Deserialize, Serialize};
use zerocopy::FromBytes;

pub const REGS_LEN: usize = size_of::<kvm_regs>();
pub const SREGS_LEN: usize = size_of::<kvm_sregs>();
pub const FPU_LEN: usize = size_of::<kvm_fpu>();
pub const CPUID_ENTRY_LEN: usize = size_of::<kvm_cpuid_entry2>();

/// MSR index for `IA32_KERNEL_GS_BASE`.
pub const MSR_KERNEL_GS_BASE: u32 = 0xc000_0102;

/// Vector/floating-point state: virtax provides `Xsave`, the QEMU lab provides `Fpu`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Vector {
    Xsave(Vec<u8>),
    Fpu(Vec<u8>),
}

/// One processor's architectural state at the moment a call is caught.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub regs: Vec<u8>,
    pub sregs: Vec<u8>,
    pub vector: Vector,
    pub xcrs: Vec<u8>,
    pub cpuid: Vec<Vec<u8>>,
    pub msrs: Vec<(u32, u64)>,
}

impl State {
    /// Parse the binary lab state file: `kvm_regs`, `kvm_sregs`, `kvm_fpu`, and 8-byte `kgs`.
    pub fn from_lab(bytes: &[u8]) -> anyhow::Result<Self> {
        let expected = REGS_LEN + SREGS_LEN + FPU_LEN + 8;
        if bytes.len() != expected {
            bail!(
                "lab state file has {} bytes, expected {expected} (regs={REGS_LEN}, sregs={SREGS_LEN}, fpu={FPU_LEN}, kgs=8)",
                bytes.len()
            );
        }

        let mut pos = 0;
        let regs = bytes[pos..pos + REGS_LEN].to_vec();
        pos += REGS_LEN;

        let sregs = bytes[pos..pos + SREGS_LEN].to_vec();
        pos += SREGS_LEN;

        let fpu = bytes[pos..pos + FPU_LEN].to_vec();
        pos += FPU_LEN;

        let kgs = u64::from_le_bytes(
            bytes[pos..pos + 8]
                .try_into()
                .context("reading kernel gs base")?,
        );

        Ok(Self {
            regs,
            sregs,
            vector: Vector::Fpu(fpu),
            xcrs: Vec::new(),
            cpuid: Vec::new(),
            msrs: vec![(MSR_KERNEL_GS_BASE, kgs)],
        })
    }

    /// The same state with different general registers.
    pub fn with_regs(&self, regs: &kvm_regs) -> Self {
        // SAFETY: `kvm_regs` is a plain C struct without padding, read as bytes.
        let bytes = unsafe { std::slice::from_raw_parts((regs as *const kvm_regs).cast::<u8>(), size_of::<kvm_regs>()) };
        Self { regs: bytes.to_vec(), ..self.clone() }
    }

    pub fn regs(&self) -> anyhow::Result<kvm_regs> {
        kvm_regs::read_from_bytes(&self.regs)
            .map_err(|_| anyhow::anyhow!("invalid kvm_regs bytes (len={})", self.regs.len()))
    }

    pub fn sregs(&self) -> anyhow::Result<kvm_sregs> {
        kvm_sregs::read_from_bytes(&self.sregs)
            .map_err(|_| anyhow::anyhow!("invalid kvm_sregs bytes (len={})", self.sregs.len()))
    }

    pub fn fpu(&self) -> anyhow::Result<Option<kvm_fpu>> {
        match &self.vector {
            Vector::Fpu(bytes) => {
                if bytes.len() != FPU_LEN {
                    bail!("invalid kvm_fpu bytes (len={}, expected {FPU_LEN})", bytes.len());
                }
                // SAFETY: `bytes.len() == size_of::<kvm_fpu>()`, and `kvm_fpu` is a plain C struct.
                let fpu = unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<kvm_fpu>()) };
                Ok(Some(fpu))
            }
            Vector::Xsave(_) => Ok(None),
        }
    }

    pub fn xsave(&self) -> anyhow::Result<Option<kvm_xsave>> {
        match &self.vector {
            Vector::Xsave(bytes) => {
                let xsave = kvm_xsave::read_from_bytes(bytes)
                    .map_err(|_| anyhow::anyhow!("invalid kvm_xsave bytes (len={})", bytes.len()))?;
                Ok(Some(xsave))
            }
            Vector::Fpu(_) => Ok(None),
        }
    }

    pub fn xcrs(&self) -> anyhow::Result<Option<kvm_xcrs>> {
        if self.xcrs.is_empty() {
            return Ok(None);
        }
        let xcrs = kvm_xcrs::read_from_bytes(&self.xcrs)
            .map_err(|_| anyhow::anyhow!("invalid kvm_xcrs bytes (len={})", self.xcrs.len()))?;
        Ok(Some(xcrs))
    }

    pub fn cpuid_entries(&self) -> anyhow::Result<Vec<kvm_cpuid_entry2>> {
        self.cpuid
            .iter()
            .map(|bytes| {
                kvm_cpuid_entry2::read_from_bytes(bytes).map_err(|_| {
                    anyhow::anyhow!("invalid kvm_cpuid_entry2 bytes (len={})", bytes.len())
                })
            })
            .collect()
    }
}
