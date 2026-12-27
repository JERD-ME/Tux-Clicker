//! Words on a socket, for the protocols that this app speaks itself.

use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;

use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, recvmsg, sendmsg};

/// Words that are put together one after the other.
#[derive(Default)]
pub struct Words(pub Vec<u8>);

impl Words {
    pub fn u32(mut self, n: u32) -> Words {
        self.0.extend(n.to_ne_bytes());
        self
    }

    pub fn u64(mut self, n: u64) -> Words {
        self.0.extend(n.to_ne_bytes());
        self
    }

    pub fn text(mut self, text: &str) -> Words {
        self = self.u32(text.len() as u32 + 1);
        self.0.extend(text.as_bytes());
        self.0.push(0);
        while !self.0.len().is_multiple_of(4) {
            self.0.push(0);
        }
        self
    }
}

pub fn words() -> Words {
    Words::default()
}

pub fn unreadable() -> io::Error {
    io::Error::other("The desktop sent something unreadable.")
}

pub fn u32_at(data: &[u8], at: usize) -> io::Result<u32> {
    data.get(at..at + 4).map(|b| u32::from_ne_bytes(b.try_into().unwrap())).ok_or_else(unreadable)
}

pub fn u64_at(data: &[u8], at: usize) -> io::Result<u64> {
    data.get(at..at + 8).map(|b| u64::from_ne_bytes(b.try_into().unwrap())).ok_or_else(unreadable)
}

pub fn text_at(data: &[u8], at: usize) -> io::Result<String> {
    let size = u32_at(data, at)? as usize;
    let text = data.get(at + 4..(at + 3).saturating_add(size)).ok_or_else(unreadable)?;
    Ok(String::from_utf8_lossy(text).into_owned())
}

/// Sends words, and a file beside them.
pub fn send_file(wire: &UnixStream, data: &[u8], file: BorrowedFd) -> io::Result<()> {
    let files = [file];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut beside = SendAncillaryBuffer::new(&mut space);
    beside.push(SendAncillaryMessage::ScmRights(&files));
    let sent = sendmsg(wire, &[IoSlice::new(data)], &mut beside, SendFlags::empty())?;
    if sent == data.len() { Ok(()) } else { Err(io::ErrorKind::WriteZero.into()) }
}

/// Reads what is there, and the files that came beside it. It waits for as long as the socket was told to.
pub fn receive(wire: &UnixStream, into: &mut Vec<u8>, files: &mut Vec<OwnedFd>) -> io::Result<usize> {
    let mut data = [0u8; 65536];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(28))];
    let mut beside = RecvAncillaryBuffer::new(&mut space);
    let got = loop {
        match recvmsg(wire, &mut [IoSliceMut::new(&mut data)], &mut beside, RecvFlags::CMSG_CLOEXEC) {
            Err(rustix::io::Errno::INTR) => continue,
            other => break other?.bytes,
        }
    };
    for one in beside.drain() {
        if let RecvAncillaryMessage::ScmRights(more) = one {
            files.extend(more);
        }
    }
    into.extend(&data[..got]);
    Ok(got)
}
