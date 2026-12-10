use std::ffi::{c_int, c_void, OsStr};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;

const PATH_CAPACITY: usize = 4096; // PROC_PIDPATHINFO_MAXSIZE

#[link(name = "proc")]
extern "C" {
    fn proc_listallpids(buffer: *mut c_void, buffersize: c_int) -> c_int;
    fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
}

pub struct Bundle {
    contents: PathBuf,
    pub id: String,
    pub version: Option<String>,
    pub build: Option<String>,
}

pub fn command_value(command: &mut Command) -> Option<String> {
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

impl Bundle {
    pub fn open(path: &Path) -> io::Result<Self> {
        let contents = path.canonicalize()?.join("Contents");
        let info = contents.join("Info.plist");
        let metadata = |key| {
            command_value(
                Command::new("/usr/libexec/PlistBuddy")
                    .args(["-c", &format!("Print :{key}")])
                    .arg(&info),
            )
        };
        let id = metadata("CFBundleIdentifier").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Application bundle identifier is unavailable",
            )
        })?;
        Ok(Self {
            contents,
            id,
            version: metadata("CFBundleShortVersionString"),
            build: metadata("CFBundleVersion"),
        })
    }

    pub fn running_pids(&self) -> Option<Vec<u32>> {
        let mut selected = Vec::new();
        let mut buffer = [0_u8; PATH_CAPACITY];
        let mut readable = false;
        for pid in process_ids()? {
            if pid <= 0 {
                continue;
            }
            // macOS returns the executable path, without command-line arguments.
            let size =
                unsafe { proc_pidpath(pid, buffer.as_mut_ptr().cast(), PATH_CAPACITY as u32) };
            if size <= 0 || size as usize >= buffer.len() {
                continue;
            }
            readable = true;
            let executable = Path::new(OsStr::from_bytes(&buffer[..size as usize]));
            if executable.starts_with(&self.contents) {
                selected.push(pid as u32);
            }
        }
        selected.sort_unstable();
        selected.dedup();
        readable.then_some(selected)
    }
}

fn process_ids() -> Option<Vec<c_int>> {
    // The list can grow between calls, so leave headroom and retry if full.
    let estimate = unsafe { proc_listallpids(ptr::null_mut(), 0) };
    if estimate <= 0 {
        return None;
    }
    let mut capacity = estimate as usize + 64;
    for _ in 0..3 {
        let mut pids = vec![0; capacity];
        let bytes = c_int::try_from(std::mem::size_of_val(pids.as_slice())).ok()?;
        let count = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if count <= 0 {
            return None;
        }
        if (count as usize) < capacity {
            pids.truncate(count as usize);
            return Some(pids);
        }
        capacity *= 2;
    }
    None
}
