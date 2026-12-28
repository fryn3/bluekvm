//! Use performance counter timestamps, per-thread CPU times and Windows PDH GPU counters.

use std::collections::HashMap;
use std::sync::OnceLock;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HLOCAL, LocalFree};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NO_INSTANCE, PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_INVALID_DATA, PDH_MORE_DATA, PDH_NO_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW, QueryPerformanceCounter, QueryPerformanceFrequency,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, GetProcessTimes, GetThreadDescription, GetThreadTimes, OpenThread,
    THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::core::w;

use super::{GpuSample, group};

/// Store the window thread ID separately from the process ID.
static MAIN_THREAD: OnceLock<u32> = OnceLock::new();

/// Use the same performance counter clock as Media Foundation.
pub fn monotonic() -> f64 {
    static FREQUENCY: OnceLock<f64> = OnceLock::new();
    let frequency = *FREQUENCY.get_or_init(|| {
        let mut f = 0i64;
        let _ = unsafe { QueryPerformanceFrequency(&mut f) };
        f.max(1) as f64
    });
    let mut now = 0i64;
    let _ = unsafe { QueryPerformanceCounter(&mut now) };
    now as f64 / frequency
}

fn seconds(t: FILETIME) -> f64 {
    ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7
}

/// Elapsed process CPU time in seconds.
pub fn process_cpu() -> f64 {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    match unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) } {
        Ok(()) => seconds(kernel) + seconds(user),
        Err(_) => 0.0,
    }
}

/// Initialize on the UI thread before starting the metrics worker.
pub fn remember_main_thread() {
    let _ = MAIN_THREAD.set(unsafe { GetCurrentThreadId() });
}

/// Group cumulative CPU times for live threads. Account for lost or unnamed threads separately.
pub fn thread_times() -> HashMap<&'static str, f64> {
    let mut times = HashMap::new();
    let (pid, main) = (std::process::id(), MAIN_THREAD.get().copied());
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }) else { return times };
    let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut more = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid
            && let Some((name, spent)) = thread_time(entry.th32ThreadID)
            && let Some(g) = group(Some(entry.th32ThreadID) == main, &name)
        {
            *times.entry(g).or_insert(0.0) += spent;
        }
        more = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    times
}

/// Resolve the thread name and CPU time unless it has already exited.
fn thread_time(tid: u32) -> Option<(String, f64)> {
    unsafe {
        let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, tid).ok()?;
        let name = match GetThreadDescription(handle) {
            Ok(text) => {
                let name = text.to_string().unwrap_or_default();
                let _ = LocalFree(Some(HLOCAL(text.0 as _)));
                name
            }
            Err(_) => String::new(),
        };
        let (mut created, mut exited, mut kernel, mut user) = Default::default();
        let spent = GetThreadTimes(handle, &mut created, &mut exited, &mut kernel, &mut user).ok();
        let _ = CloseHandle(handle);
        spent.map(|()| (name, seconds(kernel) + seconds(user)))
    }
}

/// Handle absent or invalid GPU counters gracefully.
const NOTHING: [u32; 4] = [0, PDH_CSTATUS_NO_INSTANCE, PDH_NO_DATA, PDH_INVALID_DATA];
const FAILED: &str = "GPU: Windows counters unavailable. See log.";
/// Allow accumulated engine counters above 100% before aggregation.
const NOCAP100: u32 = 0x8000;

/// Measure this process's GPU engine utilization through PDH.
#[derive(Default)]
pub struct Gpu {
    query: Option<(PDH_HQUERY, PDH_HCOUNTER)>,
    /// Map adapter LUIDs to display names.
    names: Option<HashMap<String, String>>,
    /// Avoid retrying an unavailable counter every second.
    failed: bool,
}

impl Gpu {
    pub(super) fn sample(&mut self) -> GpuSample {
        if self.failed {
            return GpuSample::unavailable(FAILED);
        }
        let usage = match self.collect() {
            Ok(usage) => usage,
            Err(e) => {
                log::info!("metrics: GPU counters unavailable: {e}");
                self.failed = true;
                return GpuSample::unavailable(FAILED);
            }
        };
        let Some(usage) = usage else { return GpuSample::unavailable("GPU: …") };
        let Some((luid, percent)) = usage.iter().max_by(|a, b| a.1.total_cmp(b.1)) else {
            return GpuSample::unavailable("GPU: no device opened by this process");
        };
        let names = self.names.get_or_insert_with(adapter_names);
        let name = names.get(&luid.to_lowercase()).map(|n| format!(" {n}")).unwrap_or_default();
        GpuSample::measured(&format!("GPU{name}"), *percent)
    }

    /// Report the busiest engine group per adapter after establishing a baseline.
    fn collect(&mut self) -> Result<Option<HashMap<String, f64>>, String> {
        let check = |status: u32| if status == 0 { Ok(()) } else { Err(format!("PDH 0x{status:08X}")) };
        unsafe {
            let Some((query, counter)) = self.query else {
                let mut query = PDH_HQUERY::default();
                check(PdhOpenQueryW(None, 0, &mut query))?;
                // Select this process by its PID in the counter instance name.
                let mut counter = PDH_HCOUNTER::default();
                let added =
                    check(PdhAddEnglishCounterW(query, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut counter))
                        .and_then(|()| check(PdhCollectQueryData(query)));
                if let Err(e) = added {
                    PdhCloseQuery(query);
                    return Err(e);
                }
                self.query = Some((query, counter));
                return Ok(None);
            };
            check(PdhCollectQueryData(query))?;
            let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NOCAP100);
            let (mut size, mut count) = (0u32, 0u32);
            let status = PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, None);
            if NOTHING.contains(&status) {
                return Ok(Some(HashMap::new()));
            }
            if status != PDH_MORE_DATA {
                check(status)?;
            }
            // Align counter entries containing doubles.
            let mut buffer = vec![0u64; size as usize / 8 + 1];
            let items = buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            check(PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, Some(items)))?;
            let prefix = format!("pid_{}_", std::process::id());
            let mut engines: HashMap<(String, String), f64> = HashMap::new();
            for item in std::slice::from_raw_parts(items, count as usize) {
                let name = item.szName.to_string().unwrap_or_default();
                // PDH_CSTATUS_VALID_DATA, PDH_CSTATUS_NEW_DATA
                if !name.starts_with(&prefix) || item.FmtValue.CStatus > 1 {
                    continue;
                }
                if let Some(key) = engine(&name) {
                    *engines.entry(key).or_insert(0.0) += item.FmtValue.Anonymous.doubleValue;
                }
            }
            let mut usage: HashMap<String, f64> = HashMap::new();
            for ((luid, _), percent) in engines {
                let u = usage.entry(luid).or_insert(0.0);
                *u = u.max(percent);
            }
            Ok(Some(usage))
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if let Some((query, _)) = self.query.take() {
            unsafe { PdhCloseQuery(query) };
        }
    }
}

/// Extract the adapter LUID and engine type from a matching counter name.
fn engine(name: &str) -> Option<(String, String)> {
    let mut luid = name[name.find("luid_")? + 5..].splitn(3, '_');
    let (high, low) = (luid.next()?, luid.next()?);
    let kind = &name[name.rfind("engtype_")? + 8..];
    Some((format!("{high}_{low}"), kind.to_owned()))
}

/// Resolve the counter's hexadecimal LUID to the display adapter name.
fn adapter_names() -> HashMap<String, String> {
    let mut names = HashMap::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return names };
    for i in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else { break };
        if let Ok(desc) = unsafe { adapter.GetDesc1() } {
            let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            let luid = desc.AdapterLuid;
            names.insert(
                format!("0x{:08x}_0x{:08x}", luid.HighPart as u32, luid.LowPart),
                String::from_utf16_lossy(&desc.Description[..end]),
            );
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_name() {
        assert_eq!(
            engine("pid_1234_luid_0x00000000_0x0000C9D4_phys_0_eng_0_engtype_3D"),
            Some(("0x00000000_0x0000C9D4".into(), "3D".into()))
        );
        assert_eq!(engine("pid_1234_phys_0"), None);
    }
}
