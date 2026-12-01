#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]
//! Read-only access to another Windows process (ReadProcessMemory + ToolHelp).

use std::ffi::c_void;

type HANDLE = *mut c_void;
const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;
const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
const PROCESS_VM_READ: u32 = 0x0010;
const TH32CS_SNAPPROCESS: u32 = 0x2;
const TH32CS_SNAPMODULE: u32 = 0x8;

#[repr(C)]
struct PROCESSENTRY32W {
    dwSize: u32,
    cntUsage: u32,
    th32ProcessID: u32,
    th32DefaultHeapID: usize,
    th32ModuleID: u32,
    cntThreads: u32,
    th32ParentProcessID: u32,
    pcPriClassBase: i32,
    dwFlags: u32,
    szExeFile: [u16; 260],
}

#[repr(C)]
struct MODULEENTRY32W {
    dwSize: u32,
    th32ModuleID: u32,
    th32ProcessID: u32,
    GlblcntUsage: u32,
    ProccntUsage: u32,
    modBaseAddr: *mut u8,
    modBaseSize: u32,
    hModule: HANDLE,
    szModule: [u16; 256],
    szExePath: [u16; 260],
}

// Direct kernel32 bindings: avoids windows-sys, whose raw-dylib needs dlltool on the GNU toolchain.
#[allow(non_snake_case)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
    fn CloseHandle(handle: HANDLE) -> i32;
    fn ReadProcessMemory(p: HANDLE, addr: *const c_void, buf: *mut c_void, size: usize, read: *mut usize) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    fn Process32FirstW(snap: HANDLE, entry: *mut PROCESSENTRY32W) -> i32;
    fn Process32NextW(snap: HANDLE, entry: *mut PROCESSENTRY32W) -> i32;
    fn Module32FirstW(snap: HANDLE, entry: *mut MODULEENTRY32W) -> i32;
    fn Module32NextW(snap: HANDLE, entry: *mut MODULEENTRY32W) -> i32;
}

pub const MAX_USER_ADDRESS: u64 = 0x0000_7FFF_FFFF_FFFF;

pub struct Process {
    handle: HANDLE,
}

// The handle is only used for ReadProcessMemory, which is thread-safe.
unsafe impl Send for Process {}
unsafe impl Sync for Process {}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

impl Process {
    pub fn open(pid: u32) -> Result<Self, String> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
        if handle.is_null() {
            return Err(format!(
                "OpenProcess({pid}) failed: run as the same Windows user as FM27"
            ));
        }
        Ok(Self { handle })
    }

    pub fn read(&self, addr: u64, buf: &mut [u8]) -> bool {
        if addr == 0 || addr > MAX_USER_ADDRESS - buf.len() as u64 {
            return false;
        }
        let mut n = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                self.handle,
                addr as *const c_void,
                buf.as_mut_ptr() as *mut c_void,
                buf.len(),
                &mut n,
            )
        };
        ok != 0 && n == buf.len()
    }

    pub fn bytes(&self, addr: u64, len: usize) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; len];
        self.read(addr, &mut buf).then_some(buf)
    }

    fn array<const N: usize>(&self, addr: u64) -> Option<[u8; N]> {
        let mut buf = [0u8; N];
        self.read(addr, &mut buf).then_some(buf)
    }

    pub fn u8(&self, addr: u64) -> Option<u8> {
        self.array::<1>(addr).map(|b| b[0])
    }
    pub fn u16(&self, addr: u64) -> Option<u16> {
        self.array(addr).map(u16::from_le_bytes)
    }
    pub fn i16(&self, addr: u64) -> Option<i16> {
        self.array(addr).map(i16::from_le_bytes)
    }
    pub fn u32(&self, addr: u64) -> Option<u32> {
        self.array(addr).map(u32::from_le_bytes)
    }
    pub fn i32(&self, addr: u64) -> Option<i32> {
        self.array(addr).map(i32::from_le_bytes)
    }
    pub fn u64(&self, addr: u64) -> Option<u64> {
        self.array(addr).map(u64::from_le_bytes)
    }

    /// A pointer stored at `addr`, only if it looks like a user-space address.
    pub fn ptr(&self, addr: u64) -> Option<u64> {
        self.u64(addr).filter(|v| *v > 0 && *v <= MAX_USER_ADDRESS)
    }

    /// FM length-prefixed UTF-8 string: i32 length followed by the bytes.
    fn len_string(&self, addr: u64, max: i32) -> Option<String> {
        let size = self.i32(addr)?;
        if size <= 0 || size > max {
            return None;
        }
        let data = self.bytes(addr + 4, size as usize)?;
        if data.iter().any(|&c| c != 9 && c != 10 && c != 13 && (c < 32 || c >= 0xf5)) {
            return None;
        }
        String::from_utf8(data).ok()
    }

    /// String either directly at `value` or behind one more pointer.
    fn probe_string(&self, value: u64) -> Option<String> {
        self.len_string(value, 512)
            .or_else(|| self.ptr(value).and_then(|t| self.len_string(t, 512)))
    }

    /// String referenced by the pointer field at `obj + offset`.
    pub fn string_at(&self, obj: u64, offset: i64) -> Option<String> {
        self.ptr(obj.wrapping_add_signed(offset))
            .and_then(|v| self.probe_string(v))
    }
}

fn wide(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

pub fn find_pid(exe: &str) -> Option<u32> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 {
            if wide(&entry.szExeFile).eq_ignore_ascii_case(exe) {
                found = Some(entry.th32ProcessID);
                break;
            }
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
        found
    }
}

/// Base address of a module loaded in `pid`.
pub fn module_base(pid: u32, module: &str) -> Option<u64> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: MODULEENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<MODULEENTRY32W>() as u32;
        let mut found = None;
        let mut ok = Module32FirstW(snap, &mut entry);
        while ok != 0 {
            if wide(&entry.szModule).eq_ignore_ascii_case(module) {
                found = Some(entry.modBaseAddr as u64);
                break;
            }
            ok = Module32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
        found
    }
}
