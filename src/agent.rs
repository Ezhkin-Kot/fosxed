use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::platform::uid;

const LABEL: &str = "com.fosxed.agent";
// launchctl error 113: Could not find specified service.
const SERVICE_NOT_FOUND: i32 = 113;

struct Agent {
    plist: PathBuf,
    log: PathBuf,
    domain: String,
}

impl Agent {
    fn current() -> Result<Self, String> {
        let home = PathBuf::from(env::var_os("HOME").ok_or("HOME is not set")?);
        if !home.is_absolute() {
            return Err("HOME must be an absolute path".into());
        }
        Ok(Self {
            plist: home
                .join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist")),
            log: home.join("Library/Logs/fosxed.log"),
            domain: format!("gui/{}", uid()),
        })
    }

    fn stop(&self) -> Result<(), String> {
        let target = format!("{}/{LABEL}", self.domain);
        stop_service(|action| {
            let argument = match action {
                StopAction::Bootout | StopAction::PrintService => &target,
                StopAction::PrintDomain => &self.domain,
            };
            launchctl(action.command(), &[OsStr::new(argument)])
        })
    }

    fn remove(&self, stop: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        stop()?;
        match fs::remove_file(&self.plist) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Cannot remove {}: {e}", self.plist.display())),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopAction {
    Bootout,
    PrintService,
    PrintDomain,
}

impl StopAction {
    fn command(self) -> &'static str {
        match self {
            Self::Bootout => "bootout",
            Self::PrintService | Self::PrintDomain => "print",
        }
    }
}

fn stop_service(
    mut invoke: impl FnMut(StopAction) -> Result<Output, String>,
) -> Result<(), String> {
    let result = invoke(StopAction::Bootout)?;
    if result.status.success() {
        return Ok(());
    }
    // bootout may return a generic failure for an unloaded service. Only
    // accept absence if we can also inspect the requested graphical domain.
    let service = invoke(StopAction::PrintService)?;
    if service.status.code() == Some(SERVICE_NOT_FOUND)
        && invoke(StopAction::PrintDomain)?.status.success()
    {
        return Ok(());
    }
    Err(launch_error("bootout", &result))
}

fn launchctl(action: &str, args: &[&OsStr]) -> Result<Output, String> {
    Command::new("/bin/launchctl")
        .arg(action)
        .args(args)
        .output()
        .map_err(|e| format!("Cannot run launchctl {action}: {e}"))
}

fn launch_error(action: &str, output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!(
        "launchctl {action} failed ({}): {}",
        output.status,
        stderr.trim()
    )
}

pub(crate) fn install() -> Result<(), String> {
    let agent = Agent::current()?;
    let exe = env::current_exe().map_err(|e| format!("Cannot resolve executable: {e}"))?;
    let parent = agent
        .plist
        .parent()
        .ok_or("Missing LaunchAgent directory")?;
    match parent.join("com.nodither.agent.plist").symlink_metadata() {
        Ok(_) => {
            return Err(
                "Remove the old nodither LaunchAgent before installing fosxed; see README".into(),
            )
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot check for the old LaunchAgent: {e}")),
    }
    let xml = plist_xml(&exe, &agent.log)?;
    create_dir(parent)?;
    create_dir(
        agent
            .log
            .parent()
            .ok_or("Missing LaunchAgent log directory")?,
    )?;
    agent.stop()?;
    fs::write(&agent.plist, xml)
        .map_err(|e| format!("Cannot write {}: {e}", agent.plist.display()))?;
    let output = launchctl(
        "bootstrap",
        &[OsStr::new(&agent.domain), agent.plist.as_os_str()],
    )?;
    if !output.status.success() {
        return Err(launch_error("bootstrap", &output));
    }
    println!(
        "LaunchAgent installed and started.\nLog file: {}",
        agent.log.display()
    );
    Ok(())
}

pub(crate) fn uninstall() -> Result<(), String> {
    let agent = Agent::current()?;
    agent.remove(|| agent.stop())?;
    println!("LaunchAgent removed.");
    Ok(())
}

fn create_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| format!("Cannot create {}: {e}", path.display()))
}

fn plist_xml(exe: &Path, log: &Path) -> Result<String, String> {
    let exe = xml_path(exe)?;
    let log = xml_path(log)?;
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array><string>{exe}</string><string>watch</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#
    ))
}

fn xml_path(path: &Path) -> Result<String, String> {
    let path = path
        .to_str()
        .ok_or_else(|| format!("LaunchAgent path is not valid UTF-8: {path:?}"))?;
    if path.chars().any(|ch| !matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')) {
        return Err(format!("LaunchAgent path contains characters not allowed in XML: {path:?}"));
    }
    Ok(path
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
        .replace('\r', "&#13;"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{ffi::OsStrExt, process::ExitStatusExt};
    use std::process::ExitStatus;

    fn output(code: i32) -> Output {
        Output {
            status: ExitStatus::from_raw(code << 8),
            stdout: vec![],
            stderr: vec![],
        }
    }

    #[test]
    fn missing_service_is_ok_only_in_an_accessible_domain() {
        for (domain_code, expected_ok) in [(0, true), (113, false)] {
            let mut calls = Vec::new();
            let result = stop_service(|action| {
                calls.push(action);
                Ok(output(match action {
                    StopAction::Bootout => 5,
                    StopAction::PrintService => SERVICE_NOT_FOUND,
                    StopAction::PrintDomain => domain_code,
                }))
            });
            assert_eq!(result.is_ok(), expected_ok);
            assert_eq!(
                calls,
                [
                    StopAction::Bootout,
                    StopAction::PrintService,
                    StopAction::PrintDomain
                ]
            );
        }
    }

    #[test]
    fn failed_stop_preserves_plist() -> std::io::Result<()> {
        let temp = Command::new("/usr/bin/mktemp")
            .args(["-d", "/tmp/fosxed-agent.XXXXXX"])
            .output()?;
        assert!(temp.status.success());
        let directory = PathBuf::from(String::from_utf8(temp.stdout).unwrap().trim());
        let agent = Agent {
            plist: directory.join("agent.plist"),
            log: directory.join("log"),
            domain: "gui/test".into(),
        };
        fs::write(&agent.plist, "original")?;
        let result = agent.remove(|| {
            stop_service(|action| Ok(output(if action == StopAction::Bootout { 5 } else { 0 })))
        });
        let preserved = fs::read_to_string(&agent.plist);
        fs::remove_dir_all(directory)?;
        assert!(result.is_err());
        assert_eq!(preserved?, "original");
        Ok(())
    }

    #[test]
    fn plist_escapes_paths_and_rejects_invalid_utf8() {
        assert!(plist_xml(Path::new("/tmp/A&B"), Path::new("/tmp/log"))
            .unwrap()
            .contains("/tmp/A&amp;B"));
        let invalid = Path::new(OsStr::from_bytes(b"/tmp/\xff"));
        assert!(plist_xml(invalid, Path::new("/tmp/log")).is_err());
    }
}
