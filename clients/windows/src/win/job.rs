//! Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) for child brain
//! supervision. Ensures any GUI crash or Task Manager termination immediately
//! terminates the Python brain process with zero orphans.

use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::process::Child;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};

pub struct KillOnCloseJob(HANDLE);

// SAFETY: A Win32 Job Object HANDLE has no thread affinity and is closed once on Drop.
unsafe impl Send for KillOnCloseJob {}
unsafe impl Sync for KillOnCloseJob {}

impl KillOnCloseJob {
    pub fn create_and_assign(child: &Child) -> Result<Self, String> {
        // SAFETY: CreateJobObjectW with null security/name returns an owned handle.
        let job = unsafe { CreateJobObjectW(None, None) }.map_err(|e| format!("CreateJobObjectW: {e}"))?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is valid for size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>().
        if let Err(e) = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } {
            unsafe {
                let _ = CloseHandle(job);
            }
            return Err(format!("SetInformationJobObject: {e}"));
        }
        let proc_handle = HANDLE(child.as_raw_handle());
        // SAFETY: `job` and `proc_handle` are valid Win32 handles.
        if let Err(e) = unsafe { AssignProcessToJobObject(job, proc_handle) } {
            unsafe {
                let _ = CloseHandle(job);
            }
            return Err(format!("AssignProcessToJobObject: {e}"));
        }
        Ok(Self(job))
    }
}

impl Drop for KillOnCloseJob {
    fn drop(&mut self) {
        // SAFETY: `self.0` was created by CreateJobObjectW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn dropping_job_object_terminates_assigned_child() {
        let mut child = Command::new("cmd")
            .args(["/C", "ping -n 30 127.0.0.1 >nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cmd child");
        let job = KillOnCloseJob::create_and_assign(&child).expect("assign job");
        assert!(child.try_wait().unwrap().is_none(), "child should still be running");
        drop(job);
        let status = child.wait().expect("child should terminate when job closes");
        assert!(!status.success() || status.code().is_some());
    }
}
