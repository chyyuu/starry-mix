use allocator::AllocError;
use axalloc::{UsageKind, global_allocator};
use axerrno::{LinuxError, LinuxResult};
use axhal::{
    mem::{phys_to_virt, virt_to_phys},
    paging::{MappingFlags, PageSize, PageTable},
};
use memory_addr::{PhysAddr, VirtAddr, VirtAddrRange};
use page_table_multiarch::PagingError;

#[cfg(feature = "cow")]
use crate::frameinfo::frame_table;
use crate::{
    Backend,
    backend::{BackendOps, pages_in},
    page_iter_wrapper::{PAGE_SIZE_4K, PageIterWrapper},
};

fn alloc_to_linux_error(err: AllocError) -> LinuxError {
    match err {
        AllocError::InvalidParam => LinuxError::EINVAL,
        AllocError::MemoryOverlap => LinuxError::EINVAL,
        AllocError::NoMemory => LinuxError::ENOMEM,
        AllocError::NotAllocated => LinuxError::EINVAL,
    }
}

/// Allocates a physical frame, with an option to zero it out.
///
/// This function allocates physical memory with the specified alignment and
/// returns the corresponding physical address. If allocation fails, it returns
/// `None`.
///
/// # Parameters
/// - `zeroed`: If `true`, the allocated memory will be zero-initialized.
/// - `align`: Alignment requirement for the allocated memory, must be a
///   multiple of 4KiB.
///
/// # Returns
/// - `Some(PhysAddr)`: The physical address if the allocation is successful.
/// - `None`: Returned if the memory allocation fails.
///
/// # Notes
/// - This function uses the global memory allocator to allocate memory, with
///   the size determined by the `align` parameter (in page units).
/// - If `zeroed` is `true`, the function uses `unsafe` operations to zero out
///   the memory.
/// - The allocated memory must be accessed via its physical address, which
///   requires conversion using `virt_to_phys`.
pub(crate) fn alloc_frame(zeroed: bool, align: PageSize) -> LinuxResult<PhysAddr> {
    let page_size: usize = align.into();
    let num_pages = page_size / PAGE_SIZE_4K;
    let vaddr = VirtAddr::from(
        global_allocator()
            .alloc_pages(num_pages, page_size, UsageKind::UserMem)
            .map_err(alloc_to_linux_error)?,
    );
    if zeroed {
        unsafe { core::ptr::write_bytes(vaddr.as_mut_ptr(), 0, page_size) };
    }
    let paddr = virt_to_phys(vaddr);

    #[cfg(feature = "cow")]
    frame_table().inc_ref(paddr);

    Ok(paddr)
}

/// Frees a physical frame of memory with the specified alignment.
///
/// This function converts the given physical address to a virtual address, and
/// then frees the corresponding memory pages using the global memory allocator.
/// The size of the memory to be freed is determined by the `align` parameter,
/// which must be a multiple of 4KiB.
///
/// If `cow` feature is enabled, this function decreases the reference count
/// associated with the frame. When the reference count reaches 1, it actually
/// frees the frame memory.
///
/// # Parameters
/// - `frame`: The physical address of the memory to be freed.
/// - `align`: The alignment requirement for the memory, must be a multiple of
///   4KiB.
///
/// # Notes
/// - This function assumes that the provided `frame` was allocated using
///   `alloc_frame`, otherwise undefined behavior may occur.
/// - If the deallocation fails, the function will call `panic!`. Details about
///   the failure can be obtained from the global memory allocator’s error
///   messages.
pub(crate) fn dealloc_frame(frame: PhysAddr, align: PageSize) {
    #[cfg(feature = "cow")]
    if frame_table().dec_ref(frame) > 1 {
        return;
    }

    let vaddr = phys_to_virt(frame);
    let page_size: usize = align.into();
    let num_pages = page_size / PAGE_SIZE_4K;
    global_allocator().dealloc_pages(vaddr.as_usize(), num_pages, UsageKind::UserMem);
}

/// Allocation mapping backend.
///
/// If `populate` is `true`, all physical frames are allocated when the mapping
/// is created, and no page faults are triggered during the memory access.
/// Otherwise, the physical frames are allocated on demand (by handling page
/// faults).
#[derive(Clone, Debug)]
pub struct AllocBackend {
    populate: bool,
    align: PageSize,
}
impl BackendOps for AllocBackend {
    fn align(&self) -> PageSize {
        self.align
    }

    fn map(
        &self,
        range: VirtAddrRange,
        flags: MappingFlags,
        pt: &mut PageTable,
    ) -> LinuxResult<()> {
        debug!("map_alloc: {:?} {:?}", range, flags);
        if !self.populate {
            return Ok(());
        }
        for addr in pages_in(range, self.align)? {
            let frame = alloc_frame(true, self.align)?;
            pt.map(addr, frame, self.align, flags).unwrap().ignore();
        }
        Ok(())
    }

    fn unmap(&self, range: VirtAddrRange, pt: &mut PageTable) -> LinuxResult<()> {
        debug!("unmap_alloc: {:?}", range);
        for addr in pages_in(range, self.align)? {
            if let Ok((frame, _page_size, tlb)) = pt.unmap(addr) {
                tlb.flush();
                dealloc_frame(frame, self.align);
            } else {
                // Deallocation is needn't if the page is not allocated.
            }
        }
        Ok(())
    }

    fn populate(
        &self,
        range: VirtAddrRange,
        flags: MappingFlags,
        pt: &mut PageTable,
    ) -> LinuxResult<()> {
        for addr in PageIterWrapper::new(range.start, range.end, self.align).unwrap() {
            match pt.query(addr) {
                #[allow(unused_variables)]
                Ok((paddr, flags, page_size)) => {
                    #[cfg(feature = "cow")]
                    {
                        // if the page is already mapped and write intentions, try cow.
                        if flags.contains(MappingFlags::WRITE) {
                            continue;
                        } else if _access_flags.contains(MappingFlags::WRITE)
                            && !Self::handle_cow_fault(
                                addr,
                                paddr,
                                // Add write to flags (area.flags contains write)
                                area.flags(),
                                page_size,
                                &mut self.pt,
                            )
                        {
                            return Err(AxError::NoMemory);
                        }
                    }
                }
                // If the page is not mapped, try map it.
                Err(PagingError::NotMapped) => {
                    self.handle_page_fault(addr, flags, pt)?;
                }
                Err(_) => return Err(LinuxError::EFAULT),
            }
        }
        Ok(())
    }

    fn clone_data(
        &self,
        range: VirtAddrRange,
        flags: MappingFlags,
        old_pt: &PageTable,
        new_pt: &mut PageTable,
    ) -> LinuxResult<()> {
        #[cfg(feature = "cow")]
        let cow_flags = flags - MappingFlags::WRITE;

        for vaddr in pages_in(range, self.align)? {
            // Copy data from old memory area to new memory area.
            match old_pt.query(vaddr) {
                Ok((paddr, _, page_size)) => {
                    #[cfg(not(feature = "cow"))]
                    {
                        let new_addr = match new_pt.query(vaddr) {
                            Ok((paddr, ..)) => paddr,
                            // If the page is not mapped, try map it.
                            Err(PagingError::NotMapped) => {
                                self.handle_page_fault(vaddr, flags, new_pt)?;
                                match new_pt.query(vaddr) {
                                    Ok((paddr, ..)) => paddr,
                                    Err(_) => return Err(LinuxError::EFAULT),
                                }
                            }
                            Err(_) => return Err(LinuxError::EFAULT),
                        };
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                phys_to_virt(paddr).as_ptr(),
                                phys_to_virt(new_addr).as_mut_ptr(),
                                page_size.into(),
                            )
                        };
                    }

                    // If the page is mapped in the old page table:
                    // - Update its permissions in the old page table using `flags`.
                    // - Map the same physical page into the new page table at the same
                    // virtual address, with the same page size and `flags`.
                    #[cfg(feature = "cow")]
                    {
                        frame_table().inc_ref(paddr);

                        old_pt
                            .protect(vaddr, cow_flags)
                            .map(|(_, tlb)| tlb.flush())
                            .expect("protect failed");
                        new_pt
                            .map(vaddr, paddr, page_size, cow_flags)
                            .map(|tlb| tlb.flush())
                            .expect("map failed");

                        continue;
                    }
                }
                // If the page is not mapped, skip it.
                Err(PagingError::NotMapped) => continue,
                Err(_) => return Err(LinuxError::EFAULT),
            };
        }

        Ok(())
    }

    fn handle_page_fault(
        &self,
        vaddr: VirtAddr,
        flags: MappingFlags,
        pt: &mut PageTable,
    ) -> LinuxResult<bool> {
        if self.populate {
            return Ok(false); // Populated mappings should not trigger page faults.
        }
        // Allocate a physical frame lazily and map it to the fault address.
        // `vaddr` does not need to be aligned. It will be automatically aligned
        // during `pt.map` regardless of the page size.
        let frame = alloc_frame(true, self.align)?;
        pt.map(vaddr, frame, self.align, flags).unwrap().flush();
        Ok(true)
    }
}

impl Backend {
    pub fn new_alloc(populate: bool, align: PageSize) -> Self {
        Self::Alloc(AllocBackend { populate, align })
    }
}
