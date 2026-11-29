// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use unkernel_android::{BootOptions, Console, backup_disk, restore_disk, run_configured};

#[test]
#[ignore = "uses the prepared Android kernel and distro assets"]
fn resizing_ram_and_restoring_a_backup_keep_guest_files() {
    let assets = PathBuf::from(
        env::var_os("UNKERNEL_ANDROID_ASSETS")
            .expect("set UNKERNEL_ANDROID_ASSETS to the prepared asset directory"),
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temporary =
        env::temp_dir().join(format!("unkernel-android-{}-{unique}", std::process::id()));
    fs::create_dir(&temporary).unwrap();
    let _cleanup = RemoveDir(temporary.clone());

    let first = boot(
        &assets,
        &temporary,
        "alpine",
        128,
        "uname -m; cat /etc/alpine-release; stty size; seq 100 | tail -n 1; \
         dd if=/dev/zero of=/home/user/io-check bs=1M count=8 2>/dev/null && sync && \
         sudo sh -c 'echo 3 >/proc/sys/vm/drop_caches' && sha256sum /home/user/io-check; \
         rm /home/user/io-check; \
         printf '%s-%s\\n' disk retained > /home/user/android-test; sync; poweroff",
    );
    for expected in ["aarch64", "3.24.4", "30 100", "100"] {
        assert!(
            first.contains(&format!("\r\n{expected}\r\n")),
            "missing {expected}\n{first}"
        );
    }
    assert!(
        first.contains(
            "2daeb1f36095b44b318410b3f4e8b5d989dcc7bb023d1426c492dab0a3053e74  /home/user/io-check"
        ),
        "{first}"
    );

    let second = boot(
        &assets,
        &temporary,
        "alpine",
        4096,
        "awk '/^MemTotal:/{print \"ram-kib\",$2}' /proc/meminfo; cat /home/user/android-test; poweroff",
    );
    let guest_kib = second.lines().find_map(|line| {
        line.strip_prefix("ram-kib ")
            .and_then(|value| value.parse::<u32>().ok())
    });
    assert!(
        guest_kib.is_some_and(|size| (3900 * 1024..=4096 * 1024).contains(&size)),
        "{second}"
    );
    assert!(second.contains("\r\ndisk-retained\r\n"), "{second}");

    let debian = boot(
        &assets,
        &temporary,
        "debian",
        256,
        concat!(
            "echo; cat /usr/lib/kw-distro; test ! -e ~/android-test && echo debian-home-clean; \
         test -x /usr/lib/kw/android/debian-docker && test -x /usr/local/bin/docker && \
         sudo /usr/lib/kw/android/start-debian-docker start && \
         ! pgrep -x containerd >/dev/null && echo unused-docker-service-skipped; \
         echo debian-retained > ~/android-test; ",
            // On the next Debian boot, runlevel 2 can finish only after the
            // interactive console has sent its signal. Bound both waits.
            r#"printf '%s\n' '#!/bin/sh' '[ "$1" = 2 ] || exit 0' "#,
            r#"'for i in $(seq 10); do [ ! -e /tmp/console-up ] || { touch /tmp/service-up; exec sleep 180; }; sleep 1; done' "#,
            "> /tmp/test-rc && sudo install -m755 /tmp/test-rc /etc/init.d/rc.android-test && \
          sudo mv /etc/init.d/rc.android-test /etc/init.d/rc && \
          sudo ln -s ../init.d/rc /etc/rc2.d/S99android-test; poweroff"
        ),
    );
    assert!(
        debian.contains("\r\ndebian\r\n")
            && debian.contains("\r\ndebian-home-clean\r\n")
            && debian.contains("\r\nunused-docker-service-skipped\r\n"),
        "{debian}"
    );

    let archive = temporary.join("guest.ext4.gz");
    backup_disk(
        &temporary.join("kwdata.ext4"),
        fs::File::create(&archive).unwrap(),
        |_, _| Ok(()),
    )
    .unwrap();
    let restored = temporary.join("restored");
    fs::create_dir(&restored).unwrap();
    restore_disk(
        &restored.join("kwdata.ext4"),
        fs::File::open(archive).unwrap(),
        |_, _| Ok(()),
    )
    .unwrap();
    let third = boot(
        &assets,
        &restored,
        "alpine",
        128,
        "cat /home/user/android-test; poweroff",
    );
    assert!(third.contains("\r\ndisk-retained\r\n"), "{third}");
    let fourth = boot(
        &assets,
        &restored,
        "debian",
        256,
        "echo; cat ~/android-test; touch /tmp/console-up; \
         for i in $(seq 10); do test ! -e /tmp/service-up || break; sleep 1; done; \
         test -e /tmp/service-up && echo console-during-service-start; poweroff",
    );
    assert!(fourth.contains("\r\ndebian-retained\r\n"), "{fourth}");
    assert!(
        fourth.contains("\r\nconsole-during-service-start\r\n"),
        "{fourth}"
    );
}

fn boot(assets: &Path, temporary: &Path, distro: &str, memory_mib: u32, command: &str) -> String {
    let console = Arc::new(Console::default());
    console.resize(100, 30);
    let vm_console = Arc::clone(&console);
    let kernel = assets.join("kernel.wasm");
    let image = assets.join(format!("{distro}.erofs"));
    let data = temporary.join("kwdata.ext4");
    let cache = temporary.join("cache");
    let vm = thread::spawn(move || {
        run_configured(
            &kernel,
            &image,
            &data,
            Some(&cache),
            vm_console,
            BootOptions {
                memory_mib,
                ..BootOptions::default()
            },
        )
    });
    let output = Arc::clone(&console);
    let (tx, rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut bytes = [0; 16384];
        loop {
            let n = output.read_output(&mut bytes);
            if n == 0 || tx.send(bytes[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(120);
    let mut bytes = Vec::new();
    let mut sent = false;
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(chunk) => {
                bytes.extend_from_slice(&chunk);
                if !sent && String::from_utf8_lossy(&bytes).contains('⇒') {
                    let input = format!("{command}\r");
                    assert_eq!(console.send(input.as_bytes()), input.len());
                    sent = true;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                console.stop();
                panic!(
                    "guest did not finish in time\n{}",
                    String::from_utf8_lossy(&bytes)
                );
            }
        }
    }
    reader.join().unwrap();
    let output = String::from_utf8_lossy(&bytes).into_owned();
    assert_eq!(vm.join().unwrap().unwrap(), 0, "{output}");
    assert!(sent, "{output}");
    output
}

struct RemoveDir(PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
