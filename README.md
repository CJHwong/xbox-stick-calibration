# Xbox Stick Calibration

A native Windows app for testing an Xbox controller and calibrating both thumbsticks. Circle each stick against its rim, then release it. The app measures the resting center and the usable range in each direction.

Download **XboxStickCalibration.exe** from the [latest GitHub release](https://github.com/CJHwong/xbox-stick-calibration/releases/latest). Each release includes a SHA-256 checksum.

## Use the controller

1. Open **Calibration** and circle both sticks until all four sides show a check. Press **A** to save.
2. Move the sticks to compare the amber physical range with the green calibrated position.
3. Select **Start Play** before launching a game. If drivers are missing, choose **Install and play** and approve the Windows installer.
4. Close the window to keep Play running in the tray. Select **Stop Play** or **Quit** to restore the physical controller.

Open **Controller tester** to check button presses, trigger travel, and raw stick positions. Testing and calibration work without the optional drivers. The app saves profiles under `%LOCALAPPDATA%\XboxStickCalibration`.

## Compatibility

The tested configuration is 64-bit Windows 11 with one Xbox One S controller connected over Bluetooth. Play identifies the physical Microsoft Bluetooth device with product ID `02E0`. Other Xbox models and connection methods may work in the tester. Play currently requires this Bluetooth device.

Play uses ViGEmBus to present a virtual **Xbox 360 Controller** and HidHide to hide the physical controller from games. In Steam, select **Xbox 360 Controller** if offered a controller choice. If the physical controller disconnects, reconnect it and start Play again.

## Build on Windows

Install stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools, and a Windows SDK. Run these commands from the repository root in PowerShell.

For an executable with both driver installers included:

```powershell
.\build-driver-bundle.ps1
.\target\release\xbox-stick-calibration.exe
```

The script downloads pinned upstream packages, checks their hashes, and verifies the Windows installer signatures. It includes the upstream license notices in the bundle. Windows installs the drivers separately with administrator approval.

For a smaller executable, run `cargo build --release --locked`. Play can use drivers already installed on the machine.

## Development checks

```powershell
.\build-driver-bundle.ps1 -StageOnly
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
```

The calibration math lives in `src/profile.rs` and `src/scan.rs`. The window, controller diagram, and tray live in `src/ui/`. Play and driver integration live in `src/play.rs`, `src/cloak.rs`, and `src/setup.rs`.

The bundled drivers have their own upstream projects and licenses. [ViGEmBus](https://github.com/nefarius/ViGEmBus) and [HidHide](https://github.com/nefarius/HidHide).

## Publish a release

Update the package version in `Cargo.toml` and its entry in `Cargo.lock`. Push the change to `main`, then push a matching tag such as `v0.1.0`. GitHub Actions runs the Windows checks, builds the bundled executable, and publishes it with its checksum.
