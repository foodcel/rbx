//! Every call to Windows, one small function each. The one idea: no other file needs to know Windows.
//! Nothing here reads or writes in the Roblox app's process, or touches the mouse or the keyboard: it is started, sized, looked at and ended.

use std::collections::BTreeMap;
use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoInitializeEx};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::ProcessStatus::{
    K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_BINARY, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
    RegCloseKey, RegDeleteKeyValueW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW,
};
use windows_sys::Win32::System::StationsAndDesktops::*;
use windows_sys::Win32::System::SystemInformation::{
    GetLocalTime, GetSystemTimeAsFileTime, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, GUID};

/// The number of a window.
pub type Window = isize;

fn check(ok: BOOL) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// All sizes are the screen's own pixels, on every screen.
pub fn real_pixels() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// This thread, from now on, sees and makes windows on this desktop only. It is made when it is not there, and lives as long as a
/// program runs on it. Nobody sees it: Windows shows only its own desktop `Default`.
pub fn enter(desk: &str) -> Result<usize, String> {
    let name = wide(desk);
    let desk = unsafe { CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null()) };
    let done = if desk.is_null() { 0 } else { unsafe { SetThreadDesktop(desk) } };
    check(done).map_err(|e| format!("a desktop for the player: {e}"))?;
    Ok(desk as usize)
}

/// Does this on another desktop. Windows says nothing of a window, not even whose it is, to a thread that is not there.
pub fn on<T: Send>(desk: &str, what: impl FnOnce() -> T + Send) -> Result<T, String> {
    let (done, desk) = std::thread::scope(|s| {
        let there = s.spawn(|| enter(desk).map(|desk| (what(), desk)));
        there.join().unwrap_or_else(|_| Err("the look at a player's desktop broke off".into()))
    })?;
    // Only now, when no thread is on it any more. Else a program that looks often fills up with handles
    unsafe { CloseDesktop(desk as HDESK) };
    Ok(done)
}

/// A program that lives on when we end, and that has nothing to do with us: the child of Windows' own shell. So Task Manager shows it by
/// itself, and who ends us, or the job object of the agent's shell that we are in, does not end it, too.
pub fn start(exe: &Path, args: &str) -> io::Result<u32> {
    let shell = programs("explorer.exe").first().and_then(|pid| unsafe {
        let one = OpenProcess(PROCESS_CREATE_PROCESS, 0, *pid);
        (!one.is_null()).then(|| OwnedHandle::from_raw_handle(one))
    });
    start_with(exe, args, None, &[], None, shell.as_ref(), 0)
}

/// A child of ours. It gets none of our handles but `give`, under the same numbers: another one can be the output of this call, and whoever
/// reads that would wait for the child, too (kit's F147). `desk`: there, and on a hidden one after everything that the owner runs. `group`: what it belongs to
/// from its first moment on.
pub fn start_in(
    exe: &Path,
    args: &str,
    desk: Option<&str>,
    give: &[&OwnedHandle],
    group: Option<&Group>,
) -> io::Result<u32> {
    // What he sees he may play himself
    let class = if desk.is_some_and(|d| d != "Default") { BELOW_NORMAL_PRIORITY_CLASS } else { 0 };
    start_with(exe, args, desk, give, group, None, class)
}

/// On a hidden desktop, too, but not behind the owner's programs: for the few seconds of something that a start waits for. Behind them the browser
/// got 0.06 s of processor time in 27 s when they filled the PC (27 Dec 2026).
pub fn start_ahead(
    exe: &Path,
    args: &str,
    desk: &str,
    give: &[&OwnedHandle],
    group: &Group,
) -> io::Result<u32> {
    start_with(exe, args, Some(desk), give, Some(group), None, NORMAL_PRIORITY_CLASS)
}

fn start_with(
    exe: &Path,
    args: &str,
    desk: Option<&str>,
    give: &[&OwnedHandle],
    group: Option<&Group>,
    parent: Option<&OwnedHandle>,
    class: u32,
) -> io::Result<u32> {
    let give: Vec<HANDLE> = give.iter().map(|h| h.as_raw_handle()).collect();
    for h in &give {
        check(unsafe { SetHandleInformation(*h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) })?;
    }
    let mut room = [0usize; 32]; // Windows needs 48 bytes for one entry
    let list = room.as_mut_ptr().cast();
    let parent: Vec<HANDLE> = parent.iter().map(|p| p.as_raw_handle()).collect();
    let group: Vec<HANDLE> = group.iter().map(|g| g.0.as_raw_handle()).collect();
    let mut size = size_of_val(&room);
    check(unsafe { InitializeProcThreadAttributeList(list, 3, 0, &mut size) })?;
    for (what, all) in [
        (PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, &parent),
        (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &give),
        (PROC_THREAD_ATTRIBUTE_JOB_LIST, &group),
    ] {
        let (value, long, no) = (all.as_ptr().cast(), size_of_val(&all[..]), null_mut());
        if !all.is_empty() {
            check(unsafe {
                UpdateProcThreadAttribute(list, 0, what as usize, value, long, no, null())
            })?;
        }
    }
    let mut on = desk.map(|d| wide(format!("WinSta0\\{d}")));
    let mut create = |how: u32| unsafe {
        let mut line = wide(format!("\"{}\" {args}", exe.display()));
        let start = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                lpDesktop: on.as_mut().map_or(null_mut(), |d| d.as_mut_ptr()),
                ..Default::default()
            },
            lpAttributeList: list,
        };
        let mut made = PROCESS_INFORMATION::default();
        check(CreateProcessW(
            wide(exe).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            !give.is_empty() as BOOL,
            how | class | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
            null(),
            null(),
            &start.StartupInfo,
            &mut made,
        ))?;
        drop([made.hProcess, made.hThread].map(|h| OwnedHandle::from_raw_handle(h)));
        Ok(made.dwProcessId)
    };
    // Some shells do not let their children out (error 5): then it ends with that shell
    create(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| create(0))
}

#[cfg(test)]
pub fn is_normal(pid: u32) -> bool {
    let one = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    assert!(!one.is_null());
    let one = unsafe { OwnedHandle::from_raw_handle(one) };
    unsafe { GetPriorityClass(one.as_raw_handle()) == NORMAL_PRIORITY_CLASS }
}

/// All programs of one player: what we start in it, and whatever that starts. When its last handle closes, also because we were killed, Windows
/// ends every one of them. So nothing is left behind, and a program that is not in it is not ours.
pub struct Group(OwnedHandle);

impl Group {
    pub fn make(name: &str) -> io::Result<Group> {
        let one = unsafe { CreateJobObjectW(null(), wide(name).as_ptr()) };
        check(!one.is_null() as BOOL)?;
        let it = Group(unsafe { OwnedHandle::from_raw_handle(one) });
        let mut how = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        how.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let (what, size) = ((&raw const how).cast(), size_of_val(&how) as u32);
        check(unsafe {
            SetInformationJobObject(one, JobObjectExtendedLimitInformation, what, size)
        })?;
        Ok(it)
    }

    /// The one of this name that somebody else holds: to put into it, to set, to ask and to end (0xF).
    pub fn open(name: &str) -> Option<Group> {
        let one = unsafe { OpenJobObjectW(0xF, 0, wide(name).as_ptr()) };
        (!one.is_null()).then(|| Group(unsafe { OwnedHandle::from_raw_handle(one) }))
    }

    /// Is it one of these programs? Also while it ends: once `end` was called, `pids` names nobody any more.
    pub fn has(&self, pid: u32) -> bool {
        let one = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if one.is_null() {
            return false;
        }
        let (one, mut its) = (unsafe { OwnedHandle::from_raw_handle(one) }, 0);
        unsafe {
            IsProcessInJob(one.as_raw_handle(), self.0.as_raw_handle(), &mut its) != 0 && its != 0
        }
    }

    /// The programs that are in it now.
    pub fn pids(&self) -> Vec<u32> {
        let mut all = [0usize; 512]; // two counts, then the numbers
        let (to, size) = (all.as_mut_ptr().cast(), size_of_val(&all) as u32);
        let (one, what) = (self.0.as_raw_handle(), JobObjectBasicProcessIdList);
        unsafe { QueryInformationJobObject(one, what, to, size, null_mut()) };
        all[1..].iter().map(|pid| *pid as u32).take_while(|pid| *pid != 0).collect()
    }

    /// So many cores at most for all of them together, or `None`: as many as they like.
    pub fn slow(&self, cores: Option<f64>) -> io::Result<()> {
        let mut how = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
        if let Some(cores) = cores {
            let all = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            how.ControlFlags =
                JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP;
            how.Anonymous.CpuRate = (cores / all * 10_000.0).clamp(1.0, 10_000.0) as u32;
        }
        let (what, size) = ((&raw const how).cast(), size_of_val(&how) as u32);
        let (one, kind) = (self.0.as_raw_handle(), JobObjectCpuRateControlInformation);
        check(unsafe { SetInformationJobObject(one, kind, what, size) })
    }

    #[cfg(test)]
    pub fn is_slow(&self) -> bool {
        let mut how = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
        let (to, size) = ((&raw mut how).cast(), size_of_val(&how) as u32);
        let (one, what) = (self.0.as_raw_handle(), JobObjectCpuRateControlInformation);
        unsafe { QueryInformationJobObject(one, what, to, size, null_mut()) };
        how.ControlFlags != 0
    }

    /// Windows takes the memory back that they do not use right now. What they need again they get again, without a word.
    pub fn shrink(&self) {
        for pid in self.pids() {
            let one = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA, 0, pid) };
            if !one.is_null() {
                let one = unsafe { OwnedHandle::from_raw_handle(one) };
                unsafe { K32EmptyWorkingSet(one.as_raw_handle()) };
            }
        }
    }

    /// Ends them all, and waits until they are gone: who lets go of the group before that can no longer tell whose a program is. On a full PC a client
    /// took longer than 15 s (27 Dec 2026). shortcut: about 2 minutes at most, for the owner's login file is shut as long
    pub fn end(&self) {
        let pids = self.pids();
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 0) };
        let gone = || {
            let mut left = false;
            all_programs(|one| left |= pids.contains(&one.th32ProcessID));
            (!left).then_some(())
        };
        soon(600, 20, gone).or_else(|| soon(430, 250, gone));
    }
}

/// The Roblox app that a link would open.
pub fn roblox() -> Result<PathBuf, String> {
    if cfg!(test) {
        return Ok(crate::log::roblox().join(crate::app::APP));
    }
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let key = wide("Software\\Classes\\roblox-player\\shell\\open\\command");
    let to = text.as_mut_ptr().cast();
    let done = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            null(),
            RRF_RT_REG_SZ,
            null_mut(),
            to,
            &mut size,
        )
    };
    let text = String::from_utf16_lossy(&text);
    let app = text.split('"').nth(1).map(PathBuf::from).filter(|p| done == 0 && p.is_file());
    app.ok_or("the Roblox app is not installed on this PC".into())
}

/// A text of the user's in the registry, or none.
pub fn keep(key: &str, name: &str, text: Option<&str>) -> Result<(), String> {
    let (key, name) = (wide(key), wide(name));
    let done = match text.map(wide) {
        Some(text) => unsafe {
            let size = text.len() as u32 * 2;
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                text.as_ptr().cast(),
                size,
            )
        },
        None => match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
        {
            ERROR_FILE_NOT_FOUND => 0,
            other => other,
        },
    };
    if done == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(done as i32).to_string()) }
}

/// An object of Windows' sound service: a table of functions that take whole words. As in kit.
struct Com(*mut c_void);

impl Com {
    /// Function `n` of its table. None of them takes more than four words; Windows does not look at those too many.
    unsafe fn call(&self, n: usize, words: &[usize]) -> bool {
        type F = unsafe extern "system" fn(*mut c_void, usize, usize, usize, usize) -> i32;
        let mut w = [0; 4];
        w[..words.len()].copy_from_slice(words);
        let [a, b, c, d] = w;
        unsafe { (*(*(self.0 as *const *const F)).add(n))(self.0, a, b, c, d) >= 0 }
    }

    /// The object that function `n` hands out; its place is the word behind `words`.
    unsafe fn get(&self, n: usize, words: &[usize]) -> Option<Com> {
        let mut out = null_mut::<c_void>();
        let all = [words, &[&raw mut out as usize]].concat();
        (unsafe { self.call(n, &all) } && !out.is_null()).then(|| Com(out))
    }

    unsafe fn number(&self, n: usize) -> u32 {
        let mut out = 0u32;
        unsafe { self.call(n, &[&raw mut out as usize]) };
        out
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { self.call(2, &[]) };
    }
}

/// The switches in Windows' own mixer of all sounds that these programs make. Function 5 sets the mute, 6 tells it.
fn voices(pids: &[u32]) -> Vec<Com> {
    const DEVICES: GUID = GUID::from_u128(0xBCDE0395_E52F_467C_8E3D_C4579291692E);
    const LIST: GUID = GUID::from_u128(0xA95664D2_9614_4F35_A746_DE8DB63617E6);
    const SESSIONS: GUID = GUID::from_u128(0x77AA99A0_1BD6_484F_8BC7_2C654C9A9B6F);
    const SESSION: GUID = GUID::from_u128(0xBFB7FF88_7239_4FC9_8FA2_07C950BE9C6D);
    const VOLUME: GUID = GUID::from_u128(0x87CE5498_68D6_44E5_9215_6DA47EF883D8);
    let id = |g: &'static GUID| &raw const *g as usize;
    let (mut list, mut all) = (null_mut(), vec![]);
    unsafe {
        CoInitializeEx(null(), 0);
        if CoCreateInstance(&DEVICES, null_mut(), CLSCTX_ALL, &LIST, &mut list) < 0 {
            return all;
        }
        let Some(devices) = Com(list).get(3, &[0, 1]) else { return all };
        for n in 0..devices.number(3) as usize {
            let sessions = devices.get(4, &[n]).and_then(|d| d.get(3, &[id(&SESSIONS), 23, 0]));
            let Some(sessions) = sessions.and_then(|s| s.get(5, &[])) else { continue };
            for one in 0..sessions.number(3) as usize {
                let one = sessions.get(4, &[one]).and_then(|s| s.get(0, &[id(&SESSION)]));
                let its = one.filter(|s| pids.contains(&s.number(14)));
                all.extend(its.and_then(|s| s.get(0, &[id(&VOLUME)])));
            }
        }
    }
    all
}

const MIXER: &str =
    r"Software\Microsoft\Internet Explorer\LowRegistry\Audio\PolicyConfig\PropertyStore";

/// What Windows' mixer keeps for the next start of a program of this file name: is it silent? By the place of that note.
fn kept_mutes(exe: &str) -> BTreeMap<String, Option<Vec<u8>>> {
    let get = |key: &str, name: Option<&str>, kind| {
        let (key, name, mut room) = (wide(key), name.map(wide), [0u8; 2048]);
        let (name, to) = (name.as_ref().map_or(null(), |n| n.as_ptr()), room.as_mut_ptr().cast());
        let (none, mut size) = (null_mut(), room.len() as u32);
        let done = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name, kind, none, to, &mut size)
        };
        (done == 0).then(|| room[..size as usize].to_vec())
    };
    let (mut all, mut root): (_, HKEY) = (BTreeMap::new(), null_mut());
    let end: Vec<u8> = format!("\\{exe}%b").encode_utf16().flat_map(u16::to_le_bytes).collect();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(MIXER).as_ptr(), 0, KEY_READ, &mut root) != 0 {
            return all;
        }
        for n in 0.. {
            let (mut name, mut long, no) = ([0u16; 256], 256, null_mut());
            if RegEnumKeyExW(
                root,
                n,
                name.as_mut_ptr(),
                &mut long,
                null(),
                no,
                null_mut(),
                null_mut(),
            ) != 0
            {
                break;
            }
            let key = format!("{MIXER}\\{}", String::from_utf16_lossy(&name[..long as usize]));
            let whose = get(&key, None, RRF_RT_REG_SZ).unwrap_or_default();
            if whose.windows(end.len()).any(|w| w == end) {
                let key = format!(r"{key}\{{219ED5A0-9CBF-4F3A-B927-37C9E5C5F14F}}");
                let mute = get(&key, Some("5"), RRF_RT_REG_BINARY);
                all.insert(key, mute);
            }
        }
        RegCloseKey(root);
    }
    all
}

/// What the mixer's notes said before a mute of ours, and when that was.
pub type Before = Mutex<Option<(BTreeMap<String, Option<Vec<u8>>>, Instant)>>;

/// Switches the sound of these running programs off, all of them of this file name. Windows would keep that for their path, and the owner's own
/// Roblox has the same one: so its note is put back, and whatever starts later has its sound (seen on 26 Dec 2026). Windows writes it up to
/// 5 s after the mute: so this is called again and again, and waits for nothing. Without `pids` it only puts back.
pub fn silence(pids: &[u32], exe: &str, before: &Before) {
    let mut before = before.lock().unwrap_or_else(|broke| broke.into_inner());
    let mut loud = if pids.is_empty() { vec![] } else { voices(pids) };
    loud.retain(|one| unsafe { one.number(6) } == 0);
    if !loud.is_empty() {
        // From before the first mute: a later look would take that one for the owner's wish
        let was = before.take().map_or_else(|| kept_mutes(exe), |b| b.0);
        for one in loud {
            unsafe { one.call(5, &[1]) };
        }
        *before = Some((was, Instant::now()));
    }
    let Some((was, at)) = &*before else { return };
    // Three times as long as Windows took (27 Dec 2026), for a slow PC. A mute of the owner's own in that time counts only until he closes Roblox
    let late = at.elapsed() > Duration::from_secs(15);
    for (key, now) in kept_mutes(exe) {
        let old = was.get(&key).cloned().flatten();
        if now == old {
            continue;
        }
        let (key, name) = (wide(key), wide("5"));
        let (key, name) = (key.as_ptr(), name.as_ptr());
        // Does it fail, the next call tries again
        unsafe {
            match old {
                Some(old) => {
                    let (from, size) = (old.as_ptr().cast(), old.len() as u32);
                    RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_BINARY, from, size)
                }
                None => RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name),
            }
        };
    }
    if late {
        *before = None;
    }
}

/// Who has a window here, also a hidden one.
#[cfg(test)]
pub fn owners() -> Vec<u32> {
    unsafe extern "system" fn each(w: HWND, all: LPARAM) -> BOOL {
        unsafe { (*(all as *mut Vec<u32>)).push(pid(w as Window)) };
        1
    }
    let mut all: Vec<u32> = vec![];
    unsafe { EnumWindows(Some(each), &raw mut all as LPARAM) };
    all.sort_unstable();
    all.dedup();
    all
}

/// Every running program of this file name.
pub fn programs(name: &str) -> Vec<u32> {
    let mut all = vec![];
    all_programs(|one| {
        let long = one.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
        if String::from_utf16_lossy(&one.szExeFile[..long]).eq_ignore_ascii_case(name) {
            all.push(one.th32ProcessID);
        }
    });
    all
}

fn all_programs(mut see: impl FnMut(&PROCESSENTRY32W)) {
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        let mut one =
            PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut one);
        while more != 0 {
            see(&one);
            more = Process32NextW(list, &mut one);
        }
        CloseHandle(list);
    }
}

pub fn is_program(pid: u32, name: &str) -> bool {
    programs(name).contains(&pid)
}

/// Ends it, if it is this program. Its number could belong to another one by now.
pub fn kill(pid: u32, name: &str) {
    unsafe {
        let one = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !one.is_null() {
            if is_program(pid, name) {
                TerminateProcess(one, 0);
            }
            CloseHandle(one);
        }
    }
}

/// Milliseconds since it was started. `None`: it is gone, or nobody may know.
pub fn age(pid: u32) -> Option<u64> {
    let mut times = [FILETIME::default(); 4];
    let [born, ended, kernel, user] = &mut times;
    let mut now = FILETIME::default();
    let done = unsafe {
        let one = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        let done = !one.is_null() && GetProcessTimes(one, born, ended, kernel, user) != 0;
        CloseHandle(one);
        GetSystemTimeAsFileTime(&mut now);
        done
    };
    let whole = |t: &FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    let lives = done && whole(&times[1]) == 0;
    lives.then(|| whole(&now).saturating_sub(whole(&times[0])) / 10_000)
}

/// Mutexes of these names, held by this thread until they are dropped. `None`: one of them is somebody else's.
pub fn take_names(names: &[&str]) -> Option<Vec<OwnedHandle>> {
    let take = |name: &&str| unsafe {
        let one = CreateMutexW(null(), 1, wide(name).as_ptr());
        let new = GetLastError() != ERROR_ALREADY_EXISTS;
        let one = (!one.is_null()).then(|| OwnedHandle::from_raw_handle(one))?;
        new.then_some(one)
    };
    names.iter().map(take).collect()
}

/// Bytes that programs can still have without slowing the PC down.
pub fn free_memory() -> u64 {
    let mut m =
        MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) };
    m.ullAvailPhys
}

/// MB of this program that are in memory now.
pub fn memory(pid: u32) -> usize {
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        let one =
            OwnedHandle::from_raw_handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid));
        K32GetProcessMemoryInfo(one.as_raw_handle(), &mut m, size_of_val(&m) as u32);
    }
    m.WorkingSetSize >> 20
}

/// The windows of this class and title: those that can be seen or lie in the taskbar, or with `hidden` the others.
pub fn windows(class: &str, title: &str, hidden: bool) -> Vec<Window> {
    let (class, title) = (wide(class), wide(title));
    let (mut all, mut last) = (vec![], null_mut());
    // Windows can change their order meanwhile: never look for ever
    for _ in 0..100 {
        last = unsafe { FindWindowExW(null_mut(), last, class.as_ptr(), title.as_ptr()) };
        if last.is_null() {
            break;
        }
        if is_there(last as Window) != hidden {
            all.push(last as Window);
        }
    }
    all
}

pub fn is_there(w: Window) -> bool {
    unsafe { IsWindowVisible(w as HWND) != 0 }
}

pub fn pid(w: Window) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(w as HWND, &mut pid) };
    pid
}

fn outside(w: Window) -> RECT {
    let mut r = RECT::default();
    unsafe { GetWindowRect(w as HWND, &mut r) };
    r
}

fn inside(w: Window) -> (i32, i32) {
    let mut r = RECT::default();
    unsafe { GetClientRect(w as HWND, &mut r) };
    (r.right, r.bottom)
}

/// What the game sees of its window when nobody asks for more.
const USUAL: (i32, i32) = (1280, 720);

/// Can the game draw, and in this size?
pub fn has_size(w: Window, size: Option<(i32, i32)>) -> bool {
    is_there(w) && inside(w) == size.unwrap_or(USUAL)
}

/// `size`: what the game shall see of it, else the usual one. `stay`: it does not go to the corner, for the owner sees it.
pub fn set_size(w: Window, size: Option<(i32, i32)>, stay: bool) {
    let h = w as HWND;
    unsafe {
        ShowWindow(h, SW_SHOWNOACTIVATE);
        let (r, (wide, high)) = (outside(w), inside(w));
        let edge = (r.right - r.left - wide, r.bottom - r.top - high);
        let (wide, high) = size.unwrap_or(USUAL);
        // Without SENDCHANGING the app would answer "800 x 600 at least"
        let how = SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_NOZORDER;
        let how = if stay { how | SWP_NOMOVE } else { how };
        SetWindowPos(h, null_mut(), 0, 0, wide + edge.0, high + edge.1, how);
    }
}

/// What a window shows, without its frame: 4 bytes a dot (blue, green, red, nothing), top row first.
pub struct Raw {
    pub wide: i32,
    pub high: i32,
    dots: Vec<u32>,
}

impl Raw {
    /// Nothing is drawn yet, or the window is dead.
    pub fn is_flat(&self) -> bool {
        self.dots.iter().all(|d| d & 0xff_ffff == self.dots[0] & 0xff_ffff)
    }
}

pub fn look(w: Window) -> Result<Raw, String> {
    let h = w as HWND;
    let (r, (wide, high)) = (outside(w), inside(w));
    let (all, tall) = (r.right - r.left, r.bottom - r.top);
    if wide < 1 || high < 1 {
        return Err("the game's window has no size: it is minimised or gone".into());
    }
    let mut corner = POINT::default();
    let head = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: all,
        biHeight: -tall, // top row first
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
    let mut dots = vec![0u32; (all * tall) as usize];
    let done = unsafe {
        ClientToScreen(h, &mut corner);
        let screen = GetDC(null_mut());
        let (on, map) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, all, tall));
        let old = SelectObject(on, map);
        let done = PrintWindow(h, on, 2); // PW_RENDERFULLCONTENT: also what the graphics card draws
        SelectObject(on, old);
        let to = dots.as_mut_ptr().cast();
        let rows =
            GetDIBits(on, map, 0, tall as u32, to, (&raw const info).cast_mut(), DIB_RGB_COLORS);
        DeleteObject(map);
        DeleteDC(on);
        ReleaseDC(null_mut(), screen);
        done != 0 && rows == tall
    };
    if !done {
        return Err("Windows gives no picture of the game's window".into());
    }
    let (left, top) = ((corner.x - r.left).max(0), (corner.y - r.top).max(0));
    let (wide, high) = (wide.min(all - left), high.min(tall - top));
    let row = |y: i32| ((top + y) * all + left) as usize;
    let dots = (0..high).flat_map(|y| &dots[row(y)..row(y) + wide as usize]).copied().collect();
    Ok(Raw { wide, high, dots })
}

/// The piece `[x, y, wide, high]` (shares of the whole) in its own size, or all of it, `most` wide at most, as a new file: a PNG when its
/// name ends so, else a JPEG. By GDI+, which every Windows has. Gives the new size.
pub fn picture(
    from: &Raw,
    piece: Option<[f64; 4]>,
    most: f64,
    to: &Path,
) -> Result<(i32, i32), String> {
    use std::result::Result::Ok; // GDI+ has an `Ok` of its own
    use windows_sys::Win32::Graphics::GdiPlus::*;
    const RGB24: i32 = 0x21808;
    const RGB32: i32 = 0x22009;
    let png = to.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
    // Windows' own numbers for its two writers.
    let kind =
        GUID::from_u128(0x557cf400_1a04_11d3_9a73_0000f81ef32e + ((if png { 6 } else { 1 }) << 96));
    let start = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
    let (mut token, mut old, mut new, mut on) = (0, null_mut(), null_mut(), null_mut());
    let (w, h) = (from.wide as f64, from.high as f64);
    // A piece may hang out of the view
    let piece = piece.map(|[x, y, wide, high]| {
        let (l, t) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        let (r, b) = ((x + wide).clamp(l, 1.0), (y + high).clamp(t, 1.0));
        [l * w, t * h, (r - l) * w, (b - t) * h]
    });
    let by = if piece.is_none() { (most / w).min(1.0) } else { 1.0 };
    let [x, y, w, h] = piece.unwrap_or([0.0, 0.0, w, h]);
    let [x, y, w, h, tw, th] = [x, y, w, h, w * by, h * by].map(|n| n.round() as i32);
    if tw < 1 || th < 1 {
        return Err("this piece of the screen has no size, or lies outside the view".into());
    }
    let status = unsafe {
        GdiplusStartup(&mut token, &start, null_mut());
        let dots = from.dots.as_ptr().cast();
        GdipCreateBitmapFromScan0(from.wide, from.high, from.wide * 4, RGB32, dots, &mut old);
        GdipCreateBitmapFromScan0(tw, th, 0, RGB24, null(), &mut new);
        GdipGetImageGraphicsContext(new.cast(), &mut on);
        GdipSetInterpolationMode(on, InterpolationModeHighQualityBicubic);
        GdipSetPixelOffsetMode(on, PixelOffsetModeHalf);
        let (all, no) = (old.cast(), null_mut());
        GdipDrawImageRectRectI(on, all, 0, 0, tw, th, x, y, w, h, UnitPixel, null(), 0, no);
        // Whatever went wrong before, this call says it: each one gets what the last one made.
        let status = GdipSaveImageToFile(new.cast(), wide(to).as_ptr(), &kind, null());
        GdipDeleteGraphics(on);
        GdipDisposeImage(new.cast());
        GdipDisposeImage(old.cast());
        GdiplusShutdown(token);
        status
    };
    match status {
        0 => Ok((tw, th)),
        n => Err(format!("Windows cannot make the picture {} (GDI+: {n})", to.display())),
    }
}

/// The words in a picture, by the reader that is in Windows. It takes about 1.3 s. A picture 640 wide is too small for it, 960 is not
/// (27 Dec 2026).
pub fn words(picture: &Path) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into());
    let shell = Path::new(&root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let said = std::process::Command::new(shell)
        .args(["-NoProfile", "-NonInteractive", "-Command", include_str!("read.ps1")])
        .env("RBX_PICTURE", picture.to_string_lossy().replace('/', "\\")) // it knows no other sign
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Windows' reader does not start: {e}"))?;
    if !said.status.success() {
        return Err(format!("Windows cannot read {}", picture.display()));
    }
    Ok(String::from_utf8_lossy(&said.stdout).into())
}

/// Like `2026-12-27`, by the clock on the wall.
pub fn today() -> String {
    let mut t = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut t) };
    format!("{}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

/// Opens it if nobody writes in it: other readers do not matter.
pub fn pin(path: &Path) -> io::Result<File> {
    File::options().read(true).share_mode(1).open(path) // FILE_SHARE_READ
}

/// Nobody else can open this file until it is dropped. `None`: somebody has it open.
pub fn shut(path: &Path) -> Option<File> {
    File::options().read(true).share_mode(0).open(path).ok()
}

/// A lock that Windows takes back when its holder dies. `None`: somebody has it.
pub fn lock(path: &Path) -> Option<File> {
    let file = File::options().create(true).truncate(false).write(true).open(path).ok()?;
    file.try_lock().ok().map(|()| file)
}

/// The same for who shall keep it: others only try it for a moment, to see whether somebody has it.
pub fn lock_soon(path: &Path) -> Option<File> {
    soon(10, 20, || lock(path))
}

/// Asks so many times, with a pause of so many ms behind each no.
pub fn soon<T>(times: u32, pause: u64, what: impl Fn() -> Option<T>) -> Option<T> {
    (0..times).find_map(|_| {
        what().or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(pause));
            None
        })
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DebugActiveProcess(pid: u32) -> BOOL;
        fn DebugActiveProcessStop(pid: u32) -> BOOL;
    }

    /// While `what` runs, this program does not come to its end, whoever ends it: Windows waits for a word of its debugger, which is us.
    pub fn held(pid: u32, what: impl FnOnce()) {
        check(unsafe { DebugActiveProcess(pid) }).unwrap();
        what();
        check(unsafe { DebugActiveProcessStop(pid) }).unwrap();
    }

    /// A window like the Roblox app's, for the stand-in.
    pub fn roblox_window() {
        roblox_window_that_says("Roblox", 99);
    }

    pub fn roblox_window_that_says(words: &str, wide_as: i32) {
        unsafe extern "system" fn all(w: HWND, what: u32, a: WPARAM, b: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(w, what, a, b) }
        }
        let (class, title, no) = (wide("WINDOWSCLIENT"), wide("Roblox"), null_mut());
        let kind = WNDCLASSW {
            lpfnWndProc: Some(all),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        let (how, more) = (WS_OVERLAPPEDWINDOW | WS_VISIBLE, WS_EX_NOACTIVATE);
        unsafe {
            RegisterClassW(&kind);
            let all = CreateWindowExW(
                more,
                class.as_ptr(),
                title.as_ptr(),
                how,
                0,
                0,
                800,
                600,
                no,
                no,
                no,
                null(),
            );
            // Something to see in it
            let (button, how) = (wide("BUTTON"), WS_CHILD | WS_VISIBLE);
            let button = CreateWindowExW(
                0,
                button.as_ptr(),
                wide(words).as_ptr(),
                how,
                9,
                9,
                wide_as,
                99,
                all,
                no,
                no,
                null(),
            );
            let letters = wide("Segoe UI");
            let font = CreateFontW(26, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, letters.as_ptr());
            SendMessageW(button, WM_SETFONT, font as WPARAM, 1);
        }
    }

    /// Lets this thread's window live for so many ms.
    pub fn live_for(ms: u128) {
        let (began, mut one) = (std::time::Instant::now(), MSG::default());
        while began.elapsed().as_millis() < ms {
            while unsafe { PeekMessageW(&mut one, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe { DispatchMessageW(&one) };
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A sound without end, of zeros: nobody hears it. `false`: it ends.
    pub fn hum(on: bool) {
        #[link(name = "winmm", kind = "raw-dylib")]
        unsafe extern "system" {
            fn PlaySoundW(sound: *const u8, none: usize, how: u32) -> BOOL;
        }
        // A second of nothing: mono, 8000 Hz, 16 bits
        let mut wav = b"RIFF\xa4\x3e\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x80\x3e\0\0".to_vec();
        wav.resize(44 + 16_000, 0);
        let sound = if on { wav.leak().as_ptr() } else { null() };
        unsafe { PlaySoundW(sound, 0, 0xD) }; // from memory, over and over, and go on
    }

    /// Of each sound of these programs: 1 when it is muted.
    pub fn quiet(pids: &[u32]) -> Vec<u32> {
        voices(pids).iter().map(|v| unsafe { v.number(6) }).collect()
    }

    /// The mixer's notes of a program of the tests: they would stay for ever.
    pub fn forget(exe: &str) {
        use windows_sys::Win32::System::Registry::RegDeleteTreeW;
        for key in kept_mutes(exe).keys() {
            let key = key.rsplit_once('\\').unwrap().0;
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) };
        }
    }

    /// Red when a player that is out of sight can be heard, when Windows remembers the mute, so that the owner's own Roblox has no sound the next
    /// time, or when one player's mute waits for the note of another one's.
    #[test]
    fn silent_and_not_remembered() {
        let (me, exe) = ([std::process::id()], std::env::current_exe().unwrap());
        let exe = exe.file_name().unwrap().to_str().unwrap();
        forget(exe); // what is left of a run before that broke off
        hum(true);
        let Some(before) = soon(50, 20, || Some(quiet(&me)).filter(|q| !q.is_empty())) else {
            return println!("no loudspeaker here: not tested");
        };
        let (was, mixer) = (kept_mutes(exe), Before::default());
        assert!(before.contains(&0) && !was.is_empty(), "{before:?} {was:?}");
        silence(&[1], exe, &mixer);
        assert_eq!(quiet(&me), before, "somebody else's sound");
        let began = Instant::now();
        silence(&me, exe, &mixer);
        println!("silent after {} ms", began.elapsed().as_millis());
        assert_eq!(quiet(&me), vec![1; before.len()], "it can be heard");
        // Windows' note comes some time in here, and is put back also when the player has gone by then
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(100));
            silence(&[], exe, &mixer);
        }
        assert_eq!(quiet(&me), vec![1; before.len()], "it can be heard again");
        assert_eq!(kept_mutes(exe), was, "the next one would be silent, too");
        // Here no note ever comes
        voices(&me).iter().for_each(|v| unsafe { assert!(v.call(5, &[0])) });
        let began = Instant::now();
        silence(&me, "nobody.exe", &Before::default());
        assert!(began.elapsed() < Duration::from_secs(1), "the next player's mute waits");
        hum(false);
        forget(exe);
    }

    /// Red when each look at another desktop leaves a handle behind.
    #[test]
    fn a_look_leaves_nothing() {
        let handles = || {
            let mut n = 0;
            unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
            n
        };
        // Other tests open some meanwhile, but not each time
        assert!((0..10).any(|_| {
            let before = handles();
            (0..300).for_each(|_| on("live-look-test", || ()).unwrap());
            handles() < before + 150
        }));
    }

    /// Red when a player's window comes up on the owner's screen, or when the host ends with the shell of the agent who needed it first.
    #[test]
    fn whose_child() {
        let (ping, window) = ("C:/Windows/System32/PING.EXE", "C:/Windows/System32/charmap.exe");
        let desk = "live-child-test";
        // The window of a console still names a program that has ended, and Windows gives its number to a new one
        let before = on("Default", owners).unwrap();
        let (child, there) = on(desk, || {
            let child = start_in(window.as_ref(), "", Some(desk), &[], None).unwrap();
            (child, soon(100, 50, || owners().contains(&child).then_some(())).is_some())
        })
        .unwrap();
        let seen = on("Default", owners).unwrap().contains(&child) && !before.contains(&child);
        let host = start(ping.as_ref(), "-n 30 127.0.0.1").unwrap();
        let in_a_job = |pid| unsafe {
            let one = OwnedHandle::from_raw_handle(OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid));
            let mut is = 0;
            IsProcessInJob(one.as_raw_handle(), null_mut(), &mut is);
            is != 0
        };
        let jobs = [std::process::id(), host, child].map(in_a_job);
        let parents = [child, host].map(parent);
        kill(child, "charmap.exe");
        kill(host, "PING.EXE");
        println!("in a job: this program {}, the host {}, a child {}", jobs[0], jobs[1], jobs[2]);
        assert!(there && !seen, "there: {there}, on his screen: {seen}");
        assert_eq!(parents, [std::process::id(), programs("explorer.exe")[0]]);
        assert!(!jobs[1]);
    }

    /// Red when a stop leaves something behind, takes something that is not in the group, or when what we started outlives us.
    #[test]
    fn a_group_ends_as_one() {
        let (conhost, ping) = ("C:/Windows/System32/conhost.exe", "C:/Windows/System32/PING.EXE");
        let (name, desk) = (format!("live-group-{}", std::process::id()), "live-group-test");
        let wait = |right: &dyn Fn() -> bool| {
            (0..100).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                right()
            })
        };
        let child_of = |pid: u32| {
            let mut child = 0;
            all_programs(|one| {
                if one.th32ParentProcessID == pid && one.szExeFile[0] | 32 == b'p' as u16 {
                    child = one.th32ProcessID;
                }
            });
            child
        };
        let owners_own = start(ping.as_ref(), "-n 30 127.0.0.1").unwrap();
        for by_closing in [false, true] {
            let group = Group::make(&name).unwrap();
            let same = Group::open(&name).unwrap(); // the call that starts the game has it by its name
            let line = "--headless C:/Windows/System32/PING.EXE -n 30 127.0.0.1";
            let game = on(desk, || start_in(conhost.as_ref(), line, Some(desk), &[], Some(&same)));
            let game = game.unwrap().unwrap();
            drop(same);
            assert!(wait(&|| child_of(game) != 0), "it starts a program of its own");
            let child = child_of(game);
            let pids = group.pids();
            assert!(pids.contains(&game) && pids.contains(&child) && !pids.contains(&owners_own));
            if by_closing {
                drop(group)
            } else {
                group.end()
            }
            let gone = || !is_program(game, "conhost.exe") && !is_program(child, "PING.EXE");
            assert!(if by_closing { wait(&gone) } else { gone() }, "by closing: {by_closing}");
        }
        assert!(Group::open(&name).is_none());
        assert!(is_program(owners_own, "PING.EXE"));
        kill(owners_own, "PING.EXE");
    }

    /// Red when a player at rest takes a whole core or all its memory, or when it stays slow once it is needed again.
    #[test]
    fn a_group_at_rest() {
        let name = format!("live-rest-{}", std::process::id());
        let group = Group::make(&name).unwrap();
        let app = "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe";
        let line =
            "-NoProfile -Command $a=[byte[]]::new(200MB);[Random]::new().NextBytes($a);while(1){}";
        enter("live-rest-test").unwrap(); // as a call does it for its player: it keeps the desktop
        let pid = start_in(app.as_ref(), line, Some("live-rest-test"), &[], Some(&group)).unwrap();
        assert!(!is_normal(pid), "the game stands behind the owner's programs");
        let memory = || memory(pid);
        let used = || {
            let mut all = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            let (to, size) = ((&raw mut all).cast(), size_of_val(&all) as u32);
            let (one, what) = (group.0.as_raw_handle(), JobObjectBasicAccountingInformation);
            unsafe { QueryInformationJobObject(one, what, to, size, null_mut()) };
            (all.TotalUserTime + all.TotalKernelTime) as f64 / 1e7
        };
        let cores = || {
            let (from, began) = (used(), std::time::Instant::now());
            std::thread::sleep(std::time::Duration::from_millis(1000));
            (used() - from) / began.elapsed().as_secs_f64()
        };
        let nap = || std::thread::sleep(std::time::Duration::from_millis(100));
        assert!((0..500).any(|_| (nap(), memory() > 200).1), "it never got its memory");
        let much = memory();
        let same = Group::open(&name).unwrap(); // the call that wakes it has it by its name
        group.slow(Some(0.25)).unwrap();
        group.shrink();
        let less = memory();
        (0..6).for_each(|_| nap()); // the share that it has already begun is not cut
        let calm = (0..3).map(|_| cores()).fold(9.0, f64::min); // Windows shares out in pieces, and other programs work, too
        same.slow(None).unwrap();
        let again = cores();
        println!("cores {calm:.2} -> {again:.2}, memory {much} -> {less} MB");
        group.end();
        assert!(calm < 0.35 && again > 2.0 * calm && less * 4 < much);
    }

    fn parent(pid: u32) -> u32 {
        let mut its = 0;
        all_programs(|one| {
            if one.th32ProcessID == pid {
                its = one.th32ParentProcessID;
            }
        });
        its
    }

    /// Red when a test player could write its login over the owner's.
    #[test]
    fn a_file_for_nobody_else() {
        let path = std::env::temp_dir().join(format!("live-shut-{}", std::process::id()));
        std::fs::write(&path, "his").unwrap();
        let held = shut(&path).unwrap();
        assert!(shut(&path).is_none() && std::fs::write(&path, "ours").is_err());
        assert!(std::fs::read(&path).is_err() && std::fs::remove_file(&path).is_err());
        drop(held);
        assert_eq!(std::fs::read(&path).unwrap(), b"his");
        std::fs::remove_file(&path).unwrap();
    }

    /// A window of our own, far off the screen, that never becomes the active one: put away, sized, looked at, given back.
    #[test]
    fn a_window_of_our_own() {
        real_pixels();
        let desk = format!("live-test-{}", std::process::id());
        enter(&desk).unwrap();
        let title = format!("live test {}", std::process::id());
        let w = unsafe {
            let how = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
            let (class, name) = (wide("STATIC"), wide(&title));
            let (x, no) = (-30_000, null_mut());
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                name.as_ptr(),
                how,
                x,
                x,
                900,
                700,
                no,
                no,
                no,
                null(),
            )
        } as Window;
        let both = || [false, true].map(|hidden| windows("STATIC", &title, hidden));
        assert_eq!(both(), [vec![w], vec![]]);
        let me = std::process::id();
        assert_eq!(
            on(&desk, || (windows("STATIC", &title, false), owners())),
            Ok((vec![w], vec![me]))
        );
        let seen = on("Default", || windows("STATIC", &title, false));
        assert_eq!(seen, Ok(vec![]), "the owner could see it");
        unsafe { ShowWindow(w as HWND, SW_HIDE) };
        assert_eq!(both(), [vec![], vec![w]]);
        assert_eq!(pid(w), std::process::id());
        set_size(w, Some((844, 390)), false);
        assert!(is_there(w));
        assert!(has_size(w, Some((844, 390))) && !has_size(w, None));
        // Right after a new size Windows may have painted only a part of it, so the colours come from here
        let mut raw = look(w).unwrap();
        assert_eq!((raw.wide, raw.high, raw.dots.len()), (844, 390, 844 * 390));
        raw.dots.fill(0xff00_ff00);
        assert!(raw.is_flat());
        raw.dots[5] ^= 0xff;
        assert!(!raw.is_flat());
        for (name, piece, size) in
            [("a.png", None, (640, 296)), ("a.jpg", Some([0.5, 0.5, 0.25, 0.9]), (211, 195))]
        {
            let to = std::env::temp_dir().join(format!("live-{}-{name}", std::process::id()));
            assert_eq!(picture(&raw, piece, 640.0, &to).unwrap(), size);
            assert!(std::fs::metadata(&to).unwrap().len() > 100);
            std::fs::remove_file(to).unwrap();
        }
        assert!(picture(&raw, Some([1.2, 0.0, 0.1, 0.1]), 9.0, "a.png".as_ref()).is_err());
        unsafe { DestroyWindow(w as HWND) };
        assert!(!is_there(w));
    }

    /// Red when a second holder thinks that Roblox's lock is its own, or a program is ended by a number that is another's.
    #[test]
    fn names_and_programs() {
        let name = format!("live-test-{}", std::process::id());
        let mine = take_names(&[&name]).unwrap();
        assert!(take_names(&[&name]).is_none());
        drop(mine);
        assert!(take_names(&[&name]).is_some());
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_str().unwrap();
        assert!(is_program(std::process::id(), me));
        kill(std::process::id(), "RobloxPlayerBeta.exe"); // we live on
        assert!(free_memory() > 1 << 20);
        assert!((1..600_000).contains(&age(std::process::id()).unwrap()));
    }
}
