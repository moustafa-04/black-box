//! Installs the service and removes it again. Both need an administrator, whom Windows asks before
//! this program starts.

use crate::pipe::Access;
use crate::win::{check, check_code, last_error, wide, Handle, Result};
use blackbox_traffic::SERVICE;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_FUNCTION, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_MARKED_FOR_DELETE, ERROR_SERVICE_NOT_ACTIVE, ERROR_SHARING_VIOLATION,
    ERROR_TIMEOUT,
};
use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    RegDeleteTreeW, RegSetKeyValueW, HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ,
};
use windows_sys::Win32::System::Services::{
    ChangeServiceConfig2W, CloseServiceHandle, ControlService, CreateServiceW, DeleteService,
    OpenSCManagerW, OpenServiceW, QueryServiceStatus, SetServiceObjectSecurity, SC_HANDLE,
    SC_MANAGER_CREATE_SERVICE, SERVICE_ALL_ACCESS, SERVICE_CONFIG_DESCRIPTION,
    SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO, SERVICE_CONTROL_STOP, SERVICE_DEMAND_START,
    SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_REQUIRED_PRIVILEGES_INFOW, SERVICE_STATUS,
    SERVICE_STOPPED, SERVICE_WIN32_OWN_PROCESS,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, SHGetKnownFolderPath, ShellExecuteExW, SEE_MASK_NOASYNC,
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

const FOLDER: &str = "BlackBox";
const PROGRAM: &str = "blackbox-traffic.exe";
/// Where Windows keeps the list of installed programs.
const PROGRAMS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

const TITLE: &str = "الصندوق الأسود: خدمة توقيت الحزم";
const MAKER: &str = "الصندوق الأسود";
const ABOUT: &str = "تقرأ من سجل ويندوز عنوان كل حزمة ترسلها اللعبة أو تستقبلها وحجمها ووقتها، ولا تقرأ محتواها أبدًا. تعمل أثناء اللعب فقط، ويشغّلها تطبيق الصندوق الأسود.";

/// The account with the fewest rights that is still allowed to listen to the notes of Windows.
const ACCOUNT: &str = r"NT AUTHORITY\LocalService";
/// Windows and administrators may do everything. Whoever sits at this PC may see the service and
/// start it, so that the app needs no administrator for that. Other services may see it.
const WHO: &str = "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)\
                   (A;;CCLCSWRPLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;SU)";
/// How long Windows may take to stop the service, and to let go of its file afterwards.
const PATIENCE: Duration = Duration::from_secs(10);

/// A handle of the service manager that closes itself.
struct Service(SC_HANDLE);

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and nobody else closes it.
        unsafe { CloseServiceHandle(self.0) };
    }
}

impl Service {
    fn new(handle: SC_HANDLE) -> Result<Service> {
        match handle.is_null() {
            true => Err(last_error()),
            false => Ok(Service(handle)),
        }
    }

    fn manager() -> Result<Service> {
        // SAFETY: no names means this PC and its only list of services.
        Service::new(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CREATE_SERVICE) })
    }

    fn set(&self, what: u32, info: *const c_void) -> Result<()> {
        // SAFETY: the callers pass what belongs to `what`.
        check(unsafe { ChangeServiceConfig2W(self.0, what, info) })
    }

    fn stop(&self) -> Result<()> {
        let mut status = SERVICE_STATUS::default();
        // SAFETY: the handle is open.
        match check(unsafe { ControlService(self.0, SERVICE_CONTROL_STOP, &mut status) }) {
            Err(ERROR_SERVICE_NOT_ACTIVE) => return Ok(()),
            other => other?,
        }
        let begun = Instant::now();
        while begun.elapsed() < PATIENCE {
            // SAFETY: as above.
            check(unsafe { QueryServiceStatus(self.0, &mut status) })?;
            if status.dwCurrentState == SERVICE_STOPPED {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(ERROR_TIMEOUT)
    }
}

pub fn install() -> Result<()> {
    let program = program()?;
    // An older one, or one that was installed only in part.
    remove_service()?;
    let done = copy(&program)
        .and_then(|()| patiently(ERROR_SERVICE_MARKED_FOR_DELETE, || register(&program)))
        .and_then(|()| enlist(&program));
    if done.is_err() {
        // All or nothing.
        let _ = uninstall();
    }
    done
}

pub fn uninstall() -> Result<()> {
    remove_service()?;
    // SAFETY: the name ends with a zero.
    match unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, wide(entry()).as_ptr()) } {
        ERROR_FILE_NOT_FOUND => {}
        code => check_code(code)?,
    }
    remove_file(&program()?);
    Ok(())
}

/// Starts itself again as an administrator to uninstall the service. The list of programs in the
/// settings of Windows needs this, because it does not ask for an administrator itself.
pub fn ask_and_uninstall() -> Result<()> {
    let this = std::env::current_exe().map_err(code)?;
    let mut order = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        nShow: SW_HIDE,
        ..Default::default()
    };
    let (verb, file, what) = (wide("runas"), wide(this), wide("uninstall"));
    order.lpVerb = verb.as_ptr();
    order.lpFile = file.as_ptr();
    order.lpParameters = what.as_ptr();
    // SAFETY: the texts end with a zero and live until the call returns.
    check(unsafe { ShellExecuteExW(&mut order) })?;
    if order.hProcess.is_null() {
        return Err(ERROR_INVALID_FUNCTION);
    }
    let other = Handle(order.hProcess);
    let mut result = 0;
    // SAFETY: the handle is open.
    unsafe {
        WaitForSingleObject(other.0, INFINITE);
        check(GetExitCodeProcess(other.0, &mut result))?;
    }
    check_code(result)
}

/// Where the service lives. Not from the environment, which another program could have changed.
fn program() -> Result<PathBuf> {
    let mut path = null_mut();
    // SAFETY: Windows allocates the path, which ends with a zero. It is copied before it is freed.
    let folder = unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut path);
        let folder = (result >= 0).then(|| {
            let length = (0..).take_while(|i| *path.add(*i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(path, length))
        });
        CoTaskMemFree(path.cast());
        folder.ok_or(ERROR_FILE_NOT_FOUND)?
    };
    Ok(PathBuf::from(folder).join(FOLDER).join(PROGRAM))
}

fn entry() -> String {
    format!(r"{PROGRAMS}\{SERVICE}")
}

fn code(error: std::io::Error) -> u32 {
    let code = error.raw_os_error().map(|code| code as u32);
    code.unwrap_or(ERROR_INVALID_FUNCTION)
}

/// Tries again for a while as long as Windows gives this error.
fn patiently(error: u32, attempt: impl Fn() -> Result<()>) -> Result<()> {
    let begun = Instant::now();
    loop {
        match attempt() {
            Err(this) if this == error && begun.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

/// Puts this program where only administrators can change it.
fn copy(program: &Path) -> Result<()> {
    let this = std::env::current_exe().map_err(code)?;
    if let Some(folder) = program.parent() {
        std::fs::create_dir_all(folder).map_err(code)?;
    }
    patiently(ERROR_SHARING_VIOLATION, || {
        std::fs::copy(&this, program).map(|_| ()).map_err(code)
    })
}

/// Tells Windows about the service, and what it may do.
fn register(program: &Path) -> Result<()> {
    let manager = Service::manager()?;
    let command = wide(format!("\"{}\" run", program.display()));
    // SAFETY: all names end with a zero. Those that are missing are optional.
    let service = Service::new(unsafe {
        CreateServiceW(
            manager.0,
            wide(SERVICE).as_ptr(),
            wide(TITLE).as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_DEMAND_START,
            SERVICE_ERROR_NORMAL,
            command.as_ptr(),
            null(),
            null_mut(),
            null(),
            wide(ACCOUNT).as_ptr(),
            null(),
        )
    })?;
    let mut about = wide(ABOUT);
    let about = SERVICE_DESCRIPTIONW {
        lpDescription: about.as_mut_ptr(),
    };
    service.set(SERVICE_CONFIG_DESCRIPTION, (&raw const about).cast())?;
    // The account has more rights than this needs. Two zeros end the list.
    let mut only = wide("SeChangeNotifyPrivilege\0");
    let only = SERVICE_REQUIRED_PRIVILEGES_INFOW {
        pmszRequiredPrivileges: only.as_mut_ptr(),
    };
    service.set(
        SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
        (&raw const only).cast(),
    )?;
    let who = Access::new(WHO)?;
    // SAFETY: the rules live until the call returns.
    check(unsafe { SetServiceObjectSecurity(service.0, DACL_SECURITY_INFORMATION, who.raw()) })
}

fn remove_service() -> Result<()> {
    let manager = Service::manager()?;
    // SAFETY: the name ends with a zero.
    let service = unsafe { OpenServiceW(manager.0, wide(SERVICE).as_ptr(), SERVICE_ALL_ACCESS) };
    let service = match Service::new(service) {
        Err(ERROR_SERVICE_DOES_NOT_EXIST) => return Ok(()),
        service => service?,
    };
    service.stop()?;
    // SAFETY: the handle is open.
    match check(unsafe { DeleteService(service.0) }) {
        // Somebody still looks at it. It goes when they are done.
        Err(ERROR_SERVICE_MARKED_FOR_DELETE) => Ok(()),
        done => done,
    }
}

/// Puts it on the list of programs in the settings of Windows, so that it can be removed even when
/// the app itself is already gone.
fn enlist(program: &Path) -> Result<()> {
    let folder = program.parent().unwrap_or(program);
    let size = std::fs::metadata(program).map_or(0, |file| file.len() / 1024);
    let texts = [
        ("DisplayName", TITLE.into()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").into()),
        ("Publisher", MAKER.into()),
        ("DisplayIcon", program.display().to_string()),
        ("InstallLocation", folder.display().to_string()),
        ("UninstallString", format!("\"{}\" ask", program.display())),
    ];
    let numbers = [
        ("NoModify", 1),
        ("NoRepair", 1),
        ("EstimatedSize", size as u32),
    ];
    let entry = wide(entry());
    let set = |name: &str, kind, data: *const c_void, length: usize| {
        // SAFETY: the names end with a zero, and the data is as long as it says.
        check_code(unsafe {
            RegSetKeyValueW(
                HKEY_LOCAL_MACHINE,
                entry.as_ptr(),
                wide(name).as_ptr(),
                kind,
                data,
                length as u32,
            )
        })
    };
    for (name, text) in texts {
        let text = wide(text);
        set(name, REG_SZ, text.as_ptr().cast(), 2 * text.len())?;
    }
    for (name, number) in numbers {
        set(name, REG_DWORD, (&raw const number).cast(), 4)?;
    }
    Ok(())
}

/// Removes the file, and the folder if nothing else is in it. While this program runs from there,
/// Windows cannot delete it before the next start.
fn remove_file(program: &Path) {
    let Some(folder) = program.parent() else {
        return;
    };
    let gone = patiently(ERROR_SHARING_VIOLATION, || {
        std::fs::remove_file(program).map_err(code)
    });
    if gone.is_err() && program.exists() {
        // Under another name, so that it does not take a newly installed one along.
        let old = folder.join(format!("removed-{}", std::process::id()));
        if std::fs::rename(program, &old).is_ok() {
            at_next_start(&old);
        }
    }
    if std::fs::remove_dir(folder).is_err() {
        at_next_start(folder);
    }
}

/// Deletes a file, or a folder that is empty by then.
fn at_next_start(path: &Path) {
    // SAFETY: the name ends with a zero.
    unsafe { MoveFileExW(wide(path).as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
}
