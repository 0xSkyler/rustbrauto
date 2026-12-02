use crate::{
    scripting::{ScriptError, plan_in_process},
    workflow::Step,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source: String,
    variables: BTreeMap<String, serde_json::Value>,
}
impl Drop for Request {
    fn drop(&mut self) {
        self.source.zeroize();
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    steps: Option<Vec<Step>>,
    error: Option<Fault>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fault {
    code: String,
    line: Option<usize>,
    column: Option<usize>,
}
fn failure(code: &'static str) -> ScriptError {
    ScriptError::new(code)
}

pub fn worker_main() -> anyhow::Result<()> {
    let mut input = Zeroizing::new(Vec::new());
    std::io::stdin().take(2_097_153).read_to_end(&mut input)?;
    anyhow::ensure!(
        input.len() <= 2_097_152,
        "Script worker input exceeded its limit"
    );
    let request: Request = serde_json::from_slice(&input)?;
    let result = plan_in_process(
        &request.source,
        &request.variables,
        Arc::new(AtomicBool::new(false)),
    );
    let reply = match result {
        Ok(steps) => Reply {
            steps: Some(steps),
            error: None,
        },
        Err(error) => Reply {
            steps: None,
            error: Some(Fault {
                code: error.code.into(),
                line: error.line,
                column: error.column,
            }),
        },
    };
    let output = Zeroizing::new(serde_json::to_vec(&reply)?);
    anyhow::ensure!(
        output.len() <= 1_048_576,
        "Script worker output exceeded its limit"
    );
    std::io::stdout().write_all(&output)?;
    std::io::stdout().flush()?;
    Ok(())
}

#[cfg(windows)]
struct Job(windows::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Job {
    fn for_child(child: &std::process::Child) -> Result<Self, ScriptError> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, System::JobObjects::*};
        let handle = unsafe { CreateJobObjectW(None, None) }
            .map_err(|_| failure("script_sandbox_unavailable"))?;
        let job = Self(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.ProcessMemoryLimit = 128 * 1024 * 1024;
        // Input is withheld until the worker is assigned to its memory-limited job.
        unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                std::mem::size_of_val(&limits) as u32,
            )
            .map_err(|_| failure("script_sandbox_unavailable"))?;
            AssignProcessToJobObject(handle, HANDLE(child.as_raw_handle()))
                .map_err(|_| failure("script_sandbox_unavailable"))?;
        }
        Ok(job)
    }
}
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

pub fn plan(
    source: &str,
    variables: &BTreeMap<String, serde_json::Value>,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<Step>, ScriptError> {
    if source.len() > 32_768
        || variables.len() > 64
        || serde_json::to_vec(variables).map_or(true, |v| v.len() > 1_048_576)
    {
        return Err(failure("script_input_limit"));
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(failure("script_cancelled"));
    }
    let request = Request {
        source: source.into(),
        variables: variables.clone(),
    };
    let input = Zeroizing::new(
        serde_json::to_vec(&request).map_err(|_| failure("invalid_script_variables"))?,
    );
    let mut command =
        Command::new(std::env::current_exe().map_err(|_| failure("script_worker_unavailable"))?);
    command
        .arg("--script-worker")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir(std::env::temp_dir());
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    }
    let mut child = command
        .spawn()
        .map_err(|_| failure("script_worker_unavailable"))?;
    #[cfg(windows)]
    let _job = match Job::for_child(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    let mut output = child
        .stdout
        .take()
        .ok_or_else(|| failure("script_worker_unavailable"))?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Zeroizing::new(Vec::new());
        output
            .by_ref()
            .take(1_048_577)
            .read_to_end(&mut bytes)
            .map_err(|_| ())?;
        Ok::<_, ()>(bytes)
    });
    let input_pipe = child
        .stdin
        .take()
        .ok_or_else(|| failure("script_worker_unavailable"))?;
    let started = Instant::now();
    let writer = std::thread::spawn(move || {
        let mut pipe = input_pipe;
        pipe.write_all(&input).map_err(|_| ())
    });
    let status = loop {
        if cancel.load(Ordering::SeqCst) || started.elapsed() > Duration::from_secs(2) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = writer.join();
            let _ = reader.join();
            return Err(failure(if cancel.load(Ordering::SeqCst) {
                "script_cancelled"
            } else {
                "script_timeout"
            }));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = writer.join();
                let _ = reader.join();
                return Err(failure("script_worker_failed"));
            }
        }
    };
    writer
        .join()
        .map_err(|_| failure("script_worker_failed"))?
        .map_err(|_| failure("script_worker_failed"))?;
    let output = reader
        .join()
        .map_err(|_| failure("script_worker_failed"))?
        .map_err(|_| failure("script_worker_failed"))?;
    if !status.success() || output.len() > 1_048_576 {
        return Err(failure("script_resource_limit"));
    }
    let reply: Reply =
        serde_json::from_slice(&output).map_err(|_| failure("invalid_script_plan"))?;
    match (reply.steps, reply.error) {
        (Some(steps), None) => Ok(steps),
        (None, Some(error)) => {
            let code = match error.code.as_str() {
                "nested_script_denied" => "nested_script_denied",
                "invalid_script_plan" => "invalid_script_plan",
                "script_input_limit" => "script_input_limit",
                "invalid_script_variables" => "invalid_script_variables",
                _ => "script_rejected",
            };
            Err(ScriptError {
                code,
                line: error.line.filter(|n| *n <= 32_769),
                column: error.column.filter(|n| *n <= 32_769),
            })
        }
        _ => Err(failure("script_rejected")),
    }
}
