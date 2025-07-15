//! Memory mapping backends.

use core::ops::Deref;

use ::alloc::vec::Vec;
use axerrno::{LinuxError, LinuxResult};
use axhal::paging::{MappingFlags, PageSize, PageTable};
use enum_dispatch::enum_dispatch;
use memory_addr::{PhysAddr, VirtAddr, VirtAddrRange};
use memory_set::MappingBackend;

mod alloc;
mod linear;
mod shared;

#[allow(unused_imports)]
pub(crate) use alloc::{alloc_frame, dealloc_frame};

use crate::{
    backend::{alloc::AllocBackend, linear::LinearBackend, shared::SharedBackend},
    page_iter_wrapper::PageIterWrapper,
};

pub struct SharedPages {
    pub phys_pages: Vec<PhysAddr>,
    pub align: PageSize,
}

impl Deref for SharedPages {
    type Target = [PhysAddr];

    fn deref(&self) -> &Self::Target {
        &self.phys_pages
    }
}

impl Drop for SharedPages {
    fn drop(&mut self) {
        for frame in &self.phys_pages {
            alloc::dealloc_frame(*frame, self.align);
        }
    }
}

fn pages_in(range: VirtAddrRange, align: PageSize) -> LinuxResult<PageIterWrapper> {
    PageIterWrapper::new(range.start, range.end, align).ok_or(LinuxError::EINVAL)
}

#[enum_dispatch]
pub trait BackendOps {
    /// Returns the alignment of the backend.
    fn align(&self) -> PageSize;

    /// Map a memory region.
    fn map(&self, range: VirtAddrRange, flags: MappingFlags, pt: &mut PageTable)
    -> LinuxResult<()>;

    /// Unmap a memory region.
    fn unmap(&self, range: VirtAddrRange, pt: &mut PageTable) -> LinuxResult<()>;

    /// Populate a memory region.
    fn populate(
        &self,
        _range: VirtAddrRange,
        _flags: MappingFlags,
        _pt: &mut PageTable,
    ) -> LinuxResult<()> {
        Ok(())
    }

    /// Clone data (if necessay) into the new address space.
    fn clone_data(
        &self,
        _range: VirtAddrRange,
        _flags: MappingFlags,
        _old_pt: &PageTable,
        _new_pt: &mut PageTable,
    ) -> LinuxResult<()> {
        Ok(())
    }

    /// Handle page faults for the backend.
    fn handle_page_fault(
        &self,
        _vaddr: VirtAddr,
        _flags: MappingFlags,
        _pt: &mut PageTable,
    ) -> LinuxResult<bool> {
        Ok(false)
    }
}

/// Memory mapping backend.
#[derive(Clone, Debug)]
#[enum_dispatch(BackendOps)]
pub enum Backend {
    Linear(LinearBackend),
    Alloc(AllocBackend),
    Shared(SharedBackend),
}

impl MappingBackend for Backend {
    type Addr = VirtAddr;
    type Flags = MappingFlags;
    type PageTable = PageTable;

    fn map(&self, start: VirtAddr, size: usize, flags: MappingFlags, pt: &mut PageTable) -> bool {
        let range = VirtAddrRange::from_start_size(start, size);
        if let Err(err) = BackendOps::map(self, range, flags, pt) {
            warn!("Failewd to map area: {:?}", err);
            false
        } else {
            true
        }
    }

    fn unmap(&self, start: VirtAddr, size: usize, pt: &mut PageTable) -> bool {
        let range = VirtAddrRange::from_start_size(start, size);
        if let Err(err) = BackendOps::unmap(self, range, pt) {
            warn!("Failed to unmap area: {:?}", err);
            false
        } else {
            true
        }
    }

    fn protect(
        &self,
        start: Self::Addr,
        size: usize,
        new_flags: Self::Flags,
        page_table: &mut Self::PageTable,
    ) -> bool {
        page_table
            .protect_region(start, size, new_flags, true, true)
            .map(|tlb| tlb.ignore())
            .is_ok()
    }
}
