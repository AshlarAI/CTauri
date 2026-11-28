// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! System sleep prevention (keep-awake) for macOS and Windows.
//!
//! Prevents the operating system from entering idle sleep while active, and
//! automatically releases the power assertion on disable, app exit, or drop.

pub(crate) mod plugin;

use std::{
  fmt,
  sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
  },
};

use crate::{Manager, Runtime};

/// Manages a system keep-awake assertion that prevents idle sleep.
///
/// State transitions via [`KeepAwake::set`] are thread-safe and idempotent.
/// Dropping the instance automatically releases any held OS assertion.
pub struct KeepAwake {
  active: AtomicBool,
  inner: Mutex<KeepAwakeState>,
}

struct KeepAwakeState {
  active: bool,
  backend: platform::Backend,
}

impl fmt::Debug for KeepAwake {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("KeepAwake")
      .field("active", &self.active())
      .finish_non_exhaustive()
  }
}

impl Default for KeepAwake {
  fn default() -> Self {
    Self::new()
  }
}

impl KeepAwake {
  /// Creates a new inactive [`KeepAwake`] controller.
  pub fn new() -> Self {
    Self {
      active: AtomicBool::new(false),
      inner: Mutex::new(KeepAwakeState {
        active: false,
        backend: platform::Backend::new(),
      }),
    }
  }

  /// Enables or disables the system keep-awake assertion.
  ///
  /// Calling this method with the current state is an idempotent no-op.
  pub fn set(&self, active: bool) -> crate::Result<()> {
    let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
    if state.active == active {
      return Ok(());
    }

    if active {
      state.backend.acquire()?;
    } else {
      state.backend.release()?;
    }

    state.active = active;
    self.active.store(active, Ordering::Release);
    Ok(())
  }

  /// Returns whether the keep-awake assertion is currently active.
  pub fn active(&self) -> bool {
    self.active.load(Ordering::Acquire)
  }
}

impl Drop for KeepAwake {
  fn drop(&mut self) {
    let state = self.inner.get_mut().unwrap_or_else(|e| e.into_inner());
    if state.active {
      let _ = state.backend.release();
      state.active = false;
      self.active.store(false, Ordering::Release);
    }
    state.backend.shutdown();
  }
}

/// Extension trait adding [`KeepAwakeExt::keep_awake`] to Tauri managers.
pub trait KeepAwakeExt<R: Runtime> {
  /// Returns the application's [`KeepAwake`] controller.
  fn keep_awake(&self) -> &KeepAwake;
}

impl<R: Runtime, T: Manager<R>> KeepAwakeExt<R> for T {
  fn keep_awake(&self) -> &KeepAwake {
    self.state::<KeepAwake>().inner()
  }
}

#[cfg(target_os = "macos")]
mod platform {
  use std::process::{Child, Command, Stdio};

  pub(super) struct Backend {
    child: Option<Child>,
  }

  impl Backend {
    pub(super) fn new() -> Self {
      Self { child: None }
    }

    pub(super) fn acquire(&mut self) -> crate::Result<()> {
      // `-w <pid>` ties caffeinate's lifetime to this process so the assertion
      // is released automatically even if the parent process crashes.
      let child = Command::new("/usr/bin/caffeinate")
        .arg("-i")
        .arg("-w")
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
      self.child = Some(child);
      Ok(())
    }

    pub(super) fn release(&mut self) -> crate::Result<()> {
      if let Some(mut child) = self.child.take() {
        match child.kill() {
          Ok(()) => {}
          Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => {
            // Child already exited before `kill` was called.
          }
          Err(err) => {
            let _ = child.wait();
            return Err(err.into());
          }
        }
        child.wait()?;
      }
      Ok(())
    }

    pub(super) fn shutdown(&mut self) {}

    #[cfg(test)]
    pub(super) fn child_pid(&self) -> Option<u32> {
      self.child.as_ref().map(Child::id)
    }
  }
}

#[cfg(windows)]
mod platform {
  use std::{
    sync::mpsc,
    thread::{self, JoinHandle},
  };

  use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_SYSTEM_REQUIRED, EXECUTION_STATE, SetThreadExecutionState,
  };

  enum Command {
    Acquire(mpsc::SyncSender<crate::Result<()>>),
    Release(mpsc::SyncSender<crate::Result<()>>),
    Shutdown(mpsc::SyncSender<()>),
  }

  struct Worker {
    tx: mpsc::Sender<Command>,
    handle: JoinHandle<()>,
  }

  pub(super) struct Backend {
    worker: Option<Worker>,
  }

  impl Backend {
    pub(super) fn new() -> Self {
      Self { worker: None }
    }

    fn ensure_worker(&mut self) -> crate::Result<&Worker> {
      if self.worker.is_none() {
        let (tx, rx) = mpsc::channel::<Command>();
        let handle = thread::Builder::new()
          .name("tauri-keep-awake".to_string())
          .spawn(move || worker_loop(rx))?;
        self.worker = Some(Worker { tx, handle });
      }
      Ok(self.worker.as_ref().expect("worker initialized above"))
    }

    pub(super) fn acquire(&mut self) -> crate::Result<()> {
      let worker = self.ensure_worker()?;
      let (reply_tx, reply_rx) = mpsc::sync_channel(1);
      worker
        .tx
        .send(Command::Acquire(reply_tx))
        .map_err(|_| crate::Error::FailedToReceiveMessage)?;
      reply_rx
        .recv()
        .map_err(|_| crate::Error::FailedToReceiveMessage)?
    }

    pub(super) fn release(&mut self) -> crate::Result<()> {
      let Some(worker) = self.worker.as_ref() else {
        return Ok(());
      };
      let (reply_tx, reply_rx) = mpsc::sync_channel(1);
      worker
        .tx
        .send(Command::Release(reply_tx))
        .map_err(|_| crate::Error::FailedToReceiveMessage)?;
      reply_rx
        .recv()
        .map_err(|_| crate::Error::FailedToReceiveMessage)?
    }

    pub(super) fn shutdown(&mut self) {
      if let Some(worker) = self.worker.take() {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if worker.tx.send(Command::Shutdown(reply_tx)).is_ok() {
          let _ = reply_rx.recv();
        }
        let _ = worker.handle.join();
      }
    }
  }

  // `SetThreadExecutionState` is scoped to the calling OS thread, so all
  // acquire/release/shutdown calls must execute on this dedicated thread.
  fn worker_loop(rx: mpsc::Receiver<Command>) {
    let mut held = false;

    while let Ok(cmd) = rx.recv() {
      match cmd {
        Command::Acquire(reply) => {
          let res = set_execution_state(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
          if res.is_ok() {
            held = true;
          }
          let _ = reply.send(res);
        }
        Command::Release(reply) => {
          let res = set_execution_state(ES_CONTINUOUS);
          if res.is_ok() {
            held = false;
          }
          let _ = reply.send(res);
        }
        Command::Shutdown(reply) => {
          if held {
            let _ = set_execution_state(ES_CONTINUOUS);
          }
          let _ = reply.send(());
          return;
        }
      }
    }

    if held {
      let _ = set_execution_state(ES_CONTINUOUS);
    }
  }

  fn set_execution_state(flags: EXECUTION_STATE) -> crate::Result<()> {
    // SAFETY: `SetThreadExecutionState` takes a plain bitmask and updates only
    // the calling thread's execution state flags.
    let prev = unsafe { SetThreadExecutionState(flags) };
    if prev.0 == 0 {
      return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
  }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
  pub(super) struct Backend;

  impl Backend {
    pub(super) fn new() -> Self {
      Self
    }

    pub(super) fn acquire(&mut self) -> crate::Result<()> {
      Ok(())
    }

    pub(super) fn release(&mut self) -> crate::Result<()> {
      Ok(())
    }

    pub(super) fn shutdown(&mut self) {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn idempotent_state_transitions() {
    let keep_awake = KeepAwake::new();
    assert!(!keep_awake.active());

    // false -> false
    keep_awake.set(false).unwrap();
    assert!(!keep_awake.active());

    // false -> true
    keep_awake.set(true).unwrap();
    assert!(keep_awake.active());

    // true -> true
    keep_awake.set(true).unwrap();
    assert!(keep_awake.active());

    // true -> false
    keep_awake.set(false).unwrap();
    assert!(!keep_awake.active());

    // false -> false
    keep_awake.set(false).unwrap();
    assert!(!keep_awake.active());
  }

  #[test]
  fn drop_releases_cleanly() {
    let keep_awake = KeepAwake::new();
    keep_awake.set(true).unwrap();
    assert!(keep_awake.active());
    drop(keep_awake);
  }

  #[cfg(target_os = "macos")]
  fn is_process_alive(pid: u32) -> bool {
    std::process::Command::new("/bin/kill")
      .arg("-0")
      .arg(pid.to_string())
      .stdout(std::process::Stdio::null())
      .stderr(std::process::Stdio::null())
      .status()
      .is_ok_and(|status| status.success())
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn macos_acquire_release_and_drop() {
    let keep_awake = KeepAwake::new();
    keep_awake.set(true).unwrap();
    let pid = {
      let state = keep_awake.inner.lock().unwrap();
      state
        .backend
        .child_pid()
        .expect("caffeinate child should exist")
    };
    assert!(is_process_alive(pid));

    // Idempotent enable must not spawn a second child process.
    keep_awake.set(true).unwrap();
    let pid_after_second_set = {
      let state = keep_awake.inner.lock().unwrap();
      state.backend.child_pid()
    };
    assert_eq!(pid_after_second_set, Some(pid));

    // Release must terminate and reap the caffeinate child process.
    keep_awake.set(false).unwrap();
    assert!(!keep_awake.active());
    assert!(!is_process_alive(pid));

    // Re-acquiring and dropping must also terminate and reap the child process.
    keep_awake.set(true).unwrap();
    let second_pid = {
      let state = keep_awake.inner.lock().unwrap();
      state
        .backend
        .child_pid()
        .expect("caffeinate child should exist")
    };
    assert!(is_process_alive(second_pid));

    drop(keep_awake);
    assert!(!is_process_alive(second_pid));
  }
}
