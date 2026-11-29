const BUS: &str = "ViGEmBus";
const FILTER: &str = "HidHide";

fn registered(name: &str) -> Result<bool, String> {
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE},
    };
    let key: Vec<u16> = format!(r"SYSTEM\CurrentControlSet\Services\{name}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut handle = std::ptr::null_mut();
    let result = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut handle,
        )
    };
    match result {
        ERROR_SUCCESS => {
            unsafe { RegCloseKey(handle) };
            Ok(true)
        }
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
        code => Err(format!(
            "Could not check {name}. {}",
            std::io::Error::from_raw_os_error(code as i32)
        )),
    }
}

fn missing_with(check: impl Fn(&str) -> Result<bool, String>) -> Result<Vec<&'static str>, String> {
    let mut missing = Vec::new();
    for name in [BUS, FILTER] {
        if !check(name)? {
            missing.push(name);
        }
    }
    Ok(missing)
}

pub fn missing_drivers() -> Result<Vec<&'static str>, String> {
    missing_with(registered)
}

#[cfg(not(feature = "bundled-drivers"))]
pub fn run() -> Result<(), String> {
    Err("Build with build-driver-bundle.ps1 to include the driver installers.".into())
}

#[cfg(feature = "bundled-drivers")]
mod bundled {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;

    const INSTALL: &str = r#"
$ErrorActionPreference = 'Stop'
try {
    $service = $env:XBOX_CALIBRATION_SERVICE
    if (Test-Path -LiteralPath ("HKLM:\SYSTEM\CurrentControlSet\Services\" + $service)) { exit 0 }
    $path = $env:XBOX_CALIBRATION_INSTALLER
    $held = [System.IO.File]::Open($path, 'Open', 'Read', 'Read')
    try {
        if ((Get-FileHash -LiteralPath $path).Hash -ne $env:XBOX_CALIBRATION_HASH) {
            throw "The extracted installer has an invalid checksum."
        }
        $signature = Get-AuthenticodeSignature -LiteralPath $path
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '^CN=Nefarius Software Solutions e\.U\.,') {
            throw "Windows could not verify the Nefarius installer signature."
        }
        $installer = Start-Process -FilePath $path -Verb RunAs -ArgumentList '/exenoui /qn /norestart REBOOT=ReallySuppress' -Wait -PassThru
        if ($installer.ExitCode -eq 1602) { throw "Driver setup was canceled." }
        if ($installer.ExitCode -in 3010,1641) { exit 10 }
        if ($installer.ExitCode -ne 0) { throw "Installer returned $($installer.ExitCode)." }
        if (!(Test-Path -LiteralPath ("HKLM:\SYSTEM\CurrentControlSet\Services\" + $service))) {
            throw "Windows has not registered the driver. Check the installer result before retrying."
        }
    } finally { $held.Dispose() }
} catch {
    $cause = $_.Exception.GetBaseException()
    if ($cause -is [ComponentModel.Win32Exception] -and $cause.NativeErrorCode -eq 1223) {
        [Console]::Error.WriteLine("Windows administrator approval was canceled.")
    } else { [Console]::Error.WriteLine($cause.Message) }
    exit 1
}
"#;

    struct Driver {
        service: &'static str,
        name: &'static str,
        hash: &'static str,
        contents: &'static [u8],
        license: &'static [u8],
    }

    const DRIVERS: [Driver; 2] = [
        Driver {
            service: super::BUS,
            name: "ViGEmBus_1.22.0_x64_x86_arm64.exe",
            hash: "89220A7865076B342892F98865F3499FB7C4CFD673159E89D352C360FD014C6A",
            contents: include_bytes!("../drivers/ViGEmBus_1.22.0_x64_x86_arm64.exe"),
            license: include_bytes!("../drivers/ViGEmBus-LICENSE.txt"),
        },
        Driver {
            service: super::FILTER,
            name: "HidHide_1.5.230_x64.exe",
            hash: "F4BBBCB82E6258641B887C74BC81C4C5F66E4AA811808DFC304347687B7605F6",
            contents: include_bytes!("../drivers/HidHide_1.5.230_x64.exe"),
            license: include_bytes!("../drivers/HidHide-LICENSE.txt"),
        },
    ];

    fn install(driver: &Driver, folder: &Path) -> Result<bool, String> {
        let path = folder.join(driver.name);
        fs::write(&path, driver.contents).map_err(|error| error.to_string())?;
        let windows =
            std::env::var_os("SystemRoot").ok_or("Windows system directory is missing.")?;
        let powershell =
            Path::new(&windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let output = Command::new(powershell)
            .creation_flags(0x08000000)
            .args(["-NoProfile", "-NonInteractive", "-Command", INSTALL])
            .env("XBOX_CALIBRATION_INSTALLER", &path)
            .env("XBOX_CALIBRATION_SERVICE", driver.service)
            .env("XBOX_CALIBRATION_HASH", driver.hash)
            .output()
            .map_err(|error| format!("Could not start driver setup. {error}"))?;
        match output.status.code() {
            Some(0) => Ok(false),
            Some(10) => Ok(true),
            code => Err(format!(
                "{} setup failed ({code:?}). {}",
                driver.service,
                String::from_utf8_lossy(&output.stderr).trim()
            )),
        }
    }

    pub fn run() -> Result<(), String> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or("Windows local app data is missing.")?;
        let folder = Path::new(&local).join("XboxStickCalibration");
        fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        let _setup_lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(folder.join("driver-setup.lock"))
            .map_err(|error| format!("Cannot start a second driver setup. {error}"))?;
        let stage = folder.join(format!("driver-setup-{}", std::process::id()));
        fs::create_dir(&stage)
            .map_err(|error| format!("Could not open the setup folder. {error}"))?;
        let result = install_drivers(&folder, &stage);
        fs::remove_dir_all(stage)
            .map_err(|error| format!("Could not clean up driver setup. {error}"))?;
        result
    }

    fn install_drivers(folder: &Path, stage: &Path) -> Result<(), String> {
        let mut restart = false;
        let missing = super::missing_drivers()?;
        for driver in &DRIVERS {
            let license = folder.join(format!("{}-LICENSE.txt", driver.service));
            fs::write(license, driver.license).map_err(|error| error.to_string())?;
            if missing.contains(&driver.service) {
                restart |= install(driver, stage)?;
            }
        }
        if restart {
            return Err(
                "Windows installed the drivers. Restart Windows before using Play mode.".into(),
            );
        }
        Ok(())
    }
}

#[cfg(feature = "bundled-drivers")]
pub use bundled::run;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_offers_only_absent_drivers_and_reports_detection_errors() {
        assert!(missing_with(|_| Ok(true)).unwrap().is_empty());
        assert_eq!(
            missing_with(|name| Ok(name == "ViGEmBus")).unwrap(),
            ["HidHide"]
        );
        assert_eq!(
            missing_with(|name| Ok(name == "HidHide")).unwrap(),
            ["ViGEmBus"]
        );
        assert_eq!(
            missing_with(|_| Ok(false)).unwrap(),
            ["ViGEmBus", "HidHide"]
        );
        assert!(missing_with(|_| Err("Access denied".into())).is_err());
    }
}
