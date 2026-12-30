//! How the two ends of the channel are made on each system.

use std::io;
use std::process::Stdio;
use tokio::process::{Child, Command};

use crate::{Reader, Writer};

/// Start `command` with one end of a new channel, and return the other end.
#[cfg(unix)]
pub(crate) fn spawn(mut command: std::process::Command) -> io::Result<(Child, Reader, Writer)> {
    use std::os::fd::OwnedFd;
    use std::os::unix::process::CommandExt;

    let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
    ours.set_nonblocking(true)?;
    command
        .stdin(Stdio::from(OwnedFd::from(theirs)))
        .stdout(Stdio::null())
        // Ctrl-C in a terminal reaches the whole group. The application needs the helper while it
        // cleans up, so the helper gets a group of its own and ends when the channel closes.
        .process_group(0);
    // `command` holds the helper's end and is dropped with this function. Otherwise we would not
    // notice that the helper has gone.
    let child = Command::from(command).spawn()?;
    let (reader, writer) = tokio::net::UnixStream::from_std(ours)?.into_split();
    Ok((child, Box::new(reader), Box::new(writer)))
}

/// Start `command` with one end of a new channel, and return the other end.
#[cfg(windows)]
pub(crate) fn spawn(mut command: std::process::Command) -> io::Result<(Child, Reader, Writer)> {
    use std::os::windows::process::CommandExt;

    // The new group does not receive the terminal's Ctrl-C; see the Unix version.
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NEW_PROCESS_GROUP);
    let mut child = Command::from(command).spawn()?;
    let reader = child.stdout.take().expect("stdout is piped");
    let writer = child.stdin.take().expect("stdin is piped");
    Ok((child, Box::new(reader), Box::new(writer)))
}

/// The helper's end of the channel. Call this once, before anything else reads standard input or
/// writes standard output.
#[cfg(unix)]
pub fn inherited() -> io::Result<(Reader, Writer)> {
    use std::os::fd::AsFd;

    let channel = std::io::stdin().as_fd().try_clone_to_owned()?;
    let channel = std::os::unix::net::UnixStream::from(channel);
    // Fails for a terminal, a file or a pipe.
    channel.peer_addr()?;
    channel.set_nonblocking(true)?;
    let (reader, writer) = tokio::net::UnixStream::from_std(channel)?.into_split();
    Ok((Box::new(reader), Box::new(writer)))
}

/// The helper's end of the channel. Call this once, before anything else reads standard input or
/// writes standard output.
#[cfg(windows)]
pub fn inherited() -> io::Result<(Reader, Writer)> {
    use std::io::IsTerminal;
    use std::os::windows::io::AsHandle;
    use windows_sys::Win32::System::Console::{
        GetStdHandle, SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };

    if std::io::stdin().is_terminal() || std::io::stdout().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "standard input and output are a terminal",
        ));
    }
    let output = std::io::stdout().as_handle().try_clone_to_owned()?;
    // From now on `println!` in any library writes to standard error, not into the channel.
    // SAFETY: plain calls with constant arguments; the handle stays valid until the process exits.
    if unsafe { SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE)) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let writer = tokio::fs::File::from_std(std::fs::File::from(output));
    Ok((Box::new(tokio::io::stdin()), Box::new(writer)))
}
