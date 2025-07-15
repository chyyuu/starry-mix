use alloc::sync::Arc;
use core::fmt;

use axerrno::LinuxResult;
use axhal::paging::{MappingFlags, PageSize, PageTable};
use memory_addr::{MemoryAddr, PhysAddr, VirtAddr, VirtAddrRange};

use super::{Backend, SharedPages, alloc::alloc_frame};
use crate::backend::{BackendOps, pages_in};

fn divide_align(size: usize, align: PageSize) -> usize {
    size >> (align as usize).trailing_zeros()
}

#[derive(Clone)]
pub struct SharedBackend {
    start: VirtAddr,
    pages: Arc<SharedPages>,
}
impl SharedBackend {
    pub fn pages(&self) -> &Arc<SharedPages> {
        &self.pages
    }

    fn pages_starting_from(&self, start: VirtAddr) -> &[PhysAddr] {
        debug_assert!(start.is_aligned(self.pages.align));
        let start_index = divide_align(start - self.start, self.pages.align);
        &self.pages[start_index..]
    }
}

impl BackendOps for SharedBackend {
    fn align(&self) -> PageSize {
        self.pages.align
    }

    fn map(
        &self,
        range: VirtAddrRange,
        flags: MappingFlags,
        pt: &mut PageTable,
    ) -> LinuxResult<()> {
        debug!("map_shared: {:?} {:?}", range, flags);
        for (vaddr, paddr) in
            pages_in(range, self.pages.align)?.zip(self.pages_starting_from(range.start))
        {
            pt.map(vaddr, *paddr, self.pages.align, flags)
                .unwrap()
                .flush();
        }
        Ok(())
    }

    fn unmap(&self, range: VirtAddrRange, pt: &mut PageTable) -> LinuxResult<()> {
        debug!("unmap_shared: {:?}", range);
        for vaddr in pages_in(range, self.pages.align)? {
            let (_, _, tlb) = pt.unmap(vaddr).unwrap();
            tlb.flush();
        }
        Ok(())
    }
}

impl Backend {
    pub fn new_shared(
        start: VirtAddr,
        size: usize,
        source: Option<Arc<SharedPages>>,
        align: PageSize,
    ) -> LinuxResult<Self> {
        let pages = if let Some(source) = source {
            assert_eq!(source.align, align);
            assert_eq!(source.len(), divide_align(size, align));
            source
        } else {
            Arc::new(SharedPages {
                phys_pages: pages_in(VirtAddrRange::from_start_size(start, size), align)?
                    .map(|_| alloc_frame(true, align))
                    .collect::<LinuxResult<_>>()?,
                align,
            })
        };
        Ok(Self::Shared(SharedBackend { start, pages }))
    }
}

impl fmt::Debug for SharedBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedBackend").finish()
    }
}
