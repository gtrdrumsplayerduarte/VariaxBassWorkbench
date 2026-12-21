//! The versioned envelope and process outcomes shared by CLI front ends.
use serde::Serialize;
use std::{
    fmt,
    io::{self, Write},
};

/// Write command output and surface errors before the command returns.
pub fn write_stdout(args: fmt::Arguments<'_>) -> Result<(), CommandError> {
    write_output(&mut io::stdout().lock(), args)
}

pub(crate) fn write_output(
    output: &mut impl Write,
    args: fmt::Arguments<'_>,
) -> Result<(), CommandError> {
    output
        .write_fmt(args)
        .and_then(|()| output.flush())
        .map_err(CommandError::stdout)
}

#[macro_export]
macro_rules! output {
    ($($arg:tt)*) => {
        $crate::cli_output::write_stdout(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! outputln {
    () => { $crate::output!("\n") };
    ($($arg:tt)+) => { $crate::output!("{}\n", format_args!($($arg)+)) };
}

pub const SCHEMA: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Failed,
    #[serde(rename = "failed")]
    Usage,
    Refused,
    Incomplete,
    Cancelled,
}

impl Status {
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Failed => 1,
            Self::Usage => 2,
            Self::Refused => 3,
            Self::Incomplete => 4,
            Self::Cancelled => 130,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionFailure {
    Cancelled,
    Failed,
    CleanupFailed,
}

/// This signal records a known unsafe resource, not proof that a route is verified.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceState {
    NoUncertaintyObserved,
    RequiresVerification,
}

#[derive(Debug)]
pub struct CommandError {
    pub status: Status,
    pub detail: String,
    pub reported: bool,
    stdout_error: Option<io::ErrorKind>,
    pub(crate) execution_failure: ExecutionFailure,
    resource_state: ResourceState,
}

impl CommandError {
    pub fn new(status: Status, detail: impl Into<String>) -> Self {
        Self {
            status,
            detail: detail.into(),
            reported: false,
            stdout_error: None,
            execution_failure: if status == Status::Cancelled {
                ExecutionFailure::Cancelled
            } else {
                ExecutionFailure::Failed
            },
            resource_state: ResourceState::NoUncertaintyObserved,
        }
    }

    pub fn stdout(error: io::Error) -> Self {
        let mut result = Self::from(error.to_string());
        result.stdout_error = Some(error.kind());
        result
    }

    pub fn is_broken_pipe(&self) -> bool {
        self.stdout_error == Some(io::ErrorKind::BrokenPipe)
    }

    pub fn is_stdout_error(&self) -> bool {
        self.stdout_error.is_some()
    }

    pub fn execution_failure(&self) -> ExecutionFailure {
        self.execution_failure
    }

    pub fn resource_state(&self) -> ResourceState {
        self.resource_state
    }

    /// A checked release failure remains reportable even if the output is gone.
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    pub(crate) fn with_failed_cleanup(mut self, detail: &str) -> Self {
        self.detail.push_str(". ");
        self.detail.push_str(detail);
        self.stdout_error = Some(io::ErrorKind::Other);
        self.execution_failure = ExecutionFailure::CleanupFailed;
        self.resource_state = ResourceState::RequiresVerification;
        self
    }

    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(crate) fn with_execution_failure(mut self, failure: ExecutionFailure) -> Self {
        self.execution_failure = failure;
        if failure == ExecutionFailure::CleanupFailed {
            self.resource_state = ResourceState::RequiresVerification;
        }
        self
    }

    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(crate) fn with_uncertain_resource(mut self) -> Self {
        self.resource_state = ResourceState::RequiresVerification;
        self
    }

    pub fn usage(detail: impl Into<String>) -> Self {
        Self::new(Status::Usage, detail)
    }

    pub fn refused(detail: impl Into<String>) -> Self {
        Self::new(Status::Refused, detail)
    }

    pub fn cancelled(detail: impl Into<String>) -> Self {
        Self::new(Status::Cancelled, detail)
    }

    pub fn reported(mut self) -> Self {
        self.reported = true;
        self
    }
}

impl From<String> for CommandError {
    fn from(detail: String) -> Self {
        Self::new(Status::Failed, detail)
    }
}

impl From<&str> for CommandError {
    fn from(detail: &str) -> Self {
        detail.to_owned().into()
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::ops::Deref for CommandError {
    type Target = str;

    fn deref(&self) -> &str {
        &self.detail
    }
}

/// Fields in the payload must have names distinct from the envelope fields.
#[derive(Serialize)]
pub struct Envelope<'a, T: Serialize> {
    schema: u32,
    status: Status,
    error: Option<&'a str>,
    #[serde(flatten)]
    fields: T,
}

impl<'a, T: Serialize> Envelope<'a, T> {
    pub fn new(status: Status, error: Option<&'a str>, fields: T) -> Self {
        Self {
            schema: SCHEMA,
            status,
            error,
            fields,
        }
    }

    pub fn render(&self) -> Result<String, CommandError> {
        serde_json::to_string(self).map_err(|error| error.to_string().into())
    }

    pub fn print(&self) -> Result<(), CommandError> {
        crate::outputln!("{}", self.render()?)
    }
}

#[derive(Serialize)]
pub struct Empty {}

#[cfg(test)]
pub(crate) struct ClosedPipe;

#[cfg(test)]
impl Write for ClosedPipe {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}
