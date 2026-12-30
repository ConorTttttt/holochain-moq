//! The application's side: starting the helper and sending it admin requests.

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use holochain_conductor_api::{AdminRequest, AdminResponse};
use holochain_serialized_bytes::{decode, encode, SerializedBytesError};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::task::JoinHandle;

use crate::{platform, read_frame, write_frame, Reader, Started, Writer};

#[derive(Debug, thiserror::Error)]
pub enum ConductorError {
    #[error("could not start the Holochain helper program {}: {source}", program.display())]
    Spawn { program: PathBuf, source: io::Error },
    #[error("could not read the passphrase: {0}")]
    Passphrase(#[source] io::Error),
    /// For example a wrong passphrase, or data that another program is using.
    #[error("Holochain did not start: {0}")]
    NotStarted(String),
    #[error("the Holochain helper program has stopped")]
    Stopped,
    #[error("the channel to the Holochain helper program failed: {0}")]
    Channel(#[from] io::Error),
    #[error("unreadable message on the channel to Holochain: {0}")]
    Encoding(#[from] SerializedBytesError),
}

type Answer = Result<AdminResponse, ConductorError>;

#[derive(Debug)]
enum Job {
    Request(Vec<u8>, oneshot::Sender<Answer>),
    Stop,
}

/// A running helper. Dropping this closes the channel, and the helper then shuts Holochain down.
#[derive(Debug)]
pub struct ConductorProcess {
    jobs: mpsc::Sender<Job>,
    /// `None` once [`Self::stop`] waits for it.
    worker: Mutex<Option<JoinHandle<io::Result<ExitStatus>>>>,
    pid: Option<u32>,
}

impl ConductorProcess {
    /// Start `program` on the Holochain data that `config` (a `conductor-config.yaml`) describes,
    /// and wait until Holochain runs. The helper cancels every old credential of the apps in
    /// `app_ids`. If this future is dropped, the helper stops.
    pub async fn start(
        program: &Path,
        config: &Path,
        app_ids: &[String],
        passphrase: &[u8],
    ) -> Result<Self, ConductorError> {
        let mut command = std::process::Command::new(program);
        command.arg("--config").arg(config);
        for app_id in app_ids {
            command.arg("--app-id").arg(app_id);
        }
        let (mut child, mut reader, mut writer) =
            platform::spawn(command).map_err(|source| ConductorError::Spawn {
                program: program.to_path_buf(),
                source,
            })?;
        let pid = child.id();

        write_frame(&mut writer, passphrase).await?;
        let started = read_frame(&mut reader)
            .await?
            .ok_or(ConductorError::Stopped)?;
        if let Err(reason) = decode::<_, Started>(&started)? {
            drop((reader, writer));
            // Until it has exited, it may still hold the data that a next attempt needs.
            child.wait().await?;
            return Err(ConductorError::NotStarted(reason));
        }

        let (jobs, queue) = mpsc::channel(16);
        let worker = tokio::spawn(work(child, reader, writer, queue));
        Ok(Self {
            jobs,
            worker: Mutex::new(Some(worker)),
            pid,
        })
    }

    /// Ask for the passphrase, then [`start`](Self::start) the helper that is installed next to the
    /// running program. The passphrase is typed without being shown, or is the first line of
    /// standard input when that is not a terminal. It is not stored.
    pub async fn start_for_application(
        config: &Path,
        app_ids: &[String],
    ) -> Result<Self, ConductorError> {
        let name = format!("holochain-moq-conductor{}", std::env::consts::EXE_SUFFIX);
        let program = std::env::current_exe()
            .map_err(|source| ConductorError::Spawn {
                program: PathBuf::from(&name),
                source,
            })?
            .with_file_name(name);
        let passphrase = tokio::task::spawn_blocking(read_passphrase)
            .await
            .unwrap_or_else(|e| Err(io::Error::other(e)))
            .map_err(ConductorError::Passphrase)?;
        Self::start(&program, config, app_ids, passphrase.as_bytes()).await
    }

    /// Send a request and wait for its answer. The helper refuses requests that our applications do
    /// not need, with [`AdminResponse::Error`].
    pub async fn request(&self, request: &AdminRequest) -> Answer {
        let (answer, answered) = oneshot::channel();
        self.jobs
            .send(Job::Request(encode(request)?, answer))
            .await
            .map_err(|_| ConductorError::Stopped)?;
        answered.await.map_err(|_| ConductorError::Stopped)?
    }

    /// The helper's process id.
    pub fn id(&self) -> Option<u32> {
        self.pid
    }

    /// Close the channel and wait until Holochain has shut down and the helper has exited. Requests
    /// after this fail with [`ConductorError::Stopped`], and so does a second call.
    pub async fn stop(&self) -> io::Result<ExitStatus> {
        // Fails only if the worker has already ended.
        let _ = self.jobs.send(Job::Stop).await;
        let Some(worker) = self.worker.lock().await.take() else {
            return Err(io::Error::other(ConductorError::Stopped));
        };
        worker.await.map_err(io::Error::other)?
    }
}

/// Owns the channel, so that a caller that stops waiting cannot leave an answer behind for the next
/// request to read.
async fn work(
    mut child: Child,
    mut reader: Reader,
    mut writer: Writer,
    mut queue: mpsc::Receiver<Job>,
) -> io::Result<ExitStatus> {
    while let Some(Job::Request(request, answer)) = queue.recv().await {
        let result = exchange(&mut reader, &mut writer, &request).await;
        // A bad answer from a working channel concerns only this request.
        let broken = matches!(
            result,
            Err(ConductorError::Channel(_) | ConductorError::Stopped)
        );
        // The caller may have stopped waiting.
        let _ = answer.send(result);
        if broken {
            tracing::warn!("the channel to the Holochain helper program has closed");
            break;
        }
    }
    drop((reader, writer, queue));
    child.wait().await
}

fn read_passphrase() -> io::Result<String> {
    if io::stdin().is_terminal() {
        return rpassword::prompt_password("Holochain passphrase: ");
    }
    eprintln!("reading the Holochain passphrase from standard input");
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let passphrase = line.trim_end_matches(['\r', '\n']);
    Ok(passphrase.to_string())
}

async fn exchange(reader: &mut Reader, writer: &mut Writer, request: &[u8]) -> Answer {
    write_frame(writer, request).await?;
    let answer = read_frame(reader).await?.ok_or(ConductorError::Stopped)?;
    Ok(decode(&answer)?)
}
