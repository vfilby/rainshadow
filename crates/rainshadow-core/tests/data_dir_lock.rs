//! Data-dir lock (C5) across processes. Separate test binary on purpose: it spawns a child,
//! and a forked child briefly inherits every open fd (including other tests' locks).

use rainshadow_core::{Client, ClientConfig, ClientError};

/// A client killed with SIGKILL (no cleanup) must not wedge the data dir: the kernel drops
/// the flock with the process, and the leftover `lock` file doesn't matter.
#[tokio::test]
async fn lock_of_killed_process_is_released() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("lock");
    std::fs::write(&p, "").unwrap();
    let status = std::process::Command::new("perl")
        .arg("-e")
        .arg(r#"use Fcntl ':flock'; open(F, '+<', $ARGV[0]) or die; flock(F, LOCK_EX) or die; print F $$; kill 'KILL', $$;"#)
        .arg(&p)
        .status();
    let Ok(status) = status else { return }; // no perl: nothing to test
    assert!(!status.success(), "holder should have died by SIGKILL");
    assert!(p.exists(), "the crash leaves the lock file behind");
    let c = Client::open(ClientConfig::new(d.path().to_path_buf()))
        .await
        .expect("kernel releases flock when the holder dies");
    drop(c);
}

/// While a holder is alive, a second client gets a display-ready Locked error.
#[tokio::test]
async fn live_holder_blocks_a_second_client() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("lock");
    std::fs::write(&p, "").unwrap();
    // Holder takes the lock, writes its pid, signals readiness on stdout, then waits for
    // stdin to close.
    let mut child = match std::process::Command::new("perl")
        .arg("-e")
        .arg(r#"use Fcntl ':flock'; use IO::Handle; open(F, '+<', $ARGV[0]) or die; flock(F, LOCK_EX) or die; truncate(F, 0); print F $$; F->flush; print "ready\n"; STDOUT->flush; <STDIN>;"#)
        .arg(&p)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return,
    };
    let pid = child.id();
    {
        use std::io::BufRead;
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line.trim(), "ready");
    }
    match Client::open(ClientConfig::new(d.path().to_path_buf())).await {
        Err(ClientError::Locked(m)) => assert!(m.contains(&format!("pid {pid}")), "{m}"),
        Err(e) => panic!("expected Locked, got {e:?}"),
        Ok(_) => panic!("expected Locked, got a client"),
    }
    drop(child.stdin.take());
    child.wait().unwrap();
    Client::open(ClientConfig::new(d.path().to_path_buf()))
        .await
        .expect("free once the holder exits");
}
