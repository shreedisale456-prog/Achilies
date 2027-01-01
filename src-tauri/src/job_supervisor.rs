use std::ffi::OsStr;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::process::Stdio;
use tokio::process::{Child, Command};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_ALL_ACCESS};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct JobSupervisor {
    job_handle: OwnedHandle,
    pub root_pid: u32,
}

unsafe impl Send for JobSupervisor {}
unsafe impl Sync for JobSupervisor {}

impl JobSupervisor {
    fn create_kill_on_close_job() -> Result<OwnedHandle, String> {
        let job_raw: HANDLE = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job_raw.is_null() {
            return Err("Failed to create Win32 Job Object".to_string());
        }
        let job_handle = unsafe { OwnedHandle::from_raw_handle(job_raw as _) };

        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        let ok = unsafe {
            SetInformationJobObject(
                job_raw,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err("Failed to set JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE".to_string());
        }
        Ok(job_handle)
    }

    pub fn spawn_tui_gateway(
        python_exe: &Path,
        hermes_agent_dir: &Path,
        hermes_home: &Path,
    ) -> Result<(Self, Child), String> {
        let job_handle = Self::create_kill_on_close_job()?;
        let job_raw = job_handle.as_raw_handle() as HANDLE;

        let mut cmd = Command::new(python_exe);
        cmd.arg("-u")
            .arg("-m")
            .arg("tui_gateway.entry")
            .current_dir(hermes_agent_dir)
            .env("HERMES_HOME", hermes_home)
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn tui_gateway: {e}"))?;

        let root_pid = child.id().unwrap_or(0);
        if let Some(raw_proc) = child.raw_handle() {
            let assigned = unsafe { AssignProcessToJobObject(job_raw, raw_proc as HANDLE) };
            if assigned == 0 {
                return Err("Failed to assign tui_gateway process to Win32 Job Object".to_string());
            }
        }

        Ok((
            Self {
                job_handle,
                root_pid,
            },
            child,
        ))
    }

    pub fn assign_pid_to_new_job(pid: u32) -> Result<Self, String> {
        let job_handle = Self::create_kill_on_close_job()?;
        let job_raw = job_handle.as_raw_handle() as HANDLE;
        let proc_raw = unsafe { OpenProcess(PROCESS_ALL_ACCESS, 0, pid) };
        if proc_raw.is_null() {
            return Err(format!("Failed to open process PID {pid} for Job assignment"));
        }
        let assigned = unsafe { AssignProcessToJobObject(job_raw, proc_raw) };
        unsafe {
            CloseHandle(proc_raw);
        }
        if assigned == 0 {
            return Err(format!("Failed to assign PID {pid} to Win32 Job Object"));
        }
        Ok(Self {
            job_handle,
            root_pid: pid,
        })
    }

    pub fn list_job_pids(&self) -> Vec<u32> {
        const MAX_PIDS: usize = 64;
        let mut buf = vec![0usize; 2 + MAX_PIDS];
        let raw = self.job_handle.as_raw_handle() as HANDLE;
        let mut ret_len: u32 = 0;
        let ok = unsafe {
            QueryInformationJobObject(
                raw,
                JobObjectBasicProcessIdList,
                buf.as_mut_ptr() as *mut _,
                (buf.len() * std::mem::size_of::<usize>()) as u32,
                &mut ret_len,
            )
        };
        if ok == 0 {
            return if self.root_pid > 0 {
                vec![self.root_pid]
            } else {
                vec![]
            };
        }
        let info = unsafe { &*(buf.as_ptr() as *const JOBOBJECT_BASIC_PROCESS_ID_LIST) };
        let count = (info.NumberOfProcessIdsInList as usize).min(MAX_PIDS);
        let pids_ptr = info.ProcessIdList.as_ptr();
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let pid = unsafe { *pids_ptr.add(i) } as u32;
            if pid > 0 {
                out.push(pid);
            }
        }
        out
    }

    pub fn close_job(self) {
        drop(self);
    }
}

pub async fn run_command_in_job<S: AsRef<OsStr>>(
    exe: &Path,
    args: &[S],
    envs: &[(&str, &OsStr)],
    timeout_secs: u64,
) -> Result<(bool, String), String> {
    let job_handle = JobSupervisor::create_kill_on_close_job()?;
    let job_raw = job_handle.as_raw_handle() as HANDLE;

    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    for (k, v) in envs {
        cmd.env(k, v);
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn short-lived CLI: {e}"))?;
    let pid = child.id().unwrap_or(0);
    if let Some(raw_proc) = child.raw_handle() {
        let assigned = unsafe { AssignProcessToJobObject(job_raw, raw_proc as HANDLE) };
        if assigned == 0 {
            return Err("Failed to assign short-lived CLI to Job Object".to_string());
        }
    }
    let _job = JobSupervisor {
        job_handle,
        root_pid: pid,
    };

    match tokio::time::timeout(
        tokio::time::Duration::from_secs(timeout_secs),
        child.wait_with_output(),
    )
    .await
    {
        Ok(Ok(output)) => {
            let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
            let err = String::from_utf8_lossy(&output.stderr);
            if !err.trim().is_empty() {
                if !combined.is_empty() {
                    combined.push('\n');
                }
                combined.push_str(&err);
            }
            Ok((output.status.success(), combined))
        }
        Ok(Err(e)) => Err(format!("CLI wait error: {e}")),
        Err(_) => {
            // _job drops here -> CloseHandle -> KILL_ON_JOB_CLOSE terminates CLI tree immediately
            Err(format!("CLI command timed out after {timeout_secs}s and was terminated via Job Object"))
        }
    }
}
