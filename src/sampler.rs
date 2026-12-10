#![deny(unsafe_op_in_unsafe_fn)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, NO_ERROR, WPARAM};
use windows::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, FreeMibTable, GetIfEntry2, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
    MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, NotifyIpInterfaceChange,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::error::{AppError, Result};
use crate::rate::{
    AdapterInfo, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, InterfaceSample, is_auto_eligible,
};

const RESCAN_INTERVAL: Duration = Duration::from_secs(60);
pub const WM_APP_NET_CHANGE: u32 = WM_APP + 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterSelection {
    Auto,
    InterfaceIndex(u32),
    Luid(u64),
    Name(String),
}

pub trait AdapterSampler {
    fn set_notify_hwnd(&mut self, _hwnd: HWND) {}
    fn set_selection(&mut self, _selection: AdapterSelection) -> Result<()> {
        Ok(())
    }
    fn list_all_adapters(&mut self) -> Result<Vec<AdapterInfo>>;
    fn selected_adapters(&self) -> &[AdapterInfo];
    fn refresh_if_needed(&mut self, force: bool) -> Result<bool>;
    fn sample(&mut self, out: &mut Vec<InterfaceSample>) -> Result<()>;
}

struct MibTableGuard(*mut MIB_IF_TABLE2);

impl Drop for MibTableGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by GetIfTable2 and has not been freed yet.
            unsafe { FreeMibTable(self.0.cast()) };
        }
    }
}

struct IpNotifyGuard(HANDLE);

impl Drop for IpNotifyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by NotifyIpInterfaceChange and waits for any active callback to finish.
            let _ = unsafe { CancelMibChangeNotify2(self.0) };
        }
    }
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn row_to_adapter_info(row: &MIB_IF_ROW2) -> AdapterInfo {
    // SAFETY: Reading the u64 `Value` field of `NET_LUID_LH` union; initialized by IP Helper APIs.
    let luid = unsafe { row.InterfaceLuid.Value };
    let flags = row.InterfaceAndOperStatusFlags._bitfield;
    let is_hardware = (flags & 0x01) != 0;
    let is_loopback = row.Type == IF_TYPE_SOFTWARE_LOOPBACK;
    let is_tunnel = row.Type == IF_TYPE_TUNNEL;

    AdapterInfo {
        luid,
        index: row.InterfaceIndex,
        name: utf16_z_to_string(&row.Alias),
        description: utf16_z_to_string(&row.Description),
        if_type: row.Type,
        oper_status_up: row.OperStatus == IfOperStatusUp,
        is_loopback,
        is_tunnel,
        is_hardware,
    }
}

struct NotifyContext {
    dirty: AtomicBool,
    hwnd_raw: AtomicIsize,
}

unsafe extern "system" fn ip_change_callback(
    caller_context: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _notification_type: MIB_NOTIFICATION_TYPE,
) {
    if caller_context.is_null() {
        return;
    }
    // SAFETY: `caller_context` points to a Box<NotifyContext> owned by IpHelperSampler, which cancels this
    // notification synchronously via CancelMibChangeNotify2 before freeing NotifyContext.
    let ctx = unsafe { &*caller_context.cast::<NotifyContext>() };
    ctx.dirty.store(true, Ordering::Release);
    let raw = ctx.hwnd_raw.load(Ordering::Acquire);
    if raw != 0 {
        // SAFETY: Posting lightweight wakeup to our own UI window; no state touched off UI thread.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(raw as *mut c_void)),
                WM_APP_NET_CHANGE,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

pub struct IpHelperSampler {
    selection: AdapterSelection,
    selected: Vec<AdapterInfo>,
    last_scan: Option<Instant>,
    // Declare `_notify` BEFORE `ctx` so `CancelMibChangeNotify2` runs before `ctx` is dropped.
    _notify: Option<IpNotifyGuard>,
    ctx: Box<NotifyContext>,
}

impl IpHelperSampler {
    pub fn new(selection: AdapterSelection) -> Result<Self> {
        let ctx = Box::new(NotifyContext {
            dirty: AtomicBool::new(true),
            hwnd_raw: AtomicIsize::new(0),
        });
        let mut notify_handle = HANDLE::default();
        let ctx_ptr: *const c_void = std::ptr::from_ref::<NotifyContext>(&*ctx).cast();

        // SAFETY: `ctx_ptr` points to heap-pinned `ctx: Box<NotifyContext>` and `_notify` is dropped before `ctx`.
        let status = unsafe {
            NotifyIpInterfaceChange(
                AF_UNSPEC,
                Some(ip_change_callback),
                Some(ctx_ptr),
                0,
                &mut notify_handle,
            )
        };

        let notify = if status == NO_ERROR && !notify_handle.is_invalid() {
            Some(IpNotifyGuard(notify_handle))
        } else {
            None
        };

        let mut sampler = Self {
            selection,
            selected: Vec::with_capacity(8),
            last_scan: None,
            _notify: notify,
            ctx,
        };
        let _ = sampler.refresh_if_needed(true)?;
        Ok(sampler)
    }

    fn read_table() -> Result<Vec<AdapterInfo>> {
        let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        // SAFETY: `table_ptr` receives a system-allocated MIB_IF_TABLE2 freed by MibTableGuard.
        let status = unsafe { GetIfTable2(&mut table_ptr) };
        if status != NO_ERROR || table_ptr.is_null() {
            return Err(AppError::Win32("GetIfTable2", status.0));
        }
        let _guard = MibTableGuard(table_ptr);

        // SAFETY: `table_ptr` is non-null and valid; `NumEntries` rows follow `Table[0]`.
        let count = unsafe { (*table_ptr).NumEntries } as usize;
        // SAFETY: `Table` is a flexible array of `count` contiguous MIB_IF_ROW2 entries.
        let rows = unsafe { std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), count) };

        let mut result = Vec::with_capacity(count);
        for row in rows {
            result.push(row_to_adapter_info(row));
        }
        Ok(result)
    }
}

impl AdapterSampler for IpHelperSampler {
    fn set_notify_hwnd(&mut self, hwnd: HWND) {
        self.ctx.hwnd_raw.store(hwnd.0 as isize, Ordering::Release);
    }

    fn set_selection(&mut self, selection: AdapterSelection) -> Result<()> {
        self.selection = selection;
        let _ = self.refresh_if_needed(true)?;
        Ok(())
    }

    fn list_all_adapters(&mut self) -> Result<Vec<AdapterInfo>> {
        Self::read_table()
    }

    fn selected_adapters(&self) -> &[AdapterInfo] {
        &self.selected
    }

    fn refresh_if_needed(&mut self, force: bool) -> Result<bool> {
        let timer_due = self
            .last_scan
            .is_none_or(|t| t.elapsed() >= RESCAN_INTERVAL);
        let flagged = self.ctx.dirty.swap(false, Ordering::AcqRel);

        if !force && !flagged && !timer_due {
            return Ok(false);
        }

        let all = Self::read_table()?;
        self.selected.clear();
        for info in all {
            let keep = match &self.selection {
                AdapterSelection::Auto => is_auto_eligible(&info),
                AdapterSelection::InterfaceIndex(idx) => info.index == *idx,
                AdapterSelection::Luid(luid) => info.luid == *luid,
                AdapterSelection::Name(name) => info.name == *name,
            };
            if keep {
                self.selected.push(info);
            }
        }
        self.last_scan = Some(Instant::now());
        Ok(true)
    }

    fn sample(&mut self, out: &mut Vec<InterfaceSample>) -> Result<()> {
        let _ = self.refresh_if_needed(false)?;
        out.clear();

        let mut needs_rescan = false;
        for info in &self.selected {
            let mut row = MIB_IF_ROW2::default();
            // SAFETY: Setting the `Value` field of `NET_LUID_LH` union before calling GetIfEntry2.
            row.InterfaceLuid.Value = info.luid;
            // SAFETY: `row` is zero-initialized with `InterfaceLuid` populated.
            let status = unsafe { GetIfEntry2(&mut row) };
            if status == NO_ERROR {
                out.push(InterfaceSample {
                    luid: info.luid,
                    in_octets: row.InOctets,
                    out_octets: row.OutOctets,
                });
            } else {
                needs_rescan = true;
            }
        }

        if needs_rescan {
            self.ctx.dirty.store(true, Ordering::Release);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rate::RateTracker;

    struct FakeSampler {
        adapters: Vec<AdapterInfo>,
        ticks: Vec<Vec<InterfaceSample>>,
        cursor: usize,
    }

    impl AdapterSampler for FakeSampler {
        fn list_all_adapters(&mut self) -> Result<Vec<AdapterInfo>> {
            Ok(self.adapters.clone())
        }

        fn selected_adapters(&self) -> &[AdapterInfo] {
            &self.adapters
        }

        fn refresh_if_needed(&mut self, _force: bool) -> Result<bool> {
            Ok(false)
        }

        fn sample(&mut self, out: &mut Vec<InterfaceSample>) -> Result<()> {
            out.clear();
            if let Some(tick) = self.ticks.get(self.cursor) {
                out.extend_from_slice(tick);
                self.cursor += 1;
            }
            Ok(())
        }
    }

    #[test]
    fn fake_sampler_drives_rate_tracker() {
        let mut sampler = FakeSampler {
            adapters: vec![AdapterInfo {
                luid: 42,
                index: 7,
                name: String::from("Wi-Fi"),
                description: String::from("Fake Wi-Fi"),
                if_type: crate::rate::IF_TYPE_IEEE80211,
                oper_status_up: true,
                is_loopback: false,
                is_tunnel: false,
                is_hardware: true,
            }],
            ticks: vec![
                vec![InterfaceSample {
                    luid: 42,
                    in_octets: 1_000,
                    out_octets: 500,
                }],
                vec![InterfaceSample {
                    luid: 42,
                    in_octets: 1_001_000,
                    out_octets: 250_500,
                }],
            ],
            cursor: 0,
        };

        let mut tracker = RateTracker::new(0.0);
        let mut buf = Vec::with_capacity(8);

        assert!(sampler.sample(&mut buf).is_ok());
        let first = tracker.update(&buf, Duration::from_secs(1));
        assert_eq!(first.down_bps, 0.0);
        assert_eq!(first.up_bps, 0.0);

        assert!(sampler.sample(&mut buf).is_ok());
        let second = tracker.update(&buf, Duration::from_secs(1));
        assert!((second.down_bps - 1_000_000.0).abs() < 1e-6);
        assert!((second.up_bps - 250_000.0).abs() < 1e-6);
    }
}
