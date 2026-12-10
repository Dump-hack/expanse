#[cfg(not(target_os = "macos"))]
compile_error!("The video presence probe requires macOS.");

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod target;

use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{self, Command};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const USAGE: &str =
    "Usage: video-presence-probe --app PATH --case ID [--samples N] [--delay SECONDS]";
const INTERVAL: Duration = Duration::from_secs(1);

struct Options {
    app: PathBuf,
    case: String,
    samples: u32,
    delay: Duration,
}

fn options(args: impl IntoIterator<Item = OsString>) -> Result<Option<Options>, String> {
    let mut args = args.into_iter();
    let mut app = None;
    let mut case = None;
    let mut samples = 15;
    let mut delay = Duration::ZERO;
    while let Some(flag) = args.next() {
        let Some(flag) = flag.to_str() else {
            return Err("Invalid option name".into());
        };
        if matches!(flag, "--help" | "-h") {
            return Ok(None);
        }
        let value = args
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        match flag {
            "--app" => app = Some(PathBuf::from(value)),
            "--case" => {
                let label = value.into_string().map_err(|_| "Invalid case label")?;
                if label.is_empty()
                    || label.len() > 48
                    || !label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                {
                    return Err(
                        "Case label must be 1–48 ASCII letters, digits, hyphens or underscores"
                            .into(),
                    );
                }
                case = Some(label);
            }
            "--samples" => samples = number(&value, flag, 1, 3600)?,
            "--delay" => delay = Duration::from_secs(u64::from(number(&value, flag, 0, 120)?)),
            _ => return Err(format!("Unknown option: {flag}")),
        }
    }
    Ok(Some(Options {
        app: app.ok_or("An application bundle is required (--app)")?,
        case: case.ok_or("A test case label is required (--case)")?,
        samples,
        delay,
    }))
}

fn number(value: &OsStr, flag: &str, min: u32, max: u32) -> Result<u32, String> {
    value
        .to_str()
        .and_then(|value| value.parse().ok())
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("{flag} must be an integer in {min}..={max}"))
}

#[derive(Serialize)]
struct Run<'a> {
    probe_version: &'static str,
    case: &'a str,
    macos_version: Option<String>,
    macos_build: Option<String>,
    architecture: &'static str,
    bundle_id: &'a str,
    app_version: Option<&'a str>,
    app_build: Option<&'a str>,
    accessibility_trusted: bool,
    samples: u32,
    interval_ms: u128,
}

#[derive(Serialize)]
struct Observation {
    sequence: u32,
    elapsed_ms: u128,
    observed_unix_ms: Option<u128>,
    acquisition_ms: u128,
    bundle_pids: Option<Vec<u32>>,
    signals: macos::Signals,
}

fn write_line<T: Serialize>(out: &mut impl Write, record: &T) -> io::Result<()> {
    serde_json::to_writer(&mut *out, record)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn os_version(flag: &str) -> Option<String> {
    target::command_value(Command::new("/usr/bin/sw_vers").arg(flag))
}

fn run(options: Options) -> io::Result<()> {
    let bundle = target::Bundle::open(&options.app)?;
    let mut out = io::stdout().lock();
    write_line(
        &mut out,
        &Run {
            probe_version: env!("CARGO_PKG_VERSION"),
            case: &options.case,
            macos_version: os_version("-productVersion"),
            macos_build: os_version("-buildVersion"),
            architecture: std::env::consts::ARCH,
            bundle_id: &bundle.id,
            app_version: bundle.version.as_deref(),
            app_build: bundle.build.as_deref(),
            accessibility_trusted: macos::accessibility_trusted(),
            samples: options.samples,
            interval_ms: INTERVAL.as_millis(),
        },
    )?;
    thread::sleep(options.delay);
    let start = Instant::now();
    for sequence in 0..options.samples {
        let acquisition = Instant::now();
        // Wall time is only for aligning an external test marker with the trace.
        let observed_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_millis());
        let bundle_pids = bundle.running_pids();
        let signals = macos::sample(bundle_pids.as_deref().unwrap_or_default());
        write_line(
            &mut out,
            &Observation {
                sequence,
                elapsed_ms: acquisition.duration_since(start).as_millis(),
                observed_unix_ms,
                acquisition_ms: acquisition.elapsed().as_millis(),
                bundle_pids,
                signals,
            },
        )?;
        if sequence + 1 < options.samples {
            thread::sleep(INTERVAL.saturating_sub(acquisition.elapsed()));
        }
    }
    Ok(())
}

fn main() {
    let result = match options(std::env::args_os().skip(1)) {
        Ok(Some(options)) => run(options),
        Ok(None) => {
            println!("{USAGE}");
            return;
        }
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            process::exit(2);
        }
    };
    if let Err(error) = result {
        if error.kind() != io::ErrorKind::BrokenPipe {
            eprintln!("Probe failed: {error}");
            process::exit(1);
        }
    }
}
