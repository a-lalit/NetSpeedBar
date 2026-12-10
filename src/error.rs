#![deny(unsafe_op_in_unsafe_fn)]

use std::fmt;

#[derive(Debug)]
pub enum AppError {
    Win32(&'static str, u32),
    InvalidArg(&'static str),
    Io(std::io::Error),
}

pub type Result<T> = std::result::Result<T, AppError>;

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Win32(op, code) => write!(f, "{op} failed (Win32 error {code})"),
            Self::InvalidArg(msg) => write!(f, "invalid argument: {msg}"),
            Self::Io(err) => write!(f, "I/O error: {err}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}
