//! Move folders to the Recycle Bin and refuse everything that would delete them.
//!
//! Windows deletes a folder permanently if the Recycle Bin can't take it, and
//! deletes the oldest items if the new one needs their space. Two guards prevent
//! both. The space is checked first. Then a progress sink stops the operation if
//! Windows reports that it would not use the Recycle Bin.
use super::{walk, wide};
use anyhow::{Result, bail, ensure};
use indicatif::HumanBytes;
use std::{cell::Cell, ffi::c_void, path::Path, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::{E_ABORT, E_NOINTERFACE, E_POINTER, ERROR_SUCCESS, S_OK},
        Storage::FileSystem::{
            GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
        },
        System::{
            Com::{
                CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
                CoInitializeEx, CoUninitialize,
            },
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
            WindowsProgramming::DRIVE_FIXED,
        },
        UI::Shell::{
            FOF_ALLOWUNDO, FOF_NO_CONNECTED_ELEMENTS, FOF_NO_UI, FOFX_EARLYFAILURE,
            FOFX_RECYCLEONDELETE, FileOperation, SHCreateItemFromParsingName, SHQUERYRBINFO,
            SHQueryRecycleBinW, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
    core::{GUID, HRESULT},
};

/// The Windows Recycle Bin, or a substitute in tests.
pub struct Trash(fn(&Path) -> Result<()>);

impl Trash {
    pub fn system() -> Self {
        Self(recycle)
    }

    #[cfg(test)]
    pub fn with_mover(mover: fn(&Path) -> Result<()>) -> Self {
        Self(mover)
    }

    pub fn require(&self) -> Result<()> {
        Ok(())
    }

    pub fn send(&self, path: &Path) -> Result<()> {
        (self.0)(path)
    }
}

fn recycle(path: &Path) -> Result<()> {
    let bin = Bin::for_path(path)?;
    bin.check_room(walk::length(path)?)?;
    let name = wide(path);
    // COM settings belong to a thread. A separate one leaves the caller's alone.
    let result = std::thread::scope(|scope| scope.spawn(|| recycle_item(&name)).join());
    match result {
        Ok(result) => result,
        Err(_) => bail!("The Recycle Bin operation stopped unexpectedly"),
    }
}

/// Settings and use of the Recycle Bin on one volume.
pub(super) struct Bin {
    pub capacity: u64,
    pub used: u64,
    pub deletes_immediately: bool,
}

impl Bin {
    fn for_path(path: &Path) -> Result<Self> {
        let mut root = [0; 261];
        // SAFETY: the path is null-terminated and the length of the buffer is correct.
        let ok = unsafe {
            GetVolumePathNameW(wide(path).as_ptr(), root.as_mut_ptr(), root.len() as u32)
        };
        ensure!(ok != 0, "Cannot find the volume of {}", path.display());
        // SAFETY: Windows wrote a null-terminated path into `root`.
        ensure!(
            unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_FIXED,
            "The Recycle Bin only takes folders from fixed drives"
        );
        let mut volume = [0; 64];
        // SAFETY: as above, for a buffer that is longer than any volume name.
        let ok = unsafe {
            GetVolumeNameForVolumeMountPointW(
                root.as_ptr(),
                volume.as_mut_ptr(),
                volume.len() as u32,
            )
        };
        ensure!(ok != 0, "Cannot identify the volume of {}", path.display());
        let volume = String::from_utf16_lossy(&volume);
        let id = volume
            .split_once('{')
            .and_then(|(_, rest)| rest.split_once('}'))
            .map(|(id, _)| format!("{{{id}}}"));
        let Some(id) = id else {
            bail!("Cannot identify the volume of {}", path.display())
        };
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `root` is null-terminated and the structure states its size.
        let status = unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) };
        ensure!(status == S_OK, "Cannot read the state of the Recycle Bin");
        let used = info.i64Size as u64;
        Ok(Self {
            capacity: u64::from(setting(&id, "MaxCapacity")?) * 1024 * 1024,
            used,
            deletes_immediately: setting(&id, "NukeOnDelete")? != 0,
        })
    }

    pub fn check_room(&self, bytes: u64) -> Result<()> {
        ensure!(
            !self.deletes_immediately,
            "The Recycle Bin is turned off for this drive"
        );
        ensure!(
            self.used.saturating_add(bytes) <= self.capacity,
            "Not enough room in the Recycle Bin. The folder has {} and the bin already holds {} of {}",
            HumanBytes(bytes),
            HumanBytes(self.used),
            HumanBytes(self.capacity)
        );
        Ok(())
    }
}

fn setting(volume: &str, name: &str) -> Result<u32> {
    let key =
        format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{volume}");
    let (mut value, mut size) = (0_u32, size_of::<u32>() as u32);
    // SAFETY: both names are null-terminated and `size` states the size of `value`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "Cannot read the Recycle Bin settings of this drive"
    );
    Ok(value)
}

// windows-sys has no COM interfaces. Declare the two that are needed, in the
// method order of shobjidl_core.h. Unused methods only keep their place.

const IID_UNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const IID_SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const IID_FILE_OPERATION: GUID = GUID::from_u128(0x947aab5f_0a5c_4c13_b4d6_4bf7836fc9f8);
const IID_PROGRESS_SINK: GUID = GUID::from_u128(0x04b0f1a7_9490_44bc_96e1_4296a31252e2);

type This = *mut c_void;
type Unused = unsafe extern "system" fn();

#[repr(C)]
struct UnknownMethods {
    query_interface: unsafe extern "system" fn(This, *const GUID, *mut This) -> HRESULT,
    add_ref: unsafe extern "system" fn(This) -> u32,
    release: unsafe extern "system" fn(This) -> u32,
}

#[repr(C)]
struct FileOperationMethods {
    unknown: UnknownMethods,
    advise: Unused,
    unadvise: Unused,
    set_operation_flags: unsafe extern "system" fn(This, u32) -> HRESULT,
    set_progress_message: Unused,
    set_progress_dialog: Unused,
    set_properties: Unused,
    set_owner_window: Unused,
    apply_properties_to_item: Unused,
    apply_properties_to_items: Unused,
    rename_item: Unused,
    rename_items: Unused,
    move_item: Unused,
    move_items: Unused,
    copy_item: Unused,
    copy_items: Unused,
    delete_item: unsafe extern "system" fn(This, This, This) -> HRESULT,
    delete_items: Unused,
    new_item: Unused,
    perform_operations: unsafe extern "system" fn(This) -> HRESULT,
    get_any_operations_aborted: unsafe extern "system" fn(This, *mut i32) -> HRESULT,
}

/// An owned COM reference.
struct Com(This);

impl Com {
    /// Take ownership of an interface pointer returned by a successful call.
    fn new(status: HRESULT, pointer: This, what: &str) -> Result<Self> {
        ensure!(status >= 0 && !pointer.is_null(), "{what} ({status:#x})");
        Ok(Self(pointer))
    }

    /// # Safety
    /// `M` must be the method table of the interface that the pointer refers to.
    unsafe fn methods<M>(&self) -> &M {
        // SAFETY: COM objects start with a pointer to their method table.
        unsafe { &**self.0.cast::<*const M>() }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: every interface starts with IUnknown, and this reference is owned.
        unsafe { (self.methods::<UnknownMethods>().release)(self.0) };
    }
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after CoInitializeEx succeeded on this thread.
        unsafe { CoUninitialize() };
    }
}

pub(super) fn recycle_item(path: &[u16]) -> Result<()> {
    // SAFETY: a new thread has no conflicting apartment.
    let status = unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    ensure!(status >= 0, "Cannot start the Windows shell ({status:#x})");
    let _apartment = Apartment;
    // Declared before the operation, which refers to it until it is released.
    let sink = Sink {
        methods: &SINK_METHODS,
        refused: Cell::new(false),
        recycled: Cell::new(false),
    };
    let mut item = null_mut();
    // SAFETY: the path is null-terminated and the ID matches the requested pointer.
    let status = unsafe {
        SHCreateItemFromParsingName(path.as_ptr(), null_mut(), &IID_SHELL_ITEM, &mut item)
    };
    let item = Com::new(status, item, "Windows cannot open the folder")?;
    let mut operation = null_mut();
    // SAFETY: class and interface ID belong together and the result is writable.
    let status = unsafe {
        CoCreateInstance(
            &FileOperation,
            null_mut(),
            CLSCTX_ALL,
            &IID_FILE_OPERATION,
            &mut operation,
        )
    };
    let operation = Com::new(status, operation, "Cannot start a file operation")?;
    // SAFETY: CoCreateInstance returned IFileOperation, and all arguments stay alive.
    unsafe {
        let methods = operation.methods::<FileOperationMethods>();
        let flags = FOF_ALLOWUNDO
            | FOF_NO_UI
            | FOF_NO_CONNECTED_ELEMENTS
            | FOFX_RECYCLEONDELETE
            | FOFX_EARLYFAILURE;
        let status = (methods.set_operation_flags)(operation.0, flags);
        ensure!(
            status >= 0,
            "Cannot configure the Recycle Bin ({status:#x})"
        );
        let sink_pointer = (&raw const sink).cast_mut().cast();
        let status = (methods.delete_item)(operation.0, item.0, sink_pointer);
        ensure!(status >= 0, "Cannot select the folder ({status:#x})");
        let status = (methods.perform_operations)(operation.0);
        ensure!(
            !sink.refused.get(),
            "The Recycle Bin cannot take this folder. Nothing was deleted"
        );
        ensure!(status >= 0, "The Recycle Bin failed ({status:#x})");
        let mut aborted = 0;
        let status = (methods.get_any_operations_aborted)(operation.0, &mut aborted);
        ensure!(
            status >= 0 && aborted == 0 && sink.recycled.get(),
            "Windows did not move the folder to the Recycle Bin"
        );
    }
    Ok(())
}

/// Receives the shell's callbacks. It lives on the stack, so references aren't counted.
#[repr(C)]
struct Sink {
    methods: *const SinkMethods,
    refused: Cell<bool>,
    recycled: Cell<bool>,
}

type Before3 = unsafe extern "system" fn(This, u32, This, *const u16) -> HRESULT;
type Before4 = unsafe extern "system" fn(This, u32, This, This, *const u16) -> HRESULT;
type After = unsafe extern "system" fn(This, u32, This, This, *const u16, HRESULT, This) -> HRESULT;

#[repr(C)]
struct SinkMethods {
    unknown: UnknownMethods,
    start_operations: unsafe extern "system" fn(This) -> HRESULT,
    finish_operations: unsafe extern "system" fn(This, HRESULT) -> HRESULT,
    pre_rename: Before3,
    post_rename: unsafe extern "system" fn(This, u32, This, *const u16, HRESULT, This) -> HRESULT,
    pre_move: Before4,
    post_move: After,
    pre_copy: Before4,
    post_copy: After,
    pre_delete: unsafe extern "system" fn(This, u32, This) -> HRESULT,
    post_delete: unsafe extern "system" fn(This, u32, This, HRESULT, This) -> HRESULT,
    pre_new: Before3,
    post_new: unsafe extern "system" fn(
        This,
        u32,
        This,
        *const u16,
        *const u16,
        u32,
        HRESULT,
        This,
    ) -> HRESULT,
    update_progress: unsafe extern "system" fn(This, u32, u32) -> HRESULT,
    reset_timer: unsafe extern "system" fn(This) -> HRESULT,
    pause_timer: unsafe extern "system" fn(This) -> HRESULT,
    resume_timer: unsafe extern "system" fn(This) -> HRESULT,
}

static SINK_METHODS: SinkMethods = SinkMethods {
    unknown: UnknownMethods {
        query_interface: sink_query,
        add_ref: sink_count,
        release: sink_count,
    },
    start_operations: sink_ok,
    finish_operations: sink_finish,
    pre_rename: sink_before3,
    post_rename: sink_after_rename,
    pre_move: sink_before4,
    post_move: sink_after,
    pre_copy: sink_before4,
    post_copy: sink_after,
    pre_delete: sink_pre_delete,
    post_delete: sink_post_delete,
    pre_new: sink_before3,
    post_new: sink_after_new,
    update_progress: sink_progress,
    reset_timer: sink_ok,
    pause_timer: sink_ok,
    resume_timer: sink_ok,
};

unsafe extern "system" fn sink_query(this: This, id: *const GUID, out: *mut This) -> HRESULT {
    if id.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: both pointers were checked and COM passes valid ones.
    unsafe {
        let same = |known: &GUID| {
            let id = &*id;
            (id.data1, id.data2, id.data3, id.data4)
                == (known.data1, known.data2, known.data3, known.data4)
        };
        if same(&IID_UNKNOWN) || same(&IID_PROGRESS_SINK) {
            *out = this;
            S_OK
        } else {
            *out = null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn sink_count(_: This) -> u32 {
    1
}

unsafe extern "system" fn sink_pre_delete(this: This, flags: u32, _: This) -> HRESULT {
    // Windows leaves this flag out if it would delete the item permanently.
    if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE as u32 != 0 {
        return S_OK;
    }
    // SAFETY: the shell passes the sink that `recycle_item` keeps alive.
    unsafe { &*this.cast::<Sink>() }.refused.set(true);
    E_ABORT
}

unsafe extern "system" fn sink_post_delete(
    this: This,
    _: u32,
    _: This,
    status: HRESULT,
    recycled: This,
) -> HRESULT {
    // The new item is the one in the Recycle Bin. A permanent deletion has none.
    if status >= 0 && !recycled.is_null() {
        // SAFETY: as in `sink_pre_delete`.
        unsafe { &*this.cast::<Sink>() }.recycled.set(true);
    }
    S_OK
}

// Only a deletion is requested. Refuse any other kind of operation.

unsafe extern "system" fn sink_before3(_: This, _: u32, _: This, _: *const u16) -> HRESULT {
    E_ABORT
}
unsafe extern "system" fn sink_before4(
    _: This,
    _: u32,
    _: This,
    _: This,
    _: *const u16,
) -> HRESULT {
    E_ABORT
}
unsafe extern "system" fn sink_after(
    _: This,
    _: u32,
    _: This,
    _: This,
    _: *const u16,
    _: HRESULT,
    _: This,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_after_rename(
    _: This,
    _: u32,
    _: This,
    _: *const u16,
    _: HRESULT,
    _: This,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_after_new(
    _: This,
    _: u32,
    _: This,
    _: *const u16,
    _: *const u16,
    _: u32,
    _: HRESULT,
    _: This,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_ok(_: This) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_finish(_: This, _: HRESULT) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_progress(_: This, _: u32, _: u32) -> HRESULT {
    S_OK
}
