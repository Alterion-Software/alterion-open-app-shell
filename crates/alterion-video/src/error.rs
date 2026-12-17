//! The one error type every part of the crate returns.

use std::fmt;

/// What went wrong while opening, probing or playing a file.
///
/// Errors are cloned into player events, so every variant carries owned text
/// rather than the backend's own error type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The file could not be opened, or is not a container the backend reads.
    Open(String),
    /// The file has no stream of the kind that was asked for.
    NoStream(StreamKind),
    /// The stream uses a codec the installed backend cannot decode.
    UnsupportedCodec(String),
    /// Decoding failed part way through the file.
    Decode(String),
    /// The audio device could not be opened or stopped working.
    Audio(String),
}

/// The kind of stream an [`Error::NoStream`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// A picture stream.
    Video,
    /// A sound stream.
    Audio,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Open(message) => write!(f, "could not open the media file: {message}"),
            Error::NoStream(StreamKind::Video) => f.write_str("the file has no video stream"),
            Error::NoStream(StreamKind::Audio) => f.write_str("the file has no audio stream"),
            Error::UnsupportedCodec(codec) => write!(f, "no decoder for the codec {codec}"),
            Error::Decode(message) => write!(f, "decoding failed: {message}"),
            Error::Audio(message) => write!(f, "audio output failed: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;
