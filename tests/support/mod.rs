#![allow(dead_code)]

//! Shared test helpers: a scripted in-memory `AdbRunner`.

use android_maintenance::adb::{AdbError, AdbRunner, CommandOutput};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Handler = dyn Fn(&[String]) -> Result<CommandOutput, AdbError> + Send + Sync;

struct GateState {
    entered: bool,
    released: bool,
}

struct Gate {
    state: Mutex<GateState>,
    cv: Condvar,
}

/// Controls a blocking response installed with [`FakeAdb::block_next`].
pub struct BlockHandle {
    gate: Arc<Gate>,
}

impl BlockHandle {
    /// Wait until the blocked `run` call has been entered.
    pub fn wait_until_called(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.gate.state.lock().unwrap();
        while !state.entered {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, result) = self.gate.cv.wait_timeout(state, deadline - now).unwrap();
            state = guard;
            if result.timed_out() && !state.entered {
                return false;
            }
        }
        true
    }

    /// Allow the blocked `run` call to proceed.
    pub fn release(&self) {
        let mut state = self.gate.state.lock().unwrap();
        state.released = true;
        self.gate.cv.notify_all();
    }
}

impl Drop for BlockHandle {
    fn drop(&mut self) {
        self.release();
    }
}

struct FakeState {
    calls: Vec<Vec<String>>,
    queued: VecDeque<Result<CommandOutput, AdbError>>,
    handler: Option<Arc<Handler>>,
    gates: VecDeque<Arc<Gate>>,
}

struct FakeInner {
    state: Mutex<FakeState>,
}

/// Thread-safe scripted `AdbRunner` for tests.
///
/// Queued responses are consumed first; when the queue is empty a configured
/// handler is called; otherwise the call succeeds with empty output.
pub struct FakeAdb {
    inner: Arc<FakeInner>,
}

impl FakeAdb {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(FakeInner {
                state: Mutex::new(FakeState {
                    calls: Vec::new(),
                    queued: VecDeque::new(),
                    handler: None,
                    gates: VecDeque::new(),
                }),
            }),
        }
    }

    pub fn with_responses(
        responses: impl IntoIterator<Item = Result<CommandOutput, AdbError>>,
    ) -> Self {
        let fake = Self::new();
        for response in responses {
            fake.enqueue(response);
        }
        fake
    }

    pub fn with_handler<F>(handler: F) -> Self
    where
        F: Fn(&[String]) -> Result<CommandOutput, AdbError> + Send + Sync + 'static,
    {
        let fake = Self::new();
        let handler: Arc<Handler> = Arc::new(handler);
        fake.inner.state.lock().unwrap().handler = Some(handler);
        fake
    }

    pub fn enqueue(&self, response: Result<CommandOutput, AdbError>) {
        self.inner.state.lock().unwrap().queued.push_back(response);
    }

    pub fn enqueue_ok(&self, stdout: impl Into<String>) {
        self.enqueue(Ok(CommandOutput::success(stdout)));
    }

    pub fn enqueue_output(
        &self,
        exit_code: i32,
        stdout: impl Into<String>,
        stderr: impl Into<String>,
    ) {
        self.enqueue(Ok(CommandOutput {
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }));
    }

    pub fn enqueue_failure(&self, exit_code: i32, stderr: impl Into<String>) {
        self.enqueue(Ok(CommandOutput::failure(exit_code, stderr)));
    }

    pub fn enqueue_error(&self, error: AdbError) {
        self.enqueue(Err(error));
    }

    /// Install a gate that blocks the next `run` call until its handle is released.
    pub fn block_next(&self) -> BlockHandle {
        let gate = Arc::new(Gate {
            state: Mutex::new(GateState {
                entered: false,
                released: false,
            }),
            cv: Condvar::new(),
        });
        self.inner
            .state
            .lock()
            .unwrap()
            .gates
            .push_back(Arc::clone(&gate));
        BlockHandle { gate }
    }

    /// Clone of the argv log in invocation order.
    pub fn recorded_calls(&self) -> Vec<Vec<String>> {
        self.inner.state.lock().unwrap().calls.clone()
    }

    pub fn clear_calls(&self) {
        self.inner.state.lock().unwrap().calls.clear();
    }
}

impl Default for FakeAdb {
    fn default() -> Self {
        Self::new()
    }
}

impl AdbRunner for FakeAdb {
    fn run(&self, argv: &[String], _timeout: Duration) -> Result<CommandOutput, AdbError> {
        let gate = {
            let mut state = self.inner.state.lock().unwrap();
            state.calls.push(argv.to_vec());
            state.gates.pop_front()
        };
        if let Some(gate) = gate {
            let mut gate_state = gate.state.lock().unwrap();
            gate_state.entered = true;
            gate.cv.notify_all();
            while !gate_state.released {
                gate_state = gate.cv.wait(gate_state).unwrap();
            }
        }

        let (queued, handler) = {
            let mut state = self.inner.state.lock().unwrap();
            (state.queued.pop_front(), state.handler.clone())
        };
        if let Some(response) = queued {
            return response;
        }
        if let Some(handler) = handler {
            return handler(argv);
        }
        Ok(CommandOutput::success(""))
    }
}
