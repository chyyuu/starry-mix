use axerrno::LinuxResult;
use axhal::paging::{MappingFlags, PageTable};
use memory_addr::{PhysAddr, PhysAddrRange, VirtAddr, VirtAddrRange};
use page_table_multiarch::PageSize;

use super::Backend;
use crate::backend::BackendOps;

/// Linear mapping backend.
///
/// The offset between the virtual address and the physical address is constant,
/// which is specified by `pa_va_offset`. For example, the virtual address
/// `vaddr` is mapped to the physical address `vaddr - pa_va_offset`.
#[derive(Clone, Debug)]
pub struct LinearBackend {
    /// `vaddr - paddr`.
    pa_va_offset: usize,
}
impl BackendOps for LinearBackend {
    fn align(&self) -> PageSize {
        PageSize::Size4K
    }

    fn map(
        &self,
        range: VirtAddrRange,
        flags: MappingFlags,
        pt: &mut PageTable,
    ) -> LinuxResult<()> {
        let va_to_pa = |va: VirtAddr| PhysAddr::from(va.as_usize().wrapping_sub(self.pa_va_offset));
        let pa_range = PhysAddrRange::from_start_size(va_to_pa(range.start), range.size());
        debug!("map_linear: {:?} -> {:?} {:?}", range, pa_range, flags);
        pt.map_region(range.start, va_to_pa, range.size(), flags, true, false)
            .unwrap()
            .ignore();
        Ok(())
    }

    fn unmap(&self, range: VirtAddrRange, pt: &mut PageTable) -> LinuxResult<()> {
        let va_to_pa = |va: VirtAddr| PhysAddr::from(va.as_usize().wrapping_sub(self.pa_va_offset));
        let pa_range = PhysAddrRange::from_start_size(va_to_pa(range.start), range.size());
        debug!("unmap_linear: {:?} -> {:?}", range, pa_range);
        pt.unmap_region(range.start, range.size(), true)
            .unwrap()
            .ignore();
        Ok(())
    }
}

impl Backend {
    pub fn new_linear(pa_va_offset: usize) -> Self {
        Self::Linear(LinearBackend { pa_va_offset })
    }
}
