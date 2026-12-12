#![deny(unsafe_op_in_unsafe_fn)]

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::w;

use crate::resources::{CpuTimesRaw, DiskCountersRaw, MemorySnapshot};

pub trait SystemSampler {
    fn sample_cpu(&mut self) -> CpuTimesRaw;
    fn sample_memory(&mut self) -> MemorySnapshot;
    fn sample_disk(&mut self) -> DiskCountersRaw;
}

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: `self.0` was opened by CreateFileW and is owned by HandleGuard.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

/// Native Win32 resource sampler using read-only kernel32 APIs (works identically on ARM64 & `x86_64`).
pub struct Win32SystemSampler {
    disk_handle: Option<HandleGuard>,
    cached_vol_used: u64,
    cached_vol_total: u64,
    vol_tick_counter: u32,
}

impl Default for Win32SystemSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Win32SystemSampler {
    pub fn new() -> Self {
        // Open \\.\PhysicalDrive0 with dwDesiredAccess = 0 (metadata/perf query, no admin required).
        // SAFETY: Read-only metadata handle to PhysicalDrive0; closed by HandleGuard in Drop.
        let disk_handle = unsafe {
            CreateFileW(
                w!(r"\\.\PhysicalDrive0"),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .ok()
        .filter(|h| !h.is_invalid() && *h != INVALID_HANDLE_VALUE)
        .map(HandleGuard);

        let mut s = Self {
            disk_handle,
            cached_vol_used: 0,
            cached_vol_total: 0,
            vol_tick_counter: 0,
        };
        s.refresh_volume_space();
        s
    }

    fn refresh_volume_space(&mut self) {
        let mut free_avail = 0u64;
        let mut total_bytes = 0u64;
        let mut total_free = 0u64;
        // SAFETY: Querying system drive capacity into stack u64 pointers.
        if unsafe {
            GetDiskFreeSpaceExW(
                w!(r"C:\"),
                Some(&mut free_avail),
                Some(&mut total_bytes),
                Some(&mut total_free),
            )
        }
        .is_ok()
        {
            self.cached_vol_total = total_bytes;
            self.cached_vol_used = total_bytes.saturating_sub(total_free);
        }
    }
}

impl SystemSampler for Win32SystemSampler {
    fn sample_cpu(&mut self) -> CpuTimesRaw {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: Querying system-wide CPU times into stack FILETIME structs.
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_ok() {
            CpuTimesRaw {
                idle_100ns: filetime_to_u64(idle),
                kernel_100ns: filetime_to_u64(kernel),
                user_100ns: filetime_to_u64(user),
            }
        } else {
            CpuTimesRaw::default()
        }
    }

    fn sample_memory(&mut self) -> MemorySnapshot {
        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `ms.dwLength` is set to exact struct size before calling GlobalMemoryStatusEx.
        if unsafe { GlobalMemoryStatusEx(&mut ms) }.is_ok() {
            MemorySnapshot::from_totals(ms.ullTotalPhys, ms.ullAvailPhys)
        } else {
            MemorySnapshot::default()
        }
    }

    fn sample_disk(&mut self) -> DiskCountersRaw {
        // Refresh drive C: capacity once every 30 ticks (30s) to avoid unnecessary FS calls.
        self.vol_tick_counter = self.vol_tick_counter.wrapping_add(1);
        if self.vol_tick_counter.is_multiple_of(30) {
            self.refresh_volume_space();
        }

        let mut out = DiskCountersRaw {
            bytes_read: 0,
            bytes_written: 0,
            busy_time_100ns: 0,
            has_io_counters: false,
            volume_used_bytes: self.cached_vol_used,
            volume_total_bytes: self.cached_vol_total,
        };

        if let Some(ref guard) = self.disk_handle {
            let mut perf = DISK_PERFORMANCE::default();
            let mut returned = 0u32;
            // SAFETY: Querying IOCTL_DISK_PERFORMANCE into properly sized DISK_PERFORMANCE struct.
            let ok = unsafe {
                DeviceIoControl(
                    guard.0,
                    IOCTL_DISK_PERFORMANCE,
                    None,
                    0,
                    Some(std::ptr::from_mut::<DISK_PERFORMANCE>(&mut perf).cast::<c_void>()),
                    std::mem::size_of::<DISK_PERFORMANCE>() as u32,
                    Some(&mut returned),
                    None,
                )
            }
            .is_ok();

            if ok {
                out.bytes_read = perf.BytesRead.max(0) as u64;
                out.bytes_written = perf.BytesWritten.max(0) as u64;
                let read_t = perf.ReadTime.max(0) as u64;
                let write_t = perf.WriteTime.max(0) as u64;
                out.busy_time_100ns = read_t.saturating_add(write_t);
                out.has_io_counters = true;
            }
        }

        out
    }
}
