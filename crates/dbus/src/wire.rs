//! Bytes and open files through a socket.

use std::io::{Error, ErrorKind, IoSlice, IoSliceMut, Read as _, Result, Write as _};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd as _, BorrowedFd};
use std::os::unix::net::UnixStream;

use rustix::cmsg_space;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};

use crate::message::Encoded;
use crate::value::File;

/// What is read at once.
const CHUNK: usize = 16 << 10;
/// The longest line in the bus's greeting.
const LINE_MAX: usize = 4096;

/// Writes a whole message.
pub(crate) fn send(mut stream: &UnixStream, message: &Encoded) -> Result<()> {
    if message.files.is_empty() {
        return stream.write_all(&message.bytes);
    }
    // One for each of `FILES_MAX`.
    let mut space = [MaybeUninit::uninit(); cmsg_space!(ScmRights(64))];
    let mut beside = SendAncillaryBuffer::new(&mut space);
    let files: Vec<BorrowedFd<'_>> = message.files.iter().map(File::as_fd).collect();
    if !beside.push(SendAncillaryMessage::ScmRights(&files)) {
        return Err(Error::from(ErrorKind::InvalidInput));
    }
    let slices = [IoSlice::new(&message.bytes)];
    let written = loop {
        match sendmsg(stream, &slices, &mut beside, SendFlags::NOSIGNAL) {
            Err(rustix::io::Errno::INTR) => {}
            written => break written?,
        }
    };
    // The files are out with the first bytes.
    stream.write_all(message.bytes.get(written..).unwrap_or_default())
}

/// Reads what there is, with the files that came. No bytes: the other side is gone.
pub(crate) fn receive(stream: &UnixStream, into: &mut Vec<u8>) -> Result<Vec<File>> {
    into.resize(CHUNK, 0);
    // As many as the kernel lets through at once.
    let mut space = [MaybeUninit::uninit(); cmsg_space!(ScmRights(253))];
    let mut beside = RecvAncillaryBuffer::new(&mut space);
    let mut slices = [IoSliceMut::new(into)];
    let got = loop {
        match recvmsg(stream, &mut slices, &mut beside, RecvFlags::CMSG_CLOEXEC) {
            Err(rustix::io::Errno::INTR) => {}
            got => break got?,
        }
    };
    let mut files = Vec::new();
    for message in beside.drain() {
        if let RecvAncillaryMessage::ScmRights(rights) = message {
            files.extend(rights.map(File::new));
        }
    }
    // Some were closed by the kernel, as this program has too many open: the messages would get others' files.
    if got.flags.contains(ReturnFlags::CTRUNC) {
        return Err(Error::from(ErrorKind::InvalidData));
    }
    into.truncate(got.bytes);
    Ok(files)
}

fn line(mut stream: &UnixStream) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    // Nothing else comes before we begin, so reading byte by byte takes no other message's.
    while !line.ends_with(b"\r\n") && line.len() < LINE_MAX {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        line.extend(byte);
    }
    Ok(line)
}

/// Says who we are, which the bus asks the kernel to confirm. Whether files may be sent.
pub(crate) fn greet(mut stream: &UnixStream) -> Result<bool> {
    let user = rustix::process::getuid().as_raw().to_string();
    // In hexadecimal, where a digit is 3 and itself.
    let user: String = user.chars().flat_map(|digit| ['3', digit]).collect();
    stream.write_all(format!("\0AUTH EXTERNAL {user}\r\n").as_bytes())?;
    if !line(stream)?.starts_with(b"OK ") {
        return Err(Error::new(ErrorKind::PermissionDenied, "it refused us"));
    }
    stream.write_all(b"NEGOTIATE_UNIX_FD\r\n")?;
    let takes_files = line(stream)?.starts_with(b"AGREE_UNIX_FD");
    stream.write_all(b"BEGIN\r\n")?;
    Ok(takes_files)
}
