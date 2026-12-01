use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

use crate::harness::config::{xdg_cache_dir, xdg_config_dir, xdg_data_dir, xdg_state_dir};
use crate::harness::types::wire::WireHealth;

const MAX_LOG_LINES: usize = 500;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
const POLL_INTERVAL: Duration = Duration::from_millis(120);

#[derive(Clone, Debug)]
pub struct SpawnOptions {
    pub binary_override: Option<PathBuf>,
    pub workspace: PathBuf,
    pub config_root: PathBuf,
}

#[derive(Debug)]
pub struct HarnessProcess {
    base_url: String,
    version: String,
    child: Option<Child>,
    logs: Arc<Mutex<VecDeque<String>>>,
    log_tasks: Vec<JoinHandle<()>>,
    #[cfg(windows)]
    job: Option<WindowsJob>,
}

/// Resolves the `opencode` binary path and verifies its `--version`.
pub fn detect_binary(override_path: Option<&Path>) -> Result<(PathBuf, String), String> {
    let bin = match override_path {
        Some(path) => {
            if !path.is_file() {
                return Err(format!(
                    "Configured opencode_path does not exist: {}",
                    path.display()
                ));
            }
            path.to_path_buf()
        }
        None => find_in_path().ok_or_else(|| {
            "OpenCode CLI (`opencode`) was not found on PATH. Install OpenCode or set `opencode_path` in config.json (Chat mode works without it).".to_string()
        })?,
    };

    let output = std::process::Command::new(&bin)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("Could not execute {}: {err}", bin.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!(
            "{} --version failed ({}): {}",
            bin.display(),
            output.status,
            stderr
        ));
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let version = raw.lines().next().unwrap_or("").trim().to_string();
    if version.is_empty() {
        return Err(format!(
            "{} --version returned empty output.",
            bin.display()
        ));
    }
    Ok((bin, version))
}

fn find_in_path() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let candidates: &[&str] = if cfg!(windows) {
        &["opencode.exe", "opencode.cmd", "opencode.bat", "opencode"]
    } else {
        &["opencode"]
    };
    for dir in std::env::split_paths(&path_var) {
        for name in candidates {
            let full = dir.join(name);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn allocate_free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|err| format!("Could not allocate local port for opencode serve: {err}"))?;
    let port = listener
        .local_addr()
        .map_err(|err| format!("Could not read allocated port: {err}"))?
        .port();
    drop(listener);
    Ok(port)
}

fn push_log(logs: &Arc<Mutex<VecDeque<String>>>, line: String) {
    let mut guard = logs.lock().unwrap_or_else(|poison| poison.into_inner());
    if guard.len() >= MAX_LOG_LINES {
        guard.pop_front();
    }
    guard.push_back(line);
}

fn spawn_pipe_reader<R: AsyncRead + Unpin + Send + 'static>(
    reader: R,
    logs: Arc<Mutex<VecDeque<String>>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if !line.trim().is_empty() {
                push_log(&logs, line);
            }
        }
    })
}

impl HarnessProcess {
    pub async fn spawn(options: SpawnOptions) -> Result<Self, String> {
        let (bin, version) = detect_binary(options.binary_override.as_deref())?;
        let port = allocate_free_port()?;
        let base_url = format!("http://127.0.0.1:{port}");

        let mut cmd = Command::new(&bin);
        cmd.args([
            "serve",
            "--hostname",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--pure",
            "--print-logs",
            "--log-level",
            "WARN",
        ])
        .current_dir(&options.workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("XDG_CONFIG_HOME", xdg_config_dir(&options.config_root))
        .env("XDG_DATA_HOME", xdg_data_dir(&options.config_root))
        .env("XDG_CACHE_HOME", xdg_cache_dir(&options.config_root))
        .env("XDG_STATE_HOME", xdg_state_dir(&options.config_root))
        .env("OPENCODE_DISABLE_AUTOUPDATE", "true");

        let mut child = cmd
            .spawn()
            .map_err(|err| format!("Failed to start {}: {err}", bin.display()))?;

        let logs = Arc::new(Mutex::new(VecDeque::new()));
        let mut log_tasks = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            log_tasks.push(spawn_pipe_reader(stdout, Arc::clone(&logs)));
        }
        if let Some(stderr) = child.stderr.take() {
            log_tasks.push(spawn_pipe_reader(stderr, Arc::clone(&logs)));
        }

        #[cfg(windows)]
        let job = match WindowsJob::attach(&child) {
            Ok(job) => Some(job),
            Err(err) => {
                push_log(&logs, format!("warning: Win32 job attach failed: {err}"));
                None
            }
        };

        let mut proc = Self {
            base_url: base_url.clone(),
            version,
            child: Some(child),
            logs,
            log_tasks,
            #[cfg(windows)]
            job,
        };

        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|err| format!("Could not create healthcheck client: {err}"))?;

        let health_url = format!("{base_url}/global/health");
        let start = Instant::now();
        while start.elapsed() < STARTUP_TIMEOUT {
            if let Some(child) = proc.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    let tail = proc.logs().join("\n");
                    return Err(format!(
                        "opencode serve exited early ({status}). Logs:\n{tail}"
                    ));
                }
            }
            if let Ok(resp) = client.get(&health_url).send().await {
                if resp.status().is_success() {
                    if let Ok(health) = resp.json::<WireHealth>().await {
                        if health.healthy {
                            proc.version = health.version;
                            return Ok(proc);
                        }
                    }
                }
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }

        let tail = proc.logs().join("\n");
        proc.stop();
        Err(format!(
            "Timed out waiting for opencode serve healthcheck at {health_url}. Logs:\n{tail}"
        ))
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub fn stop(&mut self) {
        for task in self.log_tasks.drain(..) {
            task.abort();
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
            let _ = child.try_wait();
        }
        #[cfg(windows)]
        {
            self.job.take();
        }
    }
}

impl Drop for HarnessProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
#[derive(Debug)]
struct WindowsJob {
    handle: *mut std::ffi::c_void,
}

#[cfg(windows)]
unsafe impl Send for WindowsJob {}

#[cfg(windows)]
unsafe impl Sync for WindowsJob {}

#[cfg(windows)]
impl WindowsJob {
    fn attach(child: &Child) -> Result<Self, String> {
        use std::ffi::c_void;

        const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
        const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

        #[repr(C)]
        #[derive(Default)]
        struct IoCounters {
            read_operation_count: u64,
            write_operation_count: u64,
            other_operation_count: u64,
            read_transfer_count: u64,
            write_transfer_count: u64,
            other_transfer_count: u64,
        }

        #[repr(C)]
        #[derive(Default)]
        struct JobObjectBasicLimitInformation {
            per_process_user_time_limit: i64,
            per_job_user_time_limit: i64,
            limit_flags: u32,
            minimum_working_set_size: usize,
            maximum_working_set_size: usize,
            active_process_limit: u32,
            affinity: usize,
            priority_class: u32,
            scheduling_class: u32,
        }

        #[repr(C)]
        #[derive(Default)]
        struct JobObjectExtendedLimitInformation {
            basic_limit_information: JobObjectBasicLimitInformation,
            io_info: IoCounters,
            process_memory_limit: usize,
            job_memory_limit: usize,
            peak_process_memory_used: usize,
            peak_job_memory_used: usize,
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn CreateJobObjectW(
                security_attributes: *const c_void,
                name: *const u16,
            ) -> *mut c_void;
            fn SetInformationJobObject(
                job: *mut c_void,
                info_class: i32,
                info: *const c_void,
                info_len: u32,
            ) -> i32;
            fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
            fn CloseHandle(object: *mut c_void) -> i32;
        }

        let Some(raw_proc) = child.raw_handle() else {
            return Err("child process handle unavailable".to_string());
        };
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err("CreateJobObjectW failed".to_string());
            }
            let mut info = JobObjectExtendedLimitInformation::default();
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set_ok = SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&raw const info).cast(),
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            );
            if set_ok == 0 {
                CloseHandle(job);
                return Err("SetInformationJobObject failed".to_string());
            }
            if AssignProcessToJobObject(job, raw_proc) == 0 {
                CloseHandle(job);
                return Err("AssignProcessToJobObject failed".to_string());
            }
            Ok(Self { handle: job })
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsJob {
    fn drop(&mut self) {
        #[link(name = "kernel32")]
        extern "system" {
            fn CloseHandle(object: *mut std::ffi::c_void) -> i32;
        }
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_binary_reports_missing_override_path() {
        let missing = PathBuf::from("nonexistent-opencode-binary-12345");
        let err = detect_binary(Some(&missing)).unwrap_err();
        assert!(err.contains("does not exist"));
    }

    #[tokio::test]
    async fn drop_kills_dummy_child_process() {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "ping", "-n", "30", "127.0.0.1"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let child = cmd.spawn().expect("spawn dummy sleep");
        let pid = child.id().expect("child pid");
        #[cfg(windows)]
        let job = WindowsJob::attach(&child).ok();

        let proc = HarnessProcess {
            base_url: "http://127.0.0.1:0".to_string(),
            version: "test".to_string(),
            child: Some(child),
            logs: Arc::new(Mutex::new(VecDeque::new())),
            log_tasks: Vec::new(),
            #[cfg(windows)]
            job,
        };
        drop(proc);

        tokio::time::sleep(Duration::from_millis(150)).await;
        // Verify process is no longer alive.
        #[cfg(windows)]
        {
            let out = std::process::Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
                .output()
                .expect("tasklist");
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                !text.contains(&format!(",\"{pid}\",")),
                "dummy process {pid} survived drop: {text}"
            );
        }
        #[cfg(not(windows))]
        {
            let status = std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .expect("kill -0");
            assert!(!status.success(), "dummy process {pid} survived drop");
        }
    }
}
