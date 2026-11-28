// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{env, fs};

use unkernel_android::{Console, GuestServices, run_with_services};

#[test]
#[ignore = "uses the prepared Android kernel and distro assets"]
fn alpine_uses_networking_shared_files_and_media() {
    let assets = PathBuf::from(env::var_os("UNKERNEL_ANDROID_ASSETS").unwrap());
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let work = env::temp_dir().join(format!("unkernel-devices-{}-{unique}", std::process::id()));
    let shared = work.join("shared");
    fs::create_dir_all(&shared).unwrap();
    let _cleanup = Cleanup(work.clone());
    fs::write(shared.join("host.txt"), "from-host\n").unwrap();
    fs::write(work.join("private.txt"), "outside the export\n").unwrap();
    std::os::unix::fs::symlink("../private.txt", shared.join("escape")).unwrap();

    let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let tcp_port = tcp.local_addr().unwrap().port();
    let http = thread::spawn(move || {
        let (mut stream, _) = tcp.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            assert!(request.len() < 8192);
        }
        assert!(request.starts_with(b"GET /test HTTP/"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhttp-good")
            .unwrap();
    });

    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let udp_port = udp.local_addr().unwrap().port();
    udp.set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    let echo = thread::spawn(move || {
        let mut data = [0; 64];
        let (count, peer) = udp.recv_from(&mut data).unwrap();
        assert_eq!(&data[..count], b"guest-udp");
        udp.send_to(b"udp-good", peer).unwrap();
    });

    let console = Arc::new(Console::default());
    console.resize(120, 40);
    console.media.enable();
    let audio_console = console.clone();
    let audio = thread::spawn(move || {
        let mut pcm = 0;
        while let Some(packet) = audio_console.media.read_audio() {
            if packet[0] == 3 {
                pcm += packet.len() - 1;
            }
        }
        pcm
    });
    let vm_console = console.clone();
    let vm_share = shared.clone();
    let vm = thread::spawn(move || {
        run_with_services(
            &assets.join("kernel.wasm"),
            &assets.join("alpine.erofs"),
            &work.join("kwdata.ext4"),
            Some(&work.join("cache")),
            vm_console,
            GuestServices {
                shared_folder: &vm_share,
                streams: &assets.join("streams.js"),
                host_loopback: true,
            },
        )
    });
    let reader = console.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buffer = [0; 16384];
        loop {
            let n = reader.read_output(&mut buffer);
            if n == 0 || tx.send(buffer[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let commands = format!(
        "ip -4 addr show dev eth0; nslookup localhost 10.0.42.3; \
         busybox wget -T 10 -qO- http://10.0.42.2:{tcp_port}/test; echo; \
         printf guest-udp | nc -u -w 3 10.0.42.2 {udp_port}; echo; \
         cat /mnt/android/host.txt; \
         test ! -e /mnt/android/escape && echo share-isolated; \
         mkdir /mnt/android/guest; echo from-guest >/mnt/android/guest/new; \
         touch /mnt/android/guest/new; \
         mv /mnt/android/guest/new /mnt/android/guest/done; sync; \
         exec 3>/dev/fb0; printf '\\021\\042\\063\\000' >&3; \
         echo display-ready; \
         dd if=/dev/input/event2 bs=24 count=1 2>/dev/null | od -An -t u2 -j 16; \
         exec 3>&-; dd if=/dev/zero of=/dev/dsp bs=800 count=4; sleep 1; echo shutdown-ready; sleep 300\r"
    );
    let mut output = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(140);
    let mut sent = false;
    let mut framebuffer = false;
    let mut waiting_for_pointer = false;
    let mut shutdown_requested = false;
    loop {
        if Instant::now() >= deadline {
            console.stop();
            panic!("guest did not finish\n{}", String::from_utf8_lossy(&output));
        }
        if waiting_for_pointer {
            let shape = console.media.read_frame(&console, |pixels| {
                framebuffer |= pixels.first().copied() == Some(0xff33_2211u32 as i32);
                true
            });
            if framebuffer {
                if shape > 0 {
                    assert_eq!(shape, (640i64 << 32) | 480);
                }
                console.media.pointer(&console, 231, 456, 1);
            }
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(bytes) => {
                output.extend(bytes);
                let text = String::from_utf8_lossy(&output);
                if !shutdown_requested && text.contains("\r\nshutdown-ready\r\n") {
                    console.request_poweroff();
                    shutdown_requested = true;
                }
                if !sent && text.contains('⇒') && text.contains("Shared files mounted") {
                    assert_eq!(console.send(commands.as_bytes()), commands.len());
                    sent = true;
                }
                waiting_for_pointer =
                    text.contains("\r\ndisplay-ready\r\n") && !text.contains(" 231 ");
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    let output = String::from_utf8_lossy(&output);
    assert_eq!(vm.join().unwrap().unwrap(), 0, "{output}");
    for expected in [
        "10.0.42.15/24",
        "127.0.0.1",
        "\r\nhttp-good\r\n",
        "\r\nudp-good\r\n",
        "\r\nfrom-host\r\n",
        "\r\nshare-isolated\r\n",
        " 231 ",
    ] {
        assert!(output.contains(expected), "missing {expected:?}\n{output}");
    }
    assert_eq!(
        fs::read_to_string(shared.join("guest/done")).unwrap(),
        "from-guest\n"
    );
    http.join().unwrap();
    echo.join().unwrap();
    assert!(
        framebuffer,
        "guest framebuffer was never displayed\n{output}"
    );
    assert!(
        audio.join().unwrap() > 0,
        "guest sent no PCM audio\n{output}"
    );
}

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
