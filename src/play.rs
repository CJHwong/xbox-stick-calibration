use crate::{
    cloak::Cloak,
    profile::{self, Profile},
    read_pad, Pad,
};
use std::{
    fs,
    io::{self, BufRead},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use vigem_client::{Client, TargetId, XButtons, XGamepad, Xbox360Wired};

fn report(pad: Pad, profiles: &[Profile; 2]) -> XGamepad {
    let [thumb_lx, thumb_ly] = profiles[0].map([pad.lx, pad.ly]);
    let [thumb_rx, thumb_ry] = profiles[1].map([pad.rx, pad.ry]);
    XGamepad {
        buttons: XButtons(pad.buttons),
        left_trigger: pad.lt,
        right_trigger: pad.rt,
        thumb_lx,
        thumb_ly,
        thumb_rx,
        thumb_ry,
    }
}

fn single_controller() -> Result<u32, String> {
    let slots: Vec<_> = (0..4).filter(|&slot| read_pad(slot).is_some()).collect();
    match slots.as_slice() {
        [slot] => Ok(*slot),
        [] => Err("Turn on your Xbox controller, then start Play again.".into()),
        _ => Err("Connect only the controller you calibrated before starting Play.".into()),
    }
}

fn check_game_visibility() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    // A fresh reader outside the HidHide application list has the same view as a new game.
    let script = r#"
$ErrorActionPreference = 'Stop'
Add-Type -Name Controller -Namespace Probe -MemberDefinition '[DllImport("xinput1_4.dll")] public static extern uint XInputGetState(uint slot, [Out] byte[] state);'
foreach ($slot in 0..3) {
    if ([Probe.Controller]::XInputGetState($slot, (New-Object byte[] 16)) -eq 0) { exit 2 }
}
exit 0
"#;
    let windows = std::env::var_os("SystemRoot").ok_or("SystemRoot is missing.")?;
    let shell =
        std::path::PathBuf::from(windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let status = Command::new(shell)
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|err| format!("Check game input visibility: {err}"))?;
    match status.status.code() {
        Some(0) => Ok(()),
        Some(2) => Err("Windows still exposes the physical controller. Turn the controller off and on, then retry Play.".into()),
        _ => Err(format!("Could not check game input visibility. {}", String::from_utf8_lossy(&status.stderr).trim())),
    }
}

fn feed(slot: u32, profiles: &[Profile; 2]) -> Result<(), String> {
    let client = Client::connect().map_err(|err| format!("Open ViGEmBus: {err}"))?;
    let mut target = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
    target
        .plugin()
        .map_err(|err| format!("Connect virtual controller: {err}"))?;
    target
        .wait_ready()
        .map_err(|err| format!("Wait for virtual controller: {err}"))?;
    // XInput assigns slots per process. The bus index can also be zero when
    // Bluetooth already occupies slot zero in this process.
    let deadline = Instant::now() + Duration::from_secs(5);
    let index = loop {
        let others: Vec<_> = (0..4)
            .filter(|other| *other != slot && read_pad(*other).is_some())
            .collect();
        if let [index] = others.as_slice() {
            break *index;
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "Could not identify the second XInput slot. Source {slot}, other slots {others:?}."
            ));
        }
        thread::sleep(Duration::from_millis(40));
    };
    let (stop_tx, stop_rx) = mpsc::channel();
    thread::spawn(move || {
        // The parent closes this pipe even when its window terminates unexpectedly.
        let _ = io::stdin()
            .lock()
            .lines()
            .map_while(Result::ok)
            .find(|line| line.trim() == "stop");
        let _ = stop_tx.send(());
    });
    let mut last = None;
    let mut last_checked = Instant::now();
    loop {
        let raw = read_pad(slot)
            .ok_or("Physical controller disconnected. Reconnect it and start Play again.")?;
        let mapped = report(raw, profiles);
        if last != Some(mapped) {
            target
                .update(&mapped)
                .map_err(|err| format!("Send controller input: {err}"))?;
            if last.is_none() {
                eprintln!("Play is ready. Launch your game.");
                println!("Play ready. Physical slot {slot}, virtual slot {index}. First report {mapped:?}");
            }
            last = Some(mapped);
        }
        if last_checked.elapsed() >= Duration::from_secs(1) {
            if read_pad(index).is_none() {
                return Err("Windows reassigned the virtual controller. Start Play again.".into());
            }
            last_checked = Instant::now();
        }
        if stop_rx.recv_timeout(Duration::from_millis(4)).is_ok() {
            break;
        }
    }
    target
        .unplug()
        .map_err(|err| format!("Remove virtual controller: {err}"))
}

pub fn run() -> Result<(), String> {
    let path = profile::folder()?.join("circles.json");
    let contents = fs::read(path).map_err(|err| format!("Read saved calibration: {err}"))?;
    let profiles: [Profile; 2] =
        serde_json::from_slice(&contents).map_err(|err| err.to_string())?;
    if !profiles.iter().all(Profile::valid) {
        return Err("Invalid saved calibration.".into());
    }
    cloak_recover_and_play(&profiles)
}

fn cloak_recover_and_play(profiles: &[Profile; 2]) -> Result<(), String> {
    crate::cloak::recover()?;
    let slot = single_controller()?;
    let mut cloak = Cloak::enable()?;
    let result = check_game_visibility().and_then(|_| feed(slot, profiles));
    let cleanup = cloak.restore();
    match (result, cleanup) {
        (Err(play), Err(restore)) => Err(format!("{play}. Restore physical controller: {restore}")),
        (Err(err), _) | (_, Err(err)) => Err(err),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarding_preserves_buttons_and_both_triggers() {
        let profile = Profile {
            full_travel: None,
            center: [200.0, 1000.0],
            spans: [30000.0; 4],
            rim: [1.0; 24],
            noise: 0.01,
            down_mid: None,
        };
        let source = Pad {
            buttons: 0xb7f9,
            lt: 13,
            rt: 239,
            lx: 200,
            ly: 1000,
            rx: 200,
            ry: -29000,
        };
        let output = report(source, &[profile.clone(), profile]);
        assert_eq!(
            (
                output.buttons.raw,
                output.left_trigger,
                output.right_trigger
            ),
            (0xb7f9, 13, 239)
        );
        assert_eq!(
            (
                output.thumb_lx,
                output.thumb_ly,
                output.thumb_rx,
                output.thumb_ry
            ),
            (0, 0, 0, -32768)
        );
    }
}
