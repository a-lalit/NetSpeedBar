#![deny(unsafe_op_in_unsafe_fn)]

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Power::{
    HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    UnregisterPowerSettingNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
};
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, REGISTER_NOTIFICATION_FLAGS, SetCoalescableTimer,
};

pub const SAMPLE_TIMER_ID: usize = 1;
pub const SAMPLE_INTERVAL_MS: u32 = 1000;
pub const SAMPLE_TOLERANCE_MS: u32 = 100;

/// Pure pause-reason state machine controlling whether the 1s sampling timer should run.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PauseState {
    pub hidden: bool,
    pub session_locked: bool,
    pub display_off: bool,
    pub suspended: bool,
}

impl PauseState {
    pub const fn is_active(self) -> bool {
        !self.hidden && !self.session_locked && !self.display_off && !self.suspended
    }
}

pub struct PowerNotifyGuard(HPOWERNOTIFY);

impl Drop for PowerNotifyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by RegisterPowerSettingNotification and has not been unregistered.
            let _ = unsafe { UnregisterPowerSettingNotification(self.0) };
        }
    }
}

pub struct WtsSessionGuard(HWND);

impl Drop for WtsSessionGuard {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: `self.0` was registered via WTSRegisterSessionNotification on this thread.
            let _ = unsafe { WTSUnRegisterSessionNotification(self.0) };
        }
    }
}

pub struct PowerWatcher {
    hwnd: HWND,
    timer_running: bool,
    interval_ms: u32,
    pause: PauseState,
    _display_guard: Option<PowerNotifyGuard>,
    _wts_guard: Option<WtsSessionGuard>,
}

impl PowerWatcher {
    pub fn new(hwnd: HWND) -> Self {
        // SAFETY: Registering for console display state (on/off/dimmed) notifications for `hwnd`.
        let disp_handle = unsafe {
            RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_CONSOLE_DISPLAY_STATE,
                REGISTER_NOTIFICATION_FLAGS(0), // DEVICE_NOTIFY_WINDOW_HANDLE
            )
        };
        let display_guard = disp_handle
            .ok()
            .filter(|h| !h.is_invalid())
            .map(PowerNotifyGuard);

        // SAFETY: Registering `hwnd` for session lock/unlock notifications.
        let wts_ok =
            unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }.is_ok();
        let wts_guard = wts_ok.then_some(WtsSessionGuard(hwnd));

        Self {
            hwnd,
            timer_running: false,
            interval_ms: SAMPLE_INTERVAL_MS,
            pause: PauseState::default(),
            _display_guard: display_guard,
            _wts_guard: wts_guard,
        }
    }

    pub fn set_hidden(&mut self, hidden: bool) -> bool {
        self.pause.hidden = hidden;
        self.reconcile_timer()
    }

    pub fn set_session_locked(&mut self, locked: bool) -> bool {
        self.pause.session_locked = locked;
        self.reconcile_timer()
    }

    pub fn set_display_off(&mut self, off: bool) -> bool {
        self.pause.display_off = off;
        self.reconcile_timer()
    }

    pub fn set_suspended(&mut self, suspended: bool) -> bool {
        self.pause.suspended = suspended;
        self.reconcile_timer()
    }

    pub fn sync_timer(&mut self) -> bool {
        self.reconcile_timer()
    }

    /// Updates the sampling interval, restarting the coalescable timer when active.
    pub fn set_interval_ms(&mut self, interval_ms: u32) {
        let interval_ms = interval_ms.clamp(250, 10_000);
        if interval_ms == self.interval_ms {
            return;
        }
        self.interval_ms = interval_ms;
        if self.timer_running {
            self.stop_timer();
            let _ = self.reconcile_timer();
        }
    }

    pub fn stop_timer(&mut self) {
        if self.timer_running {
            // SAFETY: Killing our own sampling timer if active.
            let _ = unsafe { KillTimer(Some(self.hwnd), SAMPLE_TIMER_ID) };
            self.timer_running = false;
        }
    }

    /// Returns true if the timer transitioned from stopped -> running (caller should reset baselines).
    fn reconcile_timer(&mut self) -> bool {
        let want_running = self.pause.is_active();
        if want_running && !self.timer_running {
            // SAFETY: Starting coalescable 1s timer with 100ms tolerance on `self.hwnd`.
            let timer_id = unsafe {
                SetCoalescableTimer(
                    Some(self.hwnd),
                    SAMPLE_TIMER_ID,
                    self.interval_ms,
                    None,
                    SAMPLE_TOLERANCE_MS,
                )
            };
            self.timer_running = timer_id != 0;
            return self.timer_running;
        }
        if !want_running && self.timer_running {
            self.stop_timer();
        }
        false
    }
}

impl Drop for PowerWatcher {
    fn drop(&mut self) {
        self.stop_timer();
    }
}

/// Opts the current process into Windows `EcoQoS` (efficiency cores) and below-normal priority.
pub fn enable_eco_qos() {
    // SAFETY: Getting pseudo-handle for current process (does not need CloseHandle).
    let proc_handle = unsafe { GetCurrentProcess() };
    let throttling = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    };
    // SAFETY: Valid sized PROCESS_POWER_THROTTLING_STATE struct passed to SetProcessInformation.
    let _ = unsafe {
        SetProcessInformation(
            proc_handle,
            ProcessPowerThrottling,
            std::ptr::from_ref::<PROCESS_POWER_THROTTLING_STATE>(&throttling).cast(),
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };
    // SAFETY: Lowering process priority class to BELOW_NORMAL_PRIORITY_CLASS so background ticks never contend.
    let _ = unsafe { SetPriorityClass(proc_handle, BELOW_NORMAL_PRIORITY_CLASS) };
}

/// Parses `GUID_CONSOLE_DISPLAY_STATE` from a `WM_POWERBROADCAST` (`PBT_POWERSETTINGCHANGE`) `lparam`.
/// Returns `Some(true)` if the display is off (`0`), `Some(false)` if on (`1`) or dimmed (`2`).
pub fn parse_display_off_setting(lparam: isize) -> Option<bool> {
    if lparam == 0 {
        return None;
    }
    let ptr = lparam as *const POWERBROADCAST_SETTING;
    // SAFETY: Windows guarantees `lparam` for PBT_POWERSETTINGCHANGE points to a valid POWERBROADCAST_SETTING.
    let setting = unsafe { &*ptr };
    if setting.PowerSetting != GUID_CONSOLE_DISPLAY_STATE || setting.DataLength < 4 {
        return None;
    }
    let state = u32::from_le_bytes([
        setting.Data[0],
        // SAFETY: `DataLength >= 4`, so `Data` has at least 4 initialized bytes in the trailing array.
        unsafe { *setting.Data.as_ptr().add(1) },
        // SAFETY: Same as above (`DataLength >= 4`).
        unsafe { *setting.Data.as_ptr().add(2) },
        // SAFETY: Same as above (`DataLength >= 4`).
        unsafe { *setting.Data.as_ptr().add(3) },
    ]);
    Some(state == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_state_requires_all_clear_to_run() {
        let mut p = PauseState::default();
        assert!(p.is_active());

        p.hidden = true;
        assert!(!p.is_active());

        p.hidden = false;
        p.session_locked = true;
        assert!(!p.is_active());

        p.session_locked = false;
        p.display_off = true;
        assert!(!p.is_active());

        p.display_off = false;
        p.suspended = true;
        assert!(!p.is_active());

        p.suspended = false;
        assert!(p.is_active());
    }
}
