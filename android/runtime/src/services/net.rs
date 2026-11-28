// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use super::Event;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::mpsc::{Receiver, Sender, channel};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const MAX_SOCKETS: usize = 256;
const MAX_PENDING_TCP: usize = 2 * 1024 * 1024;

pub enum Message {
    Connect,
    Data(Vec<u8>),
    End,
    Drain(usize),
    Close(Option<&'static str>),
}

enum Action {
    Bytes(Vec<u8>),
    End,
    Pause(bool),
}

struct Socket {
    tx: Sender<Action>,
    task: JoinHandle<()>,
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Net {
    tx: Sender<Event>,
    sockets: HashMap<u32, Socket>,
    lookups: usize,
}

impl Net {
    pub fn new(tx: Sender<Event>) -> Self {
        Self {
            tx,
            sockets: HashMap::new(),
            lookups: 0,
        }
    }

    pub fn open(&mut self, id: u32, kind: &str, host: &str, port: u16) -> bool {
        if self.sockets.len() >= MAX_SOCKETS {
            return false;
        }
        let Ok(host) = host.parse::<Ipv4Addr>() else {
            return false;
        };
        let addr = SocketAddrV4::new(host, port);
        let (tx, rx) = channel(128);
        let events = self.tx.clone();
        let task = match kind {
            "tcp" => tokio::spawn(async move {
                let result = tcp(addr, rx, &events, id).await;
                send_close(&events, id, result).await;
            }),
            "udp" => tokio::spawn(async move {
                let result = udp(addr, rx, &events, id).await;
                send_close(&events, id, result).await;
            }),
            _ => return false,
        };
        self.sockets.insert(id, Socket { tx, task });
        true
    }

    pub fn action(&mut self, id: u32, op: &str, bytes: Option<&[u8]>) -> bool {
        if op == "destroy" {
            return self.sockets.remove(&id).is_some();
        }
        let Some(socket) = self.sockets.get(&id) else {
            return false;
        };
        let action = match op {
            "write" => {
                let Some(bytes) = bytes.filter(|b| b.len() <= 65_535) else {
                    return false;
                };
                Action::Bytes(bytes.to_vec())
            }
            "end" => Action::End,
            "pause" => Action::Pause(true),
            "resume" => Action::Pause(false),
            _ => return false,
        };
        socket.tx.try_send(action).is_ok()
    }

    pub fn lookup(&mut self, id: u32, host: String) -> bool {
        if self.lookups >= 32 || host.len() > 253 {
            return false;
        }
        self.lookups += 1;
        let events = self.tx.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                Ok::<_, io::Error>(
                    (host.as_str(), 0)
                        .to_socket_addrs()?
                        .filter_map(|addr| match addr {
                            SocketAddr::V4(v4) => Some(v4.ip().to_string()),
                            SocketAddr::V6(_) => None,
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .await;
            let (addresses, error) = match result {
                Ok(Ok(addresses)) => (addresses, None),
                Ok(Err(error))
                    if [
                        "Name or service not known",
                        "No address associated",
                        "nodename nor servname",
                    ]
                    .iter()
                    .any(|message| error.to_string().contains(message)) =>
                {
                    (Vec::new(), Some("ENOTFOUND"))
                }
                _ => (Vec::new(), Some("EAI_AGAIN")),
            };
            let _ = events.send(Event::Lookup(id, addresses, error)).await;
        });
        true
    }

    pub fn looked_up(&mut self) {
        self.lookups = self.lookups.saturating_sub(1);
    }
}

async fn deliver(events: &Sender<Event>, id: u32, event: Message) -> io::Result<()> {
    events
        .send(Event::Socket(id, event))
        .await
        .map_err(|_| io::ErrorKind::BrokenPipe.into())
}

async fn send_close(events: &Sender<Event>, id: u32, result: io::Result<()>) {
    let error = result.err().map(|e| match e.kind() {
        io::ErrorKind::ConnectionRefused => "ECONNREFUSED",
        io::ErrorKind::ConnectionReset => "ECONNRESET",
        io::ErrorKind::TimedOut => "ETIMEDOUT",
        io::ErrorKind::AddrNotAvailable => "EADDRNOTAVAIL",
        _ => "EIO",
    });
    let _ = deliver(events, id, Message::Close(error)).await;
}

async fn tcp(
    addr: SocketAddrV4,
    mut commands: Receiver<Action>,
    events: &Sender<Event>,
    id: u32,
) -> io::Result<()> {
    let mut stream = timeout(Duration::from_secs(20), TcpStream::connect(addr))
        .await
        .map_err(|_| io::ErrorKind::TimedOut)??;
    stream.set_nodelay(true)?;
    deliver(events, id, Message::Connect).await?;

    let mut buffer = [0; 16 * 1024];
    let mut pending: VecDeque<Vec<u8>> = VecDeque::new();
    let mut bytes = 0;
    let mut offset = 0;
    let mut paused = false;
    let mut reading = true;
    let mut writing = true;
    let mut fin = false;
    while reading || writing {
        if writing && fin && pending.is_empty() {
            stream.shutdown().await?;
            writing = false;
        }
        if !reading && !writing {
            break;
        }
        tokio::select! {
            command = commands.recv() => match command {
                Some(Action::Bytes(data)) if writing && !fin => {
                    if data.is_empty() { continue; }
                    bytes += data.len();
                    if bytes > MAX_PENDING_TCP { return Err(io::ErrorKind::OutOfMemory.into()); }
                    pending.push_back(data);
                }
                Some(Action::End) => fin = true,
                Some(Action::Pause(pause)) => paused = pause,
                Some(Action::Bytes(_)) => return Err(io::ErrorKind::BrokenPipe.into()),
                None => return Ok(()),
            },
            readable = stream.readable(), if reading && !paused => {
                readable?;
                match stream.try_read(&mut buffer) {
                    Ok(0) => {
                        reading = false;
                        deliver(events, id, Message::End).await?;
                    }
                    Ok(n) => deliver(events, id, Message::Data(buffer[..n].to_vec())).await?,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e),
                }
            }
            writable = stream.writable(), if writing && !pending.is_empty() => {
                writable?;
                let data = pending.front().unwrap();
                match stream.try_write(&data[offset..]) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => {
                        bytes -= n;
                        offset += n;
                        if offset == data.len() {
                            pending.pop_front();
                            offset = 0;
                        }
                        deliver(events, id, Message::Drain(n)).await?;
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(())
}

async fn udp(
    addr: SocketAddrV4,
    mut commands: Receiver<Action>,
    events: &Sender<Event>,
    id: u32,
) -> io::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.connect(addr).await?;
    let mut buffer = vec![0; 65_535];
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                Some(Action::Bytes(data)) => { socket.send(&data).await?; }
                Some(_) => {}
                None => return Ok(()),
            },
            n = socket.recv(&mut buffer) => {
                // The guest's Ethernet MTU is 1500. Larger datagrams would
                // require IPv4 fragmentation in the SDK.
                let n = n?;
                if n <= 1472 {
                    deliver(events, id, Message::Data(buffer[..n].to_vec())).await?;
                }
            }
        }
    }
}
