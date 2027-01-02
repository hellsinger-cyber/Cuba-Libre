// SPDX-License-Identifier: GPL-3.0-or-later
// Cuba Libre v4.6, adapted from Ememas07/tequila d0396d1eb9095c14f2454ae4d34975c5cf2e4e42.
//! DirectStorage 1.4 compression codec for the live worker only.
use std::ffi::c_void;
use std::io;
use std::path::Path;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, s};



pub(crate) fn enabled() -> bool {
    std::env::var_os("LARP_PC_GDEFLATE_ENCODE").is_some_and(|v| v == "1")
}

// dstorage.h, IDStorageCompressionCodec. Keep the owned reference local to
// the calling thread. In particular, no codec is shared with offline work.
#[repr(C)]
struct Methods {
    base: IUnknown_Vtbl,
    compress: unsafe extern "system" fn(*mut c_void, *const u8, usize, i32, *mut u8, usize, *mut usize) -> HRESULT,
    decompress: unsafe extern "system" fn(*mut c_void, *const u8, usize, *mut u8, usize, *mut usize) -> HRESULT,
    bound: unsafe extern "system" fn(*mut c_void, usize) -> usize,
}

struct Module(HMODULE);

impl Module {
    fn load(dir: &Path, name: &str) -> Option<Self> {
        if !dir.is_absolute() || dir.as_os_str().as_encoded_bytes().contains(&0) {
            return None;
        }
        let path = HSTRING::from(dir.join(name).as_os_str());
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        // SAFETY: absolute, terminated path in a caller-supplied trusted installation directory.
        unsafe { LoadLibraryExW(&path, None, flags) }.ok().map(Self)
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: matching reference from LoadLibraryExW.
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

pub(crate) struct Codec {
    // Fields drop in declaration order. Release the COM object before either DLL.
    object: IUnknown,
    _loader: Option<Module>,
    _core: Module,
}

impl Codec {
    pub(crate) fn open(dir: &Path) -> Option<Self> {
        type Create = unsafe extern "system" fn(u8, u32, *const GUID, *mut *mut c_void) -> HRESULT;
        const IID: GUID = GUID::from_u128(0x84ef5121_9b43_4d03_b5c1_cc34606b262d);
        let core = Module::load(dir, "dstoragecore.dll")?;
        // Some distributions export the factory through dstorage.dll,
        // which requires the matching core to be resident first.
        let factory = |module: &Module| {
            // SAFETY: live module and static export name.
            unsafe { GetProcAddress(module.0, s!("DStorageCreateCompressionCodec")) }
        };
        let mut loader = None;
        let proc = factory(&core).or_else(|| {
            loader = Module::load(dir, "dstorage.dll");
            factory(loader.as_ref()?)
        })?;
        // SAFETY: signature of DStorageCreateCompressionCodec in dstorage.h.
        let create: Create = unsafe { std::mem::transmute(proc) };
        let mut raw = std::ptr::null_mut();
        // SAFETY: GDeflate, one thread, valid interface id and output slot.
        if unsafe { create(1, 1, &IID, &mut raw) }.is_err() || raw.is_null() {
            return None;
        }
        // SAFETY: the returned owned interface inherits IUnknown.
        let object = unsafe { IUnknown::from_raw(raw) };
        Some(Self { object, _loader: loader, _core: core })
    }

    fn methods(&self) -> &Methods {
        // SAFETY: open requested this exact interface and holds its DLLs alive.
        unsafe { &**self.object.as_raw().cast::<*const Methods>() }
    }

    pub(crate) fn compress(&mut self, bytes: &[u8], level: i32) -> io::Result<Vec<u8>> {
        let this = self.object.as_raw();
        let methods = self.methods();
        // SAFETY: live, exclusively used codec, validated nonempty request.
        let bound = unsafe { (methods.bound)(this, bytes.len()) };
        // The codec may reserve a full 64 KiB tile plus overhead even for
        // the smallest mip. Reject implausible sizes before allocating.
        if bound == 0 || bound > 2 * bytes.len().next_multiple_of(64 << 10) {
            return Err(io::Error::other("invalid GDeflate bound"));
        }
        let mut out = Vec::new();
        out.try_reserve_exact(bound).map_err(io::Error::other)?;
        let mut written = 0;
        // SAFETY: disjoint buffers, with bound writable bytes and a valid size slot.
        let hr = unsafe { (methods.compress)(this, bytes.as_ptr(), bytes.len(), level, out.as_mut_ptr(), bound, &mut written) };
        if hr.is_err() || written == 0 || written > bound {
            return Err(io::Error::other("GDeflate compression failed"));
        }
        // SAFETY: on success the codec initialized exactly this prefix.
        unsafe { out.set_len(written) };
        Ok(out)
    }
}
