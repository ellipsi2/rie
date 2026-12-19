//! A program and everything it starts, ended as one.

#[cfg(unix)]
mod system {
    use std::io;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    use rustix::process::{Pid, Signal, kill_process_group};

    pub struct Group(Option<Pid>);

    impl Group {
        pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
            let child = command.process_group(0).spawn()?;
            let group = i32::try_from(child.id()).ok().and_then(Pid::from_raw);
            Ok((child, Self(group)))
        }

        pub fn ask_to_exit(&self) {
            self.signal(Signal::TERM);
        }

        /// Ends the program and everything it started in its own process group.
        pub fn kill(&self) {
            self.signal(Signal::KILL);
        }

        fn signal(&self, signal: Signal) {
            if let Some(group) = self.0 {
                let _ = kill_process_group(group, signal);
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::io;
    use std::mem::size_of;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};
    use std::ptr::{null, null_mut};
    use std::thread;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
    };

    /// Ended processes hold on to their folder until they are really gone.
    const GONE: Duration = Duration::from_millis(500);

    /// A job object. Windows ends what is in it when the handle closes, so nothing outlives
    /// rie, even if rie crashes.
    pub struct Group(OwnedHandle);

    impl Group {
        pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
            let group = Self::new()?;
            // It stands still until it is in the job, so it can start nothing outside of it.
            let mut child = command
                .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
                .spawn()?;
            if let Err(e) = group.take_in(&child).and_then(|()| resume(child.id())) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
            Ok((child, group))
        }

        fn new() -> io::Result<Self> {
            // SAFETY: Both arguments may be null: default security and no name.
            let job = owned(unsafe { CreateJobObjectW(null(), null()) })?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: The job is open, and the pointer and size are those of `limits`, the
            // struct this class of information takes.
            succeeded(unsafe {
                SetInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            })?;
            Ok(Self(job))
        }

        fn take_in(&self, child: &Child) -> io::Result<()> {
            // SAFETY: Both handles are open.
            succeeded(unsafe {
                AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle())
            })
        }

        /// Windows has no such request for a program without a window. The end of its input,
        /// which always comes first, is all the asking there is.
        pub fn ask_to_exit(&self) {}

        /// Ends the program and everything it started.
        pub fn kill(&self) {
            // SAFETY: The job is open.
            unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
            let until = Instant::now() + GONE;
            while self.alive() > 0 && Instant::now() < until {
                thread::sleep(Duration::from_millis(1));
            }
        }

        /// How many processes are in the job.
        fn alive(&self) -> u32 {
            let mut now = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: The job is open, and the pointer and size are those of `now`, the struct
            // this class of information fills. The length written may be left out.
            let told = succeeded(unsafe {
                QueryInformationJobObject(
                    self.0.as_raw_handle(),
                    JobObjectBasicAccountingInformation,
                    (&raw mut now).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    null_mut(),
                )
            });
            told.map_or(0, |()| now.ActiveProcesses)
        }
    }

    /// Lets a process go on that was started suspended. The standard library keeps no handle
    /// of its thread, so it is looked up.
    fn resume(process: u32) -> io::Result<()> {
        // SAFETY: Takes no pointers.
        let all = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut thread = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..THREADENTRY32::default()
        };
        let mut resumed = false;
        // SAFETY: The snapshot is open and `thread` says its own size.
        let mut more = unsafe { Thread32First(all.as_raw_handle(), &mut thread) };
        while more != 0 {
            if thread.th32OwnerProcessID == process {
                // SAFETY: Takes no pointers.
                let its =
                    owned(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, thread.th32ThreadID) })?;
                // SAFETY: The thread is open for this.
                if unsafe { ResumeThread(its.as_raw_handle()) } == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                resumed = true;
            }
            // SAFETY: As above.
            more = unsafe { Thread32Next(all.as_raw_handle(), &mut thread) };
        }
        match resumed {
            true => Ok(()),
            false => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Takes a handle that was just made, and the reason when none was.
    fn owned(handle: *mut std::ffi::c_void) -> io::Result<OwnedHandle> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: It is open and nobody else closes it.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    fn succeeded(answer: i32) -> io::Result<()> {
        match answer {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

pub use system::Group;
