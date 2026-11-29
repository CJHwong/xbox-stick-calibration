#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_selects_the_known_bluetooth_gamepad_interface() {
        let leaf = r"HID\{00001124-0000-1000-8000-00805F9B34FB}&VID_045E&PID_02E0&IG_00\9&EXAMPLE";
        assert!(is_leaf(leaf));
        assert!(!is_leaf(r"USB\VID_045E&PID_028E\EXAMPLE"));
        assert!(!is_leaf(r"HID\VID_045E&PID_02E0&IG_00\EXAMPLE"));
        assert!(!is_parent(r"BTH\MS_BTHBRB\EXAMPLE"));
    }

    #[test]
    fn preserves_quoted_paths_in_list_output() {
        let text = "--app-reg \"C:\\Program Files\\example.exe\"\r\n";
        assert!(listed(
            &entries(text, "--app-reg").unwrap(),
            r"c:\Program Files\Example.exe"
        ));
        assert!(entries("error", "--app-reg").is_err());
    }
}

use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const LEAF_PREFIX: &str = r"HID\{00001124-0000-1000-8000-00805F9B34FB}&VID_045E&PID_02E0&IG_00\";
const PARENT_PREFIX: &str =
    r"BTHENUM\{00001124-0000-1000-8000-00805F9B34FB}_VID&0002045E_PID&02E0\";

fn instance(path: &str, prefix: &str) -> bool {
    let upper = path.to_ascii_uppercase();
    upper.strip_prefix(prefix).is_some_and(|id| {
        !id.is_empty()
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"&_".contains(&byte))
    })
}

fn is_leaf(path: &str) -> bool {
    instance(path, LEAF_PREFIX)
}
fn is_parent(path: &str) -> bool {
    instance(path, PARENT_PREFIX)
}

fn find_cli() -> Result<PathBuf, String> {
    let program_files = env::var_os("ProgramFiles").ok_or("Windows Program Files is missing.")?;
    let install = PathBuf::from(program_files).join(r"Nefarius Software Solutions\HidHide");
    ["x64/HidHideCLI.exe", "HidHideCLI.exe"]
        .iter()
        .map(|path| install.join(path))
        .find(|path| path.is_file())
        .ok_or("Install the signed HidHide driver and restart Windows if prompted.".into())
}

fn decode(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
        let bytes = bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes);
        let wide: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&wide);
    }
    String::from_utf8_lossy(bytes)
        .trim_start_matches('\u{feff}')
        .into()
}

fn cli(path: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(path)
        .args(args)
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| format!("Cannot start HidHide. {e}"))?;
    let text = decode(&output.stdout);
    let error = decode(&output.stderr);
    if !output.status.success() || !error.trim().is_empty() {
        return Err(format!(
            "HidHide {} failed ({}). {} {}",
            args[0],
            output.status,
            text.trim(),
            error.trim()
        ));
    }
    Ok(text)
}

fn entries(output: &str, prefix: &str) -> Result<Vec<String>, String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            line.strip_prefix(prefix)
                .and_then(|rest| rest.trim().strip_prefix('"'))
                .and_then(|rest| rest.strip_suffix('"'))
                .map(str::to_owned)
                .ok_or_else(|| format!("Unexpected HidHide list entry: {line}"))
        })
        .collect()
}

fn listed(list: &[String], candidate: &str) -> bool {
    list.iter()
        .any(|entry| entry.eq_ignore_ascii_case(candidate))
}

fn toggle(path: &Path, name: &str, on: &str, off: &str) -> Result<bool, String> {
    let output = cli(path, &[name])?;
    match output.trim() {
        state if state == on => Ok(true),
        state if state == off => Ok(false),
        state => Err(format!("Unexpected HidHide state: {state}")),
    }
}

fn physical_paths(cli_path: &Path) -> Result<Vec<String>, String> {
    let output = cli(cli_path, &["--dev-gaming"])?;
    let groups: Vec<serde_json::Value> = serde_json::from_str(&output)
        .map_err(|e| format!("Cannot read the HidHide controller list. {e}"))?;
    let mut pairs = Vec::new();
    for device in groups
        .iter()
        .filter_map(|group| group["devices"].as_array())
        .flatten()
    {
        if device["present"] != true || device["gamingDevice"] != true {
            continue;
        }
        let leaf = device["deviceInstancePath"].as_str().unwrap_or_default();
        let parent = device["baseContainerDeviceInstancePath"]
            .as_str()
            .unwrap_or_default();
        if is_leaf(leaf) && is_parent(parent) {
            pairs.push((leaf.to_ascii_uppercase(), parent.to_ascii_uppercase()));
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    match pairs.as_slice() {
        [(leaf, parent)] => Ok(vec![leaf.clone(), parent.clone()]),
        [] => Err("Connect your Xbox Wireless Controller over Bluetooth and try again.".into()),
        _ => Err(
            "More than one matching Xbox controller is connected. Connect one to use Play mode."
                .into(),
        ),
    }
}

#[derive(Deserialize, Serialize)]
struct Changes {
    devices: Vec<String>,
    application: Option<String>,
    activated: bool,
}

impl Changes {
    fn commands(&self, enable: bool) -> Vec<&str> {
        let mut args = Vec::new();
        if let Some(application) = &self.application {
            args.extend([
                if enable { "--app-reg" } else { "--app-unreg" },
                application,
            ]);
        }
        for path in &self.devices {
            args.extend([if enable { "--dev-hide" } else { "--dev-unhide" }, path]);
        }
        if self.activated {
            args.push(if enable { "--cloak-on" } else { "--cloak-off" });
        }
        args
    }

    fn apply(&self, cli_path: &Path, enable: bool) -> Result<(), String> {
        let args = self.commands(enable);
        if args.is_empty() {
            return Ok(());
        }
        cli(cli_path, &args)?;
        let devices = entries(&cli(cli_path, &["--dev-list"])?, "--dev-hide")?;
        if self
            .devices
            .iter()
            .any(|path| listed(&devices, path) != enable)
        {
            return Err("HidHide did not apply the requested controller visibility.".into());
        }
        if let Some(application) = &self.application {
            let apps = entries(&cli(cli_path, &["--app-list"])?, "--app-reg")?;
            if listed(&apps, application) != enable {
                return Err("HidHide did not apply the requested application access.".into());
            }
        }
        if self.activated
            && toggle(cli_path, "--cloak-state", "--cloak-on", "--cloak-off")? != enable
        {
            return Err("HidHide did not apply the requested cloaking state.".into());
        }
        Ok(())
    }
}

fn application() -> Result<String, String> {
    let path = env::current_exe().map_err(|e| e.to_string())?;
    let path = path.to_str().ok_or("The executable path is invalid.")?;
    Ok(path.strip_prefix(r"\\?\").unwrap_or(path).to_owned())
}

fn folder() -> Result<PathBuf, String> {
    let local = env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is missing.")?;
    Ok(PathBuf::from(local).join("XboxStickCalibration"))
}

fn lock(folder: &Path) -> Result<File, String> {
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .share_mode(0)
        .open(folder.join("play.lock"))
        .map_err(|e| format!("Cannot lock Play mode. It may already be running. {e}"))
}

fn restore_record(cli_path: &Path, journal: &Path) -> Result<(), String> {
    if !journal.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    let record = File::open(journal).map_err(|e| e.to_string())?;
    let changes: Changes = serde_json::from_reader(record)
        .map_err(|e| format!("Cannot read HidHide recovery file. {e}"))?;
    if changes
        .devices
        .iter()
        .any(|id| !is_leaf(id) && !is_parent(id))
    {
        return Err("Unexpected device in the HidHide recovery file.".into());
    }
    if let Some(path) = &changes.application {
        if !path.eq_ignore_ascii_case(&application()?) {
            return Err(
                "Restore the previous Play session using the executable at its original path."
                    .into(),
            );
        }
    }
    changes.apply(cli_path, false)?;
    fs::remove_file(journal).map_err(|e| e.to_string())
}

pub fn recover() -> Result<(), String> {
    let folder = folder()?;
    let journal = folder.join("play-restore.json");
    if !journal.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    let _guard = lock(&folder)?;
    restore_record(&find_cli()?, &journal)
}

pub struct Cloak {
    cli: PathBuf,
    journal: PathBuf,
    _lock: File,
}

impl Cloak {
    pub fn enable() -> Result<Self, String> {
        let folder = folder()?;
        let guard = lock(&folder)?;
        let cli_path = find_cli()?;
        let journal = folder.join("play-restore.json");
        restore_record(&cli_path, &journal)?;
        if toggle(&cli_path, "--inv-state", "--inv-on", "--inv-off")? {
            return Err(
                "HidHide uses inverse application access. Play mode needs standard access.".into(),
            );
        }
        let targets = physical_paths(&cli_path)?;
        let hidden = entries(&cli(&cli_path, &["--dev-list"])?, "--dev-hide")?;
        let active = toggle(&cli_path, "--cloak-state", "--cloak-on", "--cloak-off")?;
        if !active && hidden.iter().any(|id| !listed(&targets, id)) {
            return Err("Enabling HidHide would also hide other configured devices. Review them in HidHide first.".into());
        }
        let apps = entries(&cli(&cli_path, &["--app-list"])?, "--app-reg")?;
        let executable = application()?;
        let changes = Changes {
            devices: targets
                .into_iter()
                .filter(|id| !listed(&hidden, id))
                .collect(),
            application: (!listed(&apps, &executable)).then_some(executable),
            activated: !active,
        };
        let temp = journal.with_extension("tmp");
        let mut output = File::create(&temp).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut output, &changes).map_err(|e| e.to_string())?;
        output
            .flush()
            .and_then(|_| output.sync_all())
            .map_err(|e| e.to_string())?;
        drop(output);
        fs::rename(temp, &journal).map_err(|e| e.to_string())?;
        let mut cloak = Self {
            cli: cli_path,
            journal,
            _lock: guard,
        };
        if let Err(error) = changes.apply(&cloak.cli, true) {
            return match cloak.restore() {
                Ok(()) => Err(error),
                Err(restore) => Err(format!("{error} Restoration failed. {restore}")),
            };
        }
        Ok(cloak)
    }

    pub fn restore(&mut self) -> Result<(), String> {
        restore_record(&self.cli, &self.journal)
    }
}

impl Drop for Cloak {
    fn drop(&mut self) {
        if let Err(error) = self.restore() {
            eprintln!("Could not restore the physical controller. {error}");
        }
    }
}
