#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod installed;

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    std::process::Command::new(installed::executable()?).spawn()?;
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
