//! Installs the service and removes it again. Both need an administrator, whom Windows asks before
//! this program starts.

use crate::pipe::Access;
use blackbox_traffic::win::{as_administrator, check, check_code, wide, Result, Service};
use blackbox_traffic::{LISTED, LISTED_VERSION, PROGRAM, SERVICE, VERSION};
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
    ChangeServiceConfig2W, ControlService, CreateServiceW, DeleteService, QueryServiceStatus,
    SetServiceObjectSecurity, SC_MANAGER_CREATE_SERVICE, SERVICE_ALL_ACCESS,
    SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO, SERVICE_CONTROL_STOP,
    SERVICE_DEMAND_START, SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL,
    SERVICE_REQUIRED_PRIVILEGES_INFOW, SERVICE_STATUS, SERVICE_STOPPED, SERVICE_WIN32_OWN_PROCESS,
};
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath};

const FOLDER: &str = "BlackBox";

const TITLE: &str = "الصندوق الأسود: خدمة توقيت الحزم (Black Box: packet timing)";
const MAKER: &str = "الصندوق الأسود";
const ABOUT: &str = "تقرأ من سجل ويندوز عنوان كل حزمة ترسلها اللعبة أو تستقبلها وحجمها ووقتها، ولا تقرأ محتواها أبدًا. تعمل أثناء اللعب فقط، ويشغّلها تطبيق الصندوق الأسود. Reads the address, size and time of the game's packets from the notes of Windows, never what is in them. Runs only during play, when the app starts it.";

/// The account with the fewest rights that is still allowed to listen to the notes of Windows.
const ACCOUNT: &str = r"NT AUTHORITY\LocalService";
/// Windows and administrators may do everything. Whoever sits at this PC may see the service and
/// start it, so that the app needs no administrator for that. Other services may see it.
const WHO: &str = "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)\
                   (A;;CCLCSWRPLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;SU)";
/// How long Windows may take to stop the service, and to let go of its file afterwards.
const PATIENCE: Duration = Duration::from_secs(10);

fn set(service: &Service, what: u32, info: *const c_void) -> Result<()> {
    // SAFETY: the callers pass what belongs to `what`.
    check(unsafe { ChangeServiceConfig2W(service.raw(), what, info) })
}

fn stop(service: &Service) -> Result<()> {
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the handle is open.
    match check(unsafe { ControlService(service.raw(), SERVICE_CONTROL_STOP, &mut status) }) {
        Err(ERROR_SERVICE_NOT_ACTIVE) => return Ok(()),
        other => other?,
    }
    let begun = Instant::now();
    while begun.elapsed() < PATIENCE {
        // SAFETY: as above.
        check(unsafe { QueryServiceStatus(service.raw(), &mut status) })?;
        if status.dwCurrentState == SERVICE_STOPPED {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(ERROR_TIMEOUT)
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
    match unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, wide(LISTED).as_ptr()) } {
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
    as_administrator(&this, "uninstall", null_mut())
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
    let manager = Service::manager(SC_MANAGER_CREATE_SERVICE)?;
    let command = wide(format!("\"{}\" run", program.display()));
    // SAFETY: all names end with a zero. Those that are missing are optional.
    let service = Service::new(unsafe {
        CreateServiceW(
            manager.raw(),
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
    set(
        &service,
        SERVICE_CONFIG_DESCRIPTION,
        (&raw const about).cast(),
    )?;
    // The account has more rights than this needs. Two zeros end the list.
    let mut only = wide("SeChangeNotifyPrivilege\0");
    let only = SERVICE_REQUIRED_PRIVILEGES_INFOW {
        pmszRequiredPrivileges: only.as_mut_ptr(),
    };
    set(
        &service,
        SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
        (&raw const only).cast(),
    )?;
    let who = Access::new(WHO)?;
    // SAFETY: the rules live until the call returns.
    check(unsafe { SetServiceObjectSecurity(service.raw(), DACL_SECURITY_INFORMATION, who.raw()) })
}

fn remove_service() -> Result<()> {
    let manager = Service::manager(SC_MANAGER_CREATE_SERVICE)?;
    let service = match manager.open(SERVICE, SERVICE_ALL_ACCESS) {
        Err(ERROR_SERVICE_DOES_NOT_EXIST) => return Ok(()),
        service => service?,
    };
    stop(&service)?;
    // SAFETY: the handle is open.
    match check(unsafe { DeleteService(service.raw()) }) {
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
        (LISTED_VERSION, u32::from(VERSION)),
    ];
    let entry = wide(LISTED);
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
