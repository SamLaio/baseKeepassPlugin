use super::wipe;
use serde_json::Value;
use std::env;
use std::ffi::{CStr, OsString};
use std::io::{self, Error, ErrorKind, Read, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{
        ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::*, GetTokenInformation, SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE,
        TOKEN_GROUPS, TOKEN_QUERY, TokenLogonSid,
    },
    Storage::FileSystem::*,
    System::{Com::CoTaskMemFree, Diagnostics::ToolHelp::*, IO::*, Pipes::*, Threading::*},
    UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, SHGetKnownFolderPath},
};
use zeroize::Zeroizing;

const MAX_FRAME: usize = 1 << 20;
const HELPER: &str = r"FirefoxBridge\basekeepass-firefox.exe";
const HOSTS: [&str; 2] = ["basekeepass.exe", "basekeepass-plugins.exe"];

fn require(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(ErrorKind::PermissionDenied.into())
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok != 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}

fn owned(raw: HANDLE) -> io::Result<OwnedHandle> {
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn event() -> io::Result<OwnedHandle> {
    owned(unsafe { CreateEventW(null(), 1, 0, null()) })
}

// 依登入 SID 分隔不同工作階段。TokenLogonSid 固定傳回一個群組。
fn logon_sid() -> io::Result<String> {
    #[repr(C)]
    struct Logon {
        groups: TOKEN_GROUPS,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut info = Logon {
        groups: TOKEN_GROUPS::default(),
        sid: [0; SECURITY_MAX_SID_SIZE as usize],
    };
    unsafe {
        let mut token = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = owned(token)?;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            (&raw mut info).cast(),
            size_of::<Logon>() as u32,
            &mut 0,
        ))?;
        require(info.groups.GroupCount == 1)?;
        let mut raw = null_mut();
        check(ConvertSidToStringSidA(info.groups.Groups[0].Sid, &mut raw))?;
        let sid = CStr::from_ptr(raw.cast()).to_string_lossy().into_owned();
        LocalFree(raw.cast());
        Ok(sid)
    }
}

fn pipe_name(sid: &str) -> String {
    format!(
        "\\\\.\\pipe\\baseKeepass.BaseFirefox.{}.{}.{sid}\0",
        env!("CARGO_PKG_VERSION"),
        basekeepass::plugin_store::HOST
    )
}

fn listen() -> io::Result<OwnedHandle> {
    let sid = logon_sid()?;
    // CreateFile 另需讀取屬性，避免授予新增管道執行個體的權限。
    let access = FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    let acl = format!("D:P(A;;0x{access:x};;;{sid})\0");
    unsafe {
        let mut security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        check(ConvertStringSecurityDescriptorToSecurityDescriptorA(
            acl.as_ptr(),
            SDDL_REVISION_1,
            &mut security.lpSecurityDescriptor,
            null_mut(),
        ))?;
        let pipe = owned(CreateNamedPipeA(
            pipe_name(&sid).as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            0,
            &security,
        ));
        LocalFree(security.lpSecurityDescriptor);
        pipe
    }
}

fn matches(path: &Path, expected: &Path) -> bool {
    path.as_os_str().eq_ignore_ascii_case(expected.as_os_str())
}

fn process_image(pid: u32) -> io::Result<(OwnedHandle, PathBuf)> {
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    unsafe {
        require(pid != 0 && pid != std::process::id())?;
        let process = owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))?;
        check(QueryFullProcessImageNameW(
            process.as_raw_handle(),
            0,
            path.as_mut_ptr(),
            &mut len,
        ))?;
        let actual = PathBuf::from(OsString::from_wide(&path[..len as usize]));
        Ok((process, actual))
    }
}

fn verify_peer(pipe: HANDLE, server: bool, expected: &[PathBuf]) -> io::Result<OwnedHandle> {
    let mut pid = 0;
    unsafe {
        check(if server {
            GetNamedPipeServerProcessId(pipe, &mut pid)
        } else {
            GetNamedPipeClientProcessId(pipe, &mut pid)
        })?;
    }
    let (process, actual) = process_image(pid)?;
    require(expected.iter().any(|p| matches(&actual, p)))?;
    Ok(process)
}

fn firefox_path(folder: windows_sys::core::GUID) -> Option<PathBuf> {
    unsafe {
        let mut raw = null_mut();
        let result = SHGetKnownFolderPath(&folder, 0, null_mut(), &mut raw);
        let path = (result == 0).then(|| {
            let mut len = 0;
            while *raw.add(len) != 0 {
                len += 1;
            }
            let dir = OsString::from_wide(std::slice::from_raw_parts(raw, len));
            PathBuf::from(dir).join(r"Mozilla Firefox\firefox.exe")
        });
        CoTaskMemFree(raw.cast());
        path
    }
}

fn firefox_parent() -> io::Result<OwnedHandle> {
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    unsafe {
        let snapshot = owned(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0))?;
        check(Process32FirstW(snapshot.as_raw_handle(), &mut entry))?;
        while entry.th32ProcessID != std::process::id() {
            check(Process32NextW(snapshot.as_raw_handle(), &mut entry))?;
        }
    }
    let (parent, actual) = process_image(entry.th32ParentProcessID)?;
    require(
        [FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86]
            .into_iter()
            .filter_map(firefox_path)
            .any(|path| matches(&actual, &path)),
    )?;
    Ok(parent)
}

struct Pipe {
    handle: OwnedHandle,
    stop: Arc<OwnedHandle>,
    deadline: Option<Instant>,
}

impl Pipe {
    fn run(&self, operation: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32) -> io::Result<usize> {
        let handle = self.handle.as_raw_handle();
        let complete = event()?;
        let mut op = OVERLAPPED {
            hEvent: complete.as_raw_handle(),
            ..Default::default()
        };
        let events = [self.stop.as_raw_handle(), op.hEvent];
        let mut bytes = 0;
        unsafe {
            if WaitForSingleObject(events[0], 0) != WAIT_TIMEOUT {
                return Err(ErrorKind::ConnectionAborted.into());
            }
            let timeout = match self.deadline {
                Some(end) => end
                    .checked_duration_since(Instant::now())
                    .ok_or(ErrorKind::TimedOut)?
                    .as_millis() as u32,
                None => INFINITE,
            };
            if operation(handle, &mut op) == 0 {
                let error = Error::last_os_error();
                match error.raw_os_error().map(|v| v as u32) {
                    Some(ERROR_PIPE_CONNECTED) if self.deadline.is_none() => return Ok(0),
                    Some(ERROR_IO_PENDING) => (),
                    _ => return Err(error),
                }
                if WaitForMultipleObjects(2, events.as_ptr(), 0, timeout) != WAIT_OBJECT_0 + 1 {
                    // 取消後須等系統釋放 OVERLAPPED 與緩衝區，才能離開此函式。
                    CancelIoEx(handle, &op);
                    GetOverlappedResult(handle, &op, &mut bytes, 1);
                    return Err(ErrorKind::TimedOut.into());
                }
            }
            check(GetOverlappedResult(handle, &op, &mut bytes, 0))?;
        }
        Ok(bytes as usize)
    }
}

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.run(|h, op| unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, null_mut(), op) })
    }
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.run(|h, op| unsafe { WriteFile(h, buf.as_ptr(), buf.len() as u32, null_mut(), op) })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn read_frame(mut reader: impl Read) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut prefix = [0; 4];
    reader.read_exact(&mut prefix)?;
    let len = u32::from_le_bytes(prefix) as usize;
    if !(1..=MAX_FRAME).contains(&len) {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = Zeroizing::new(vec![0; len]);
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn write_frame(mut writer: impl Write, bytes: &[u8]) -> io::Result<()> {
    if !(1..=MAX_FRAME).contains(&bytes.len()) {
        return Err(ErrorKind::InvalidData.into());
    }
    writer.write_all(&(bytes.len() as u32).to_le_bytes())?;
    writer.write_all(bytes)?;
    writer.flush()
}

fn parse(bytes: &[u8]) -> io::Result<Value> {
    let json: Value = serde_json::from_slice(bytes)?;
    if !json.is_object() {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(json)
}

pub fn relay(reader: impl Read) -> io::Result<Zeroizing<Vec<u8>>> {
    let _firefox = firefox_parent()?;
    let exe = env::current_exe()?;
    let root = exe.ancestors().nth(2).ok_or(ErrorKind::PermissionDenied)?;
    require(matches(&exe, &root.join(HELPER)))?;
    let request = read_frame(reader)?;
    wipe(&mut parse(&request)?);
    let handle = owned(unsafe {
        CreateFileA(
            pipe_name(&logon_sid()?).as_ptr(),
            FILE_READ_DATA | FILE_WRITE_DATA | SYNCHRONIZE,
            0,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            null_mut(),
        )
    })?;
    let _server = verify_peer(
        handle.as_raw_handle(),
        true,
        &HOSTS.map(|host| root.join(host)),
    )?;
    let mut pipe = Pipe {
        handle,
        stop: Arc::new(event()?),
        deadline: Some(Instant::now() + Duration::from_secs(240)),
    };
    write_frame(&mut pipe, &request)?;
    let response = read_frame(&mut pipe)?;
    wipe(&mut parse(&response)?);
    pipe.write_all(&[1])?;
    Ok(response)
}

fn serve(pipe: &mut Pipe, helper: &PathBuf, handler: &impl Fn(Value) -> Value) -> io::Result<()> {
    pipe.deadline = None;
    pipe.run(|h, op| unsafe { ConnectNamedPipe(h, op) })?;
    let _client = verify_peer(
        pipe.handle.as_raw_handle(),
        false,
        std::slice::from_ref(helper),
    )?;
    pipe.deadline = Some(Instant::now() + Duration::from_secs(5));
    let request = parse(&read_frame(&mut *pipe)?)?;
    let mut response = handler(request);
    let bytes = serde_json::to_vec(&response).map(Zeroizing::new);
    wipe(&mut response);
    pipe.deadline = Some(Instant::now() + Duration::from_secs(5));
    write_frame(&mut *pipe, &bytes?)?;
    // 確認對端已讀完再斷線，避免 FlushFileBuffers 無限等待。
    pipe.read_exact(&mut [0])
}

pub struct Worker {
    stop: Arc<OwnedHandle>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn start(handler: impl Fn(Value) -> Value + Send + 'static) -> io::Result<Worker> {
    let exe = env::current_exe()?;
    require(
        HOSTS
            .iter()
            .any(|name| matches(&exe, &exe.with_file_name(name))),
    )?;
    let helper = exe.with_file_name(HELPER);
    let stop = Arc::new(event()?);
    let mut pipe = Pipe {
        handle: listen()?,
        stop: Arc::clone(&stop),
        deadline: None,
    };
    let thread = thread::Builder::new().spawn(move || {
        while unsafe { WaitForSingleObject(pipe.stop.as_raw_handle(), 0) } == WAIT_TIMEOUT {
            let _ = serve(&mut pipe, &helper, &handler);
            unsafe { DisconnectNamedPipe(pipe.handle.as_raw_handle()) };
        }
    })?;
    Ok(Worker {
        stop,
        thread: Some(thread),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_name_is_scoped_to_plugin_host_and_logon() {
        let name = pipe_name("S-1-5-5-1-2");
        assert!(name.ends_with(&format!(
            ".{}.{}.S-1-5-5-1-2\0",
            env!("CARGO_PKG_VERSION"),
            basekeepass::plugin_store::HOST
        )));
        assert_ne!(name, pipe_name("S-1-5-5-1-3"));
    }

    #[test]
    fn one_little_endian_frame_only() {
        let mut wire = vec![];
        write_frame(&mut wire, b"{}").unwrap();
        assert_eq!(wire, b"\x02\0\0\0{}");
        let mut stream = wire.as_slice();
        assert_eq!(&**read_frame(&mut stream).unwrap(), b"{}");
        assert!(read_frame(stream).is_err());
        assert!(read_frame(&[0; 4][..]).is_err());
        assert!(read_frame(&[255; 4][..]).is_err());
        assert!(read_frame(&wire[..5]).is_err());
        assert!(parse(b"not json").is_err());
        assert!(parse(b"[]").is_err());
    }
}
