//! Encrypted data dirs (SPEC §9.1) before the TUI starts: the passcode prompt (no echo, from
//! the terminal) or `--passcode-cmd`, and the `--encrypt` / `--change-passcode` /
//! `--decrypt` maintenance runs. Passcodes are never taken from argv or the environment
//! (`ps` and `/proc/*/environ` show those).

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use rainshadow_core::atrest::{self, DataKey};
use rainshadow_core::{Client, ClientError};
use zeroize::Zeroizing;

pub type Passcode = Zeroizing<String>;

/// Run `cmd` with `sh -c` and take its stdout, minus one trailing newline, as the passcode
/// (`op read op://vault/rainshadow/password`, `pass show rainshadow`, `security
/// find-generic-password -w -s rainshadow`, …). Its stderr and stdin stay on the terminal.
pub fn from_cmd(cmd: &str) -> anyhow::Result<Passcode> {
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("running passcode command {cmd:?}"))?;
    let bytes = Zeroizing::new(out.stdout);
    if !out.status.success() {
        bail!("passcode command {cmd:?} failed ({})", out.status);
    }
    let mut s = Zeroizing::new(
        String::from_utf8(bytes.to_vec()).context("passcode command printed non-UTF-8")?,
    );
    if s.ends_with('\n') {
        s.pop();
        if s.ends_with('\r') {
            s.pop();
        }
    }
    if s.is_empty() {
        bail!("passcode command {cmd:?} printed nothing");
    }
    Ok(s)
}

fn prompt(msg: &str) -> anyhow::Result<Passcode> {
    rpassword::prompt_password(msg)
        .map(Zeroizing::new)
        .context("can't ask for the passcode without a terminal (use --passcode-cmd)")
}

/// Unlock `dir`: from `cmd` if given (one try), else up to three prompts. Returns the key and
/// the passcode that worked (the maintenance runs need it again).
pub fn unlock(dir: &Path, cmd: Option<&str>) -> anyhow::Result<(DataKey, Passcode)> {
    if let Some(cmd) = cmd {
        let p = from_cmd(cmd)?;
        return match atrest::unlock(dir, &p) {
            Ok(k) => Ok((k, p)),
            Err(ClientError::WrongPasscode) => bail!("wrong passcode (from --passcode-cmd)"),
            Err(e) => Err(e.into()),
        };
    }
    for _ in 0..3 {
        let p = prompt(&format!("passcode for {}: ", dir.display()))?;
        match atrest::unlock(dir, &p) {
            Ok(k) => return Ok((k, p)),
            Err(ClientError::WrongPasscode) => eprintln!("wrong passcode"),
            Err(e) => return Err(e.into()),
        }
    }
    bail!("wrong passcode")
}

/// A new passcode: from `cmd`, or typed twice.
pub fn new_passcode(cmd: Option<&str>) -> anyhow::Result<Passcode> {
    if let Some(cmd) = cmd {
        let p = from_cmd(cmd)?;
        atrest::check_new_passcode(&p)?;
        return Ok(p);
    }
    for _ in 0..3 {
        let p = prompt(&format!(
            "new passcode (at least {} characters): ",
            atrest::MIN_PASSCODE_LEN
        ))?;
        if let Err(e) = atrest::check_new_passcode(&p) {
            eprintln!("{e}");
            continue;
        }
        if *prompt("same passcode again: ")? == *p {
            return Ok(p);
        }
        eprintln!("those don't match");
    }
    bail!("no new passcode set")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maintenance {
    Encrypt,
    ChangePasscode,
    Decrypt,
}

/// Does `m` make sense for this dir? Checked before the passcode prompt.
pub fn check(m: Maintenance, dir: &Path, encrypted: bool) -> anyhow::Result<()> {
    match (m, encrypted) {
        (Maintenance::Encrypt, true) => bail!("{} is already encrypted", dir.display()),
        (Maintenance::ChangePasscode | Maintenance::Decrypt, false) => {
            bail!("{} isn't encrypted (use --encrypt)", dir.display())
        }
        _ => Ok(()),
    }
}

/// Run one maintenance action on an opened client and report it on stdout.
pub async fn run(
    m: Maintenance,
    client: &Client,
    dir: &Path,
    current: Option<&Passcode>,
    new_cmd: Option<&str>,
) -> anyhow::Result<()> {
    match (m, current) {
        (Maintenance::Encrypt, Some(_)) => bail!("{} is already encrypted", dir.display()),
        (Maintenance::Encrypt, None) => {
            let p = new_passcode(new_cmd)?;
            client.enable_encryption(&p).await?;
            println!("rainshadow: {} is now encrypted.", dir.display());
            println!("  There is no way to recover it without the passcode.");
            println!("  Copies of the old plaintext files can survive in Time Machine backups and");
            println!("  APFS snapshots made before now; delete those if that matters to you.");
        }
        (_, None) => bail!("{} isn't encrypted (use --encrypt)", dir.display()),
        (Maintenance::ChangePasscode, Some(old)) => {
            let p = new_passcode(new_cmd)?;
            client.change_passcode(old, &p).await?;
            println!("rainshadow: passcode changed for {}.", dir.display());
        }
        (Maintenance::Decrypt, Some(old)) => {
            client.disable_encryption(old).await?;
            println!(
                "rainshadow: {} is decrypted; its files are plaintext (0600) again.",
                dir.display()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passcode_cmd_strips_one_newline() {
        assert_eq!(*from_cmd("printf 'hunter2 two\\n'").unwrap(), "hunter2 two");
        assert_eq!(*from_cmd("printf 'a b\\r\\n'").unwrap(), "a b");
        assert_eq!(*from_cmd("printf 'keep\\n\\n'").unwrap(), "keep\n");
        assert!(from_cmd("exit 3").is_err());
        assert!(from_cmd("true").is_err());
    }
}
